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

/// Where a slider is listed inside its category's Advanced tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Section {
    Main,
    Hands,
    Feet,
    /// Collision volumes: only Fitted Mesh bodies and clothes follow.
    Fitted,
    /// Bento joints of tails, wings and hind limbs.
    Creature,
}

impl Section {
    pub fn label(self) -> &'static str {
        match self {
            Section::Main => "",
            Section::Hands => tr!("shape-deform-section-hands"),
            Section::Feet => tr!("shape-deform-section-feet"),
            Section::Fitted => tr!("shape-deform-section-fitted"),
            Section::Creature => tr!("shape-deform-section-creature"),
        }
    }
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
        Main,
        Height,
        false,
        [
            e("mTorso", Along, 0.2),
            e("mChest", Along, 0.2),
            e("mNeck", Along, 0.2),
            e("mHead", Along, 0.2),
            e("mKneeLeft", Along, 0.2),
            e("mAnkleLeft", Along, 0.2),
            e("mKneeRight", Along, 0.2),
            e("mAnkleRight", Along, 0.2)
        ],
        "shape-deform-body-height",
        "shape-deform-body-height-tip"
    ),
    slider!(
        "torso_leg_ratio",
        Body,
        Main,
        Height,
        false,
        [
            e("mTorso", Along, 0.10),
            e("mChest", Along, 0.10),
            e("mKneeLeft", Along, -0.10),
            e("mAnkleLeft", Along, -0.10),
            e("mKneeRight", Along, -0.10),
            e("mAnkleRight", Along, -0.10)
        ],
        "shape-deform-torso-leg-ratio",
        "shape-deform-torso-leg-ratio-tip"
    ),
    slider!(
        "spine_length",
        Body,
        Main,
        Chest,
        false,
        [e("mTorso", Along, 0.25), e("mChest", Along, 0.25)],
        "shape-deform-spine-length",
        "shape-deform-spine-length-tip"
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
        [e("mSkull", Z, 0.03)],
        "shape-deform-skull-height",
        "shape-deform-skull-height-tip"
    ),
    slider!(
        "forehead_height",
        Head,
        Main,
        Brow,
        false,
        [
            e("mFaceForeheadLeft", Z, 0.015),
            e("mFaceForeheadRight", Z, 0.015),
            e("mFaceForeheadCenter", Z, 0.015)
        ],
        "shape-deform-forehead-height",
        "shape-deform-forehead-height-tip"
    ),
    slider!(
        "face_length",
        Head,
        Main,
        Jaw,
        false,
        [e("mFaceJaw", Z, -0.02)],
        "shape-deform-face-length",
        "shape-deform-face-length-tip"
    ),
    slider!(
        "face_forward",
        Head,
        Main,
        Head,
        false,
        [e("mFaceRoot", X, 0.015)],
        "shape-deform-face-forward",
        "shape-deform-face-forward-tip"
    ),
    slider!(
        "cheek_width",
        Head,
        Main,
        Cheeks,
        true,
        [e("mFaceCheekUpperLeft", Out, 0.012)],
        "shape-deform-cheek-width",
        "shape-deform-cheek-width-tip"
    ),
    slider!(
        "cheek_height",
        Head,
        Main,
        Cheeks,
        true,
        [e("mFaceCheekUpperLeft", Z, 0.012)],
        "shape-deform-cheek-height",
        "shape-deform-cheek-height-tip"
    ),
    // ---------------------------------------------------------------- Eyes
    slider!(
        "eye_spacing",
        Eyes,
        Main,
        Eyes,
        true,
        [
            e("mEyeLeft", Out, 0.01),
            e("mFaceEyeAltLeft", Out, 0.01),
            e("mFaceEyeLidUpperLeft", Out, 0.01),
            e("mFaceEyeLidLowerLeft", Out, 0.01),
            e("mFaceEyecornerInnerLeft", Out, 0.01)
        ],
        "shape-deform-eye-spacing",
        "shape-deform-eye-spacing-tip"
    ),
    slider!(
        "eye_height",
        Eyes,
        Main,
        Eyes,
        true,
        [
            e("mEyeLeft", Z, 0.012),
            e("mFaceEyeAltLeft", Z, 0.012),
            e("mFaceEyeLidUpperLeft", Z, 0.012),
            e("mFaceEyeLidLowerLeft", Z, 0.012),
            e("mFaceEyecornerInnerLeft", Z, 0.012)
        ],
        "shape-deform-eye-height",
        "shape-deform-eye-height-tip"
    ),
    slider!(
        "eye_depth",
        Eyes,
        Main,
        Eyes,
        true,
        [
            e("mEyeLeft", X, 0.01),
            e("mFaceEyeAltLeft", X, 0.01),
            e("mFaceEyeLidUpperLeft", X, 0.01),
            e("mFaceEyeLidLowerLeft", X, 0.01),
            e("mFaceEyecornerInnerLeft", X, 0.01)
        ],
        "shape-deform-eye-depth",
        "shape-deform-eye-depth-tip"
    ),
    slider!(
        "brow_height",
        Eyes,
        Main,
        Brow,
        true,
        [
            e("mFaceEyebrowOuterLeft", Z, 0.012),
            e("mFaceEyebrowCenterLeft", Z, 0.012),
            e("mFaceEyebrowInnerLeft", Z, 0.012)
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
            e("mFaceEyebrowOuterLeft", Out, 0.01),
            e("mFaceEyebrowCenterLeft", Out, 0.01),
            e("mFaceEyebrowInnerLeft", Out, 0.01)
        ],
        "shape-deform-brow-spacing",
        "shape-deform-brow-spacing-tip"
    ),
    // ---------------------------------------------------------------- Ears
    slider!(
        "ear_height",
        Ears,
        Main,
        Ears,
        true,
        [e("mFaceEar1Left", Z, 0.02)],
        "shape-deform-ear-height",
        "shape-deform-ear-height-tip"
    ),
    slider!(
        "ear_spacing",
        Ears,
        Main,
        Ears,
        true,
        [e("mFaceEar1Left", Out, 0.015)],
        "shape-deform-ear-spacing",
        "shape-deform-ear-spacing-tip"
    ),
    slider!(
        "ear_length",
        Ears,
        Main,
        Ears,
        true,
        [e("mFaceEar2Left", Along, 0.8)],
        "shape-deform-ear-length",
        "shape-deform-ear-length-tip"
    ),
    // ---------------------------------------------------------------- Nose
    slider!(
        "nose_projection",
        Nose,
        Main,
        Nose,
        false,
        [
            e("mFaceNoseCenter", X, 0.012),
            e("mFaceNoseBase", X, 0.012),
            e("mFaceNoseLeft", X, 0.012),
            e("mFaceNoseRight", X, 0.012),
            e("mFaceNoseBridge", X, 0.008)
        ],
        "shape-deform-nose-projection",
        "shape-deform-nose-projection-tip"
    ),
    slider!(
        "nose_height",
        Nose,
        Main,
        Nose,
        false,
        [
            e("mFaceNoseCenter", Z, 0.012),
            e("mFaceNoseBase", Z, 0.012),
            e("mFaceNoseLeft", Z, 0.012),
            e("mFaceNoseRight", Z, 0.012)
        ],
        "shape-deform-nose-height",
        "shape-deform-nose-height-tip"
    ),
    slider!(
        "nostril_width",
        Nose,
        Main,
        Nose,
        false,
        [e("mFaceNoseLeft", Out, 0.008), e("mFaceNoseRight", Out, 0.008)],
        "shape-deform-nostril-width",
        "shape-deform-nostril-width-tip"
    ),
    // ---------------------------------------------------------------- Mouth
    slider!(
        "mouth_height",
        Mouth,
        Main,
        Mouth,
        false,
        [
            e("mFaceLipUpperLeft", Z, 0.012),
            e("mFaceLipUpperRight", Z, 0.012),
            e("mFaceLipUpperCenter", Z, 0.012),
            e("mFaceLipCornerLeft", Z, 0.012),
            e("mFaceLipCornerRight", Z, 0.012),
            e("mFaceTeethUpper", Z, 0.012)
        ],
        "shape-deform-mouth-height",
        "shape-deform-mouth-height-tip"
    ),
    slider!(
        "mouth_width",
        Mouth,
        Main,
        Mouth,
        false,
        [e("mFaceLipCornerLeft", Out, 0.01), e("mFaceLipCornerRight", Out, 0.01)],
        "shape-deform-mouth-width",
        "shape-deform-mouth-width-tip"
    ),
    slider!(
        "mouth_depth",
        Mouth,
        Main,
        Mouth,
        false,
        [
            e("mFaceLipUpperLeft", X, 0.01),
            e("mFaceLipUpperRight", X, 0.01),
            e("mFaceLipUpperCenter", X, 0.01),
            e("mFaceLipLowerLeft", X, 0.01),
            e("mFaceLipLowerRight", X, 0.01),
            e("mFaceLipLowerCenter", X, 0.01)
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
        [e("mFaceChin", X, 0.015)],
        "shape-deform-chin-projection",
        "shape-deform-chin-projection-tip"
    ),
    slider!(
        "chin_height",
        Chin,
        Main,
        Chin,
        false,
        [e("mFaceChin", Z, 0.015)],
        "shape-deform-chin-height",
        "shape-deform-chin-height-tip"
    ),
    slider!(
        "jaw_forward",
        Chin,
        Main,
        Jaw,
        false,
        [e("mFaceJaw", X, 0.012)],
        "shape-deform-jaw-forward",
        "shape-deform-jaw-forward-tip"
    ),
    slider!(
        "jaw_width",
        Chin,
        Main,
        Jaw,
        true,
        [e("mFaceCheekLowerLeft", Out, 0.012)],
        "shape-deform-jaw-width",
        "shape-deform-jaw-width-tip"
    ),
    // ---------------------------------------------------------------- Neck
    slider!(
        "neck_length",
        Neck,
        Main,
        Neck,
        false,
        [e("mHead", Along, 0.4)],
        "shape-deform-neck-length",
        "shape-deform-neck-length-tip"
    ),
    slider!(
        "neck_base_height",
        Neck,
        Main,
        Neck,
        false,
        [e("mNeck", Z, 0.04)],
        "shape-deform-neck-base-height",
        "shape-deform-neck-base-height-tip"
    ),
    slider!(
        "neck_forward",
        Neck,
        Main,
        Neck,
        false,
        [e("mNeck", X, 0.03)],
        "shape-deform-neck-forward",
        "shape-deform-neck-forward-tip"
    ),
    slider!(
        "head_forward",
        Neck,
        Main,
        Head,
        false,
        [e("mHead", X, 0.03)],
        "shape-deform-head-forward",
        "shape-deform-head-forward-tip"
    ),
    // ---------------------------------------------------------------- Torso
    slider!(
        "shoulder_width",
        Torso,
        Main,
        Shoulders,
        true,
        [e("mCollarLeft", Out, 0.06)],
        "shape-deform-shoulder-width",
        "shape-deform-shoulder-width-tip"
    ),
    slider!(
        "shoulder_height",
        Torso,
        Main,
        Shoulders,
        true,
        [e("mCollarLeft", Z, 0.05)],
        "shape-deform-shoulder-height",
        "shape-deform-shoulder-height-tip"
    ),
    slider!(
        "shoulder_forward",
        Torso,
        Main,
        Shoulders,
        true,
        [e("mCollarLeft", X, 0.04)],
        "shape-deform-shoulder-forward",
        "shape-deform-shoulder-forward-tip"
    ),
    slider!(
        "chest_height",
        Torso,
        Main,
        Chest,
        false,
        [e("mChest", Z, 0.05)],
        "shape-deform-chest-height",
        "shape-deform-chest-height-tip"
    ),
    slider!(
        "lower_spine_length",
        Torso,
        Main,
        Belly,
        false,
        [e("mTorso", Along, 0.3)],
        "shape-deform-lower-spine-length",
        "shape-deform-lower-spine-length-tip"
    ),
    slider!(
        "upper_spine_length",
        Torso,
        Main,
        Chest,
        false,
        [e("mChest", Along, 0.3)],
        "shape-deform-upper-spine-length",
        "shape-deform-upper-spine-length-tip"
    ),
    slider!(
        "ribcage_depth",
        Torso,
        Fitted,
        Chest,
        false,
        [e("CHEST", X, 0.04), e("UPPER_BACK", X, -0.02)],
        "shape-deform-ribcage-depth",
        "shape-deform-ribcage-depth-tip"
    ),
    slider!(
        "chest_width",
        Torso,
        Fitted,
        Chest,
        true,
        [e("LEFT_PEC", Out, 0.03)],
        "shape-deform-chest-width",
        "shape-deform-chest-width-tip"
    ),
    slider!(
        "bust_height",
        Torso,
        Fitted,
        Chest,
        true,
        [e("LEFT_PEC", Z, 0.03)],
        "shape-deform-bust-height",
        "shape-deform-bust-height-tip"
    ),
    slider!(
        "waist_width",
        Torso,
        Fitted,
        Belly,
        true,
        [e("LEFT_HANDLE", Out, 0.04)],
        "shape-deform-waist-width",
        "shape-deform-waist-width-tip"
    ),
    slider!(
        "waist_height",
        Torso,
        Fitted,
        Belly,
        false,
        [e("LEFT_HANDLE", Z, 0.04), e("RIGHT_HANDLE", Z, 0.04), e("BELLY", Z, 0.04)],
        "shape-deform-waist-height",
        "shape-deform-waist-height-tip"
    ),
    slider!(
        "belly_position",
        Torso,
        Fitted,
        Belly,
        false,
        [e("BELLY", X, 0.04)],
        "shape-deform-belly-position",
        "shape-deform-belly-position-tip"
    ),
    // ---------------------------------------------------------------- Arms
    slider!(
        "arm_length",
        Arms,
        Main,
        Arms,
        true,
        [e("mElbowLeft", Along, 0.35), e("mWristLeft", Along, 0.35)],
        "shape-deform-arm-length",
        "shape-deform-arm-length-tip"
    ),
    slider!(
        "upper_arm_length",
        Arms,
        Main,
        Arms,
        true,
        [e("mElbowLeft", Along, 0.35)],
        "shape-deform-upper-arm-length",
        "shape-deform-upper-arm-length-tip"
    ),
    slider!(
        "forearm_length",
        Arms,
        Main,
        Arms,
        true,
        [e("mWristLeft", Along, 0.35)],
        "shape-deform-forearm-length",
        "shape-deform-forearm-length-tip"
    ),
    slider!(
        "arm_spacing",
        Arms,
        Main,
        Arms,
        true,
        [e("mShoulderLeft", Out, 0.04)],
        "shape-deform-arm-spacing",
        "shape-deform-arm-spacing-tip"
    ),
    slider!(
        "elbow_forward",
        Arms,
        Main,
        Arms,
        true,
        [e("mElbowLeft", X, 0.04)],
        "shape-deform-elbow-forward",
        "shape-deform-elbow-forward-tip"
    ),
    slider!(
        "elbow_height",
        Arms,
        Main,
        Arms,
        true,
        [e("mElbowLeft", Z, 0.04)],
        "shape-deform-elbow-height",
        "shape-deform-elbow-height-tip"
    ),
    slider!(
        "wrist_forward",
        Arms,
        Main,
        Hands,
        true,
        [e("mWristLeft", X, 0.04)],
        "shape-deform-wrist-forward",
        "shape-deform-wrist-forward-tip"
    ),
    slider!(
        "hand_size",
        Arms,
        Hands,
        Hands,
        true,
        [
            e("mHandIndex1Left", Along, 0.3),
            e("mHandMiddle1Left", Along, 0.3),
            e("mHandRing1Left", Along, 0.3),
            e("mHandPinky1Left", Along, 0.3),
            e("mHandThumb1Left", Along, 0.3),
            e("mHandIndex2Left", Along, 0.3),
            e("mHandIndex3Left", Along, 0.3),
            e("mHandMiddle2Left", Along, 0.3),
            e("mHandMiddle3Left", Along, 0.3),
            e("mHandRing2Left", Along, 0.3),
            e("mHandRing3Left", Along, 0.3),
            e("mHandPinky2Left", Along, 0.3),
            e("mHandPinky3Left", Along, 0.3),
            e("mHandThumb2Left", Along, 0.3),
            e("mHandThumb3Left", Along, 0.3)
        ],
        "shape-deform-hand-size",
        "shape-deform-hand-size-tip"
    ),
    slider!(
        "palm_length",
        Arms,
        Hands,
        Hands,
        true,
        [
            e("mHandIndex1Left", Along, 0.35),
            e("mHandMiddle1Left", Along, 0.35),
            e("mHandRing1Left", Along, 0.35),
            e("mHandPinky1Left", Along, 0.35)
        ],
        "shape-deform-palm-length",
        "shape-deform-palm-length-tip"
    ),
    slider!(
        "finger_length",
        Arms,
        Hands,
        Hands,
        true,
        [
            e("mHandIndex2Left", Along, 0.4),
            e("mHandIndex3Left", Along, 0.4),
            e("mHandMiddle2Left", Along, 0.4),
            e("mHandMiddle3Left", Along, 0.4),
            e("mHandRing2Left", Along, 0.4),
            e("mHandRing3Left", Along, 0.4),
            e("mHandPinky2Left", Along, 0.4),
            e("mHandPinky3Left", Along, 0.4)
        ],
        "shape-deform-finger-length",
        "shape-deform-finger-length-tip"
    ),
    slider!(
        "finger_spread",
        Arms,
        Hands,
        Hands,
        true,
        [
            e("mHandIndex1Left", X, 0.01),
            e("mHandRing1Left", X, -0.006),
            e("mHandPinky1Left", X, -0.012)
        ],
        "shape-deform-finger-spread",
        "shape-deform-finger-spread-tip"
    ),
    slider!(
        "thumb_length",
        Arms,
        Hands,
        Hands,
        true,
        [e("mHandThumb2Left", Along, 0.4), e("mHandThumb3Left", Along, 0.4)],
        "shape-deform-thumb-length",
        "shape-deform-thumb-length-tip"
    ),
    slider!(
        "thumb_position",
        Arms,
        Hands,
        Hands,
        true,
        [e("mHandThumb1Left", X, 0.012)],
        "shape-deform-thumb-position",
        "shape-deform-thumb-position-tip"
    ),
    slider!(
        "index_length",
        Arms,
        Hands,
        Hands,
        true,
        [e("mHandIndex2Left", Along, 0.4), e("mHandIndex3Left", Along, 0.4)],
        "shape-deform-index-length",
        "shape-deform-index-length-tip"
    ),
    slider!(
        "middle_length",
        Arms,
        Hands,
        Hands,
        true,
        [e("mHandMiddle2Left", Along, 0.4), e("mHandMiddle3Left", Along, 0.4)],
        "shape-deform-middle-length",
        "shape-deform-middle-length-tip"
    ),
    slider!(
        "ring_length",
        Arms,
        Hands,
        Hands,
        true,
        [e("mHandRing2Left", Along, 0.4), e("mHandRing3Left", Along, 0.4)],
        "shape-deform-ring-length",
        "shape-deform-ring-length-tip"
    ),
    slider!(
        "pinky_length",
        Arms,
        Hands,
        Hands,
        true,
        [e("mHandPinky2Left", Along, 0.4), e("mHandPinky3Left", Along, 0.4)],
        "shape-deform-pinky-length",
        "shape-deform-pinky-length-tip"
    ),
    // ---------------------------------------------------------------- Hips
    slider!(
        "hip_width",
        Hips,
        Main,
        Hips,
        true,
        [e("mHipLeft", Out, 0.05)],
        "shape-deform-hip-width",
        "shape-deform-hip-width-tip"
    ),
    slider!(
        "hip_height",
        Hips,
        Main,
        Hips,
        true,
        [e("mHipLeft", Z, 0.05)],
        "shape-deform-hip-height",
        "shape-deform-hip-height-tip"
    ),
    slider!(
        "hip_forward",
        Hips,
        Main,
        Hips,
        true,
        [e("mHipLeft", X, 0.04)],
        "shape-deform-hip-forward",
        "shape-deform-hip-forward-tip"
    ),
    slider!(
        "butt_position",
        Hips,
        Fitted,
        Butt,
        false,
        [e("BUTT", X, -0.04)],
        "shape-deform-butt-position",
        "shape-deform-butt-position-tip"
    ),
    slider!(
        "butt_height",
        Hips,
        Fitted,
        Butt,
        false,
        [e("BUTT", Z, 0.04)],
        "shape-deform-butt-height",
        "shape-deform-butt-height-tip"
    ),
    slider!(
        "pelvis_depth",
        Hips,
        Fitted,
        Hips,
        false,
        [e("PELVIS", X, -0.03)],
        "shape-deform-pelvis-depth",
        "shape-deform-pelvis-depth-tip"
    ),
    // ---------------------------------------------------------------- Legs
    slider!(
        "leg_length",
        Legs,
        Main,
        Legs,
        true,
        [e("mKneeLeft", Along, 0.35), e("mAnkleLeft", Along, 0.35)],
        "shape-deform-leg-length",
        "shape-deform-leg-length-tip"
    ),
    slider!(
        "thigh_length",
        Legs,
        Main,
        Legs,
        true,
        [e("mKneeLeft", Along, 0.35)],
        "shape-deform-thigh-length",
        "shape-deform-thigh-length-tip"
    ),
    slider!(
        "shin_length",
        Legs,
        Main,
        Legs,
        true,
        [e("mAnkleLeft", Along, 0.35)],
        "shape-deform-shin-length",
        "shape-deform-shin-length-tip"
    ),
    slider!(
        "knee_forward",
        Legs,
        Main,
        Knees,
        true,
        [e("mKneeLeft", X, 0.04)],
        "shape-deform-knee-forward",
        "shape-deform-knee-forward-tip"
    ),
    slider!(
        "knee_spacing",
        Legs,
        Main,
        Knees,
        true,
        [e("mKneeLeft", Out, 0.04)],
        "shape-deform-knee-spacing",
        "shape-deform-knee-spacing-tip"
    ),
    slider!(
        "stance_width",
        Legs,
        Main,
        Feet,
        true,
        [e("mAnkleLeft", Out, 0.05)],
        "shape-deform-stance-width",
        "shape-deform-stance-width-tip"
    ),
    slider!(
        "ankle_forward",
        Legs,
        Main,
        Feet,
        true,
        [e("mAnkleLeft", X, 0.04)],
        "shape-deform-ankle-forward",
        "shape-deform-ankle-forward-tip"
    ),
    slider!(
        "foot_length",
        Legs,
        Feet,
        Feet,
        true,
        [e("mFootLeft", Along, 0.35), e("mToeLeft", Along, 0.35)],
        "shape-deform-foot-length",
        "shape-deform-foot-length-tip"
    ),
    slider!(
        "toe_length",
        Legs,
        Feet,
        Feet,
        true,
        [e("mToeLeft", Along, 0.5)],
        "shape-deform-toe-length",
        "shape-deform-toe-length-tip"
    ),
    slider!(
        "ankle_height",
        Legs,
        Feet,
        Feet,
        true,
        [e("mFootLeft", Z, -0.03)],
        "shape-deform-ankle-height",
        "shape-deform-ankle-height-tip"
    ),
    slider!(
        "body_fullness",
        Body,
        Fitted,
        Thick,
        false,
        [
            e("BELLY", X, 0.048),
            e("LEFT_HANDLE", Out, 0.04),
            e("RIGHT_HANDLE", Out, 0.04),
            e("BUTT", X, -0.04),
            e("LEFT_PEC", X, 0.0192),
            e("RIGHT_PEC", X, 0.0192),
            e("UPPER_BACK", X, -0.0192),
            e("LOWER_BACK", X, -0.024),
            e("L_UPPER_LEG", Out, 0.024),
            e("R_UPPER_LEG", Out, 0.024),
            e("L_UPPER_ARM", X, 0.0128),
            e("R_UPPER_ARM", X, 0.0128)
        ],
        "shape-deform-body-fullness",
        "shape-deform-body-fullness-tip"
    ),
    slider!(
        "muscle_definition",
        Body,
        Fitted,
        Thick,
        false,
        [
            e("LEFT_PEC", X, 0.036),
            e("RIGHT_PEC", X, 0.036),
            e("UPPER_BACK", X, -0.027),
            e("BELLY", X, -0.018),
            e("L_UPPER_ARM", X, 0.027),
            e("R_UPPER_ARM", X, 0.027),
            e("L_LOWER_ARM", X, 0.018),
            e("R_LOWER_ARM", X, 0.018),
            e("L_UPPER_LEG", X, 0.027),
            e("R_UPPER_LEG", X, 0.027),
            e("L_LOWER_LEG", X, -0.027),
            e("R_LOWER_LEG", X, -0.027)
        ],
        "shape-deform-muscle-definition",
        "shape-deform-muscle-definition-tip"
    ),
    slider!(
        "belly_size",
        Torso,
        Fitted,
        Belly,
        false,
        [
            e("BELLY", X, 0.078),
            e("BELLY", Z, -0.013),
            e("LEFT_HANDLE", Out, 0.0156),
            e("RIGHT_HANDLE", Out, 0.0156)
        ],
        "shape-deform-belly-size",
        "shape-deform-belly-size-tip"
    ),
    slider!(
        "bust_size",
        Torso,
        Fitted,
        Chest,
        true,
        [e("LEFT_PEC", X, 0.049), e("LEFT_PEC", Out, 0.0112), e("LEFT_PEC", Z, -0.0084)],
        "shape-deform-bust-size",
        "shape-deform-bust-size-tip"
    ),
    slider!(
        "upper_back_curve",
        Torso,
        Fitted,
        Chest,
        false,
        [e("UPPER_BACK", X, -0.039)],
        "shape-deform-upper-back-curve",
        "shape-deform-upper-back-curve-tip"
    ),
    slider!(
        "lower_back_curve",
        Torso,
        Fitted,
        Belly,
        false,
        [e("LOWER_BACK", X, 0.0325)],
        "shape-deform-lower-back-curve",
        "shape-deform-lower-back-curve-tip"
    ),
    slider!(
        "upper_arm_bulk",
        Arms,
        Fitted,
        Arms,
        true,
        [e("L_UPPER_ARM", X, 0.03), e("L_UPPER_ARM", Z, 0.015)],
        "shape-deform-upper-arm-bulk",
        "shape-deform-upper-arm-bulk-tip"
    ),
    slider!(
        "forearm_bulk",
        Arms,
        Fitted,
        Arms,
        true,
        [e("L_LOWER_ARM", X, 0.0225), e("L_LOWER_ARM", Z, 0.012)],
        "shape-deform-forearm-bulk",
        "shape-deform-forearm-bulk-tip"
    ),
    slider!(
        "butt_size",
        Hips,
        Fitted,
        Butt,
        false,
        [e("BUTT", X, -0.0585), e("BUTT", Z, -0.013)],
        "shape-deform-butt-size",
        "shape-deform-butt-size-tip"
    ),
    slider!(
        "hip_padding",
        Hips,
        Fitted,
        Hips,
        true,
        [e("L_UPPER_LEG", Out, 0.035)],
        "shape-deform-hip-padding",
        "shape-deform-hip-padding-tip"
    ),
    slider!(
        "thigh_bulk",
        Legs,
        Fitted,
        Legs,
        true,
        [e("L_UPPER_LEG", X, 0.03), e("L_UPPER_LEG", Out, 0.018)],
        "shape-deform-thigh-bulk",
        "shape-deform-thigh-bulk-tip"
    ),
    slider!(
        "calf_bulk",
        Legs,
        Fitted,
        Legs,
        true,
        [e("L_LOWER_LEG", X, -0.03), e("L_LOWER_LEG", Out, 0.009)],
        "shape-deform-calf-bulk",
        "shape-deform-calf-bulk-tip"
    ),
    slider!(
        "neck_bulk",
        Neck,
        Fitted,
        Neck,
        false,
        [e("NECK", X, 0.018)],
        "shape-deform-neck-bulk",
        "shape-deform-neck-bulk-tip"
    ),
    slider!(
        "face_width",
        Head,
        Main,
        Cheeks,
        true,
        [
            e("mFaceCheekLowerLeft", Out, 0.008),
            e("mFaceCheekUpperLeft", Out, 0.008),
            e("mFaceForeheadLeft", Out, 0.006)
        ],
        "shape-deform-face-width",
        "shape-deform-face-width-tip"
    ),
    slider!(
        "cheek_fullness",
        Head,
        Main,
        Cheeks,
        true,
        [e("mFaceCheekUpperLeft", X, 0.01), e("mFaceCheekLowerLeft", X, 0.006)],
        "shape-deform-cheek-fullness",
        "shape-deform-cheek-fullness-tip"
    ),
    slider!(
        "temple_width",
        Head,
        Main,
        Brow,
        true,
        [e("mFaceForeheadLeft", Out, 0.01)],
        "shape-deform-temple-width",
        "shape-deform-temple-width-tip"
    ),
    slider!(
        "forehead_slope",
        Head,
        Main,
        Brow,
        false,
        [
            e("mFaceForeheadCenter", X, 0.012),
            e("mFaceForeheadLeft", X, 0.008),
            e("mFaceForeheadRight", X, 0.008)
        ],
        "shape-deform-forehead-slope",
        "shape-deform-forehead-slope-tip"
    ),
    slider!(
        "eye_opening",
        Eyes,
        Main,
        Eyes,
        true,
        [e("mFaceEyeLidUpperLeft", Z, 0.005), e("mFaceEyeLidLowerLeft", Z, -0.005)],
        "shape-deform-eye-opening",
        "shape-deform-eye-opening-tip"
    ),
    slider!(
        "eye_tilt",
        Eyes,
        Main,
        Eyes,
        true,
        [e("mFaceEyecornerInnerLeft", Z, -0.006)],
        "shape-deform-eye-tilt",
        "shape-deform-eye-tilt-tip"
    ),
    slider!(
        "brow_depth",
        Eyes,
        Main,
        Brow,
        true,
        [
            e("mFaceEyebrowOuterLeft", X, 0.008),
            e("mFaceEyebrowCenterLeft", X, 0.008),
            e("mFaceEyebrowInnerLeft", X, 0.008)
        ],
        "shape-deform-brow-depth",
        "shape-deform-brow-depth-tip"
    ),
    slider!(
        "nose_bridge",
        Nose,
        Main,
        Nose,
        false,
        [e("mFaceNoseBridge", X, 0.01)],
        "shape-deform-nose-bridge",
        "shape-deform-nose-bridge-tip"
    ),
    slider!(
        "nose_tip_height",
        Nose,
        Main,
        Nose,
        false,
        [e("mFaceNoseCenter", Z, 0.01)],
        "shape-deform-nose-tip-height",
        "shape-deform-nose-tip-height-tip"
    ),
    slider!(
        "upper_lip_fullness",
        Mouth,
        Main,
        Mouth,
        false,
        [
            e("mFaceLipUpperCenter", X, 0.008),
            e("mFaceLipUpperCenter", Z, 0.004),
            e("mFaceLipUpperLeft", X, 0.006),
            e("mFaceLipUpperRight", X, 0.006)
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
            e("mFaceLipLowerCenter", X, 0.008),
            e("mFaceLipLowerCenter", Z, -0.004),
            e("mFaceLipLowerLeft", X, 0.006),
            e("mFaceLipLowerRight", X, 0.006)
        ],
        "shape-deform-lower-lip-fullness",
        "shape-deform-lower-lip-fullness-tip"
    ),
    slider!(
        "mouth_corners",
        Mouth,
        Main,
        Mouth,
        false,
        [e("mFaceLipCornerLeft", Z, 0.008), e("mFaceLipCornerRight", Z, 0.008)],
        "shape-deform-mouth-corners",
        "shape-deform-mouth-corners-tip"
    ),
    slider!(
        "jaw_angle",
        Chin,
        Main,
        Jaw,
        true,
        [e("mFaceCheekLowerLeft", Z, 0.012)],
        "shape-deform-jaw-angle",
        "shape-deform-jaw-angle-tip"
    ),
    slider!(
        "ear_protrusion",
        Ears,
        Main,
        Ears,
        true,
        [e("mFaceEar2Left", Out, 0.015)],
        "shape-deform-ear-protrusion",
        "shape-deform-ear-protrusion-tip"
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

/// The sliders of a Shape Studio category, in display order (sections
/// grouped, Main first).
pub fn of(cat: Cat) -> Vec<&'static Slider> {
    let mut list: Vec<_> = SLIDERS.iter().filter(|s| s.cat == cat).collect();
    list.sort_by_key(|s| s.section);
    list
}
