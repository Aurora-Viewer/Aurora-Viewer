//! Hair motion and contact for Enhanced avatar physics.
//!
//! Named hair attachments use head-local guides for the back, sides and
//! bangs. The scalp follows the authored rig, while longer strands follow
//! the guides. The shader blends the two and removes body-bone motion
//! from the free ends so that the same motion is not applied twice.
//!
//! The fixed-step simulation handles swing, wind and contact. The shader
//! uses the pose data in the current and previous palettes for rendering,
//! motion vectors and ray-traced shadows.

use super::anim::{Rig, SkeletonBase};
use super::animesh::JointBounds;
use super::appendage_physics::{
    AppendageCapsule, AppendageSurface, CAP_FLAG_SELF_HEAD, ChainGeometry, ChainPose, ChainState, ChainStepExtras, LinkTuning,
    resolve_chain_collisions, smoothstep,
};
use super::enhanced_physics::{EnhancedRig, shaped_targets};
use super::hair_chest::{BodyContact, BodySurfaceMap, ChestSurface, LimbFit, LiveSpine, PecFit, WallFit};
use super::picking::PickFace;
use aurora_assets::SkinInfo;
use aurora_render::{AVATAR_HAIR_MARK, AVATAR_HAIR_MATRICES, AVATAR_HAIR_PHYSICS};
use glam::{Mat4, Quat, Vec3, Vec4};
use std::f32::consts::TAU;
use std::sync::Arc;

/// Number of directional multi-link hair guide strands surrounding the head.
pub const HAIR_STRANDS: usize = 6;
/// Articulated links per hair guide strand (4 links -> smooth S-curves & shoulder/chair draping).
pub const HAIR_LINKS: usize = 4;
/// Distinct body-bone un-skinning groups stripped smoothly off long hair.
pub const HAIR_BODY_GROUPS: usize = 8;
/// Max external world obstacle surfaces & avatar capsules gathered per hair simulation step.
pub const MAX_HAIR_SURFACES: usize = 10;
pub const MAX_HAIR_CAPSULES: usize = 48;

const HAIR_CONTACT_MARGIN: f32 = 0.006;
const GAIT_FILTER_TAU: f32 = 0.032;
/// Per-zone activation threshold (m) once an attachment is classified as hair, so medium/long
/// face-framing side bangs always get their own dedicated 4-link guide strands.
const ZONE_MIN_AWAY_M: f32 = 0.045;
/// Smooth body-weight transfer distance range (m) away from the close-hugging skull dome:
/// starts feather-soft right near the skull (`0.008 m`) via a $C^2$ quintic S-curve over ~16 cm
/// (`0.165 m`) so scalp hair & hair-tie stay strictly locked while upper ponytails & locks
/// release smoothly into downward-flowing gravity instead of staying stuck tilted with the head!
const HAIR_RELEASE_START_M: f32 = 0.008;
const HAIR_RELEASE_END_M: f32 = 0.165;

/// Classification written into `DrawRecord::identity[1]`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum HairKind {
    #[default]
    None = 0,
    /// Rigged mesh hair (transfers smoothly from body+head weights to 100% free colliding physics).
    Rigged = 1,
    /// Unrigged hair mesh on a head-mounted attachment point.
    UnriggedSkull = 2,
}

impl HairKind {
    #[inline]
    pub const fn as_u32(self) -> u32 {
        self as u32
    }
}

/// Directional zone centers in `mHead` local rest space (`+X` forward, `+Y` left, `+Z` up):
/// 0: Back Center (ponytail / back hair)
/// 1: Back Left
/// 2: Back Right
/// 3: Side / Front Left (face-framing / left shoulder & breast)
/// 4: Side / Front Right (face-framing / right shoulder & breast)
/// 5: Front Bangs
const ZONE_DIRS_H: [Vec3; HAIR_STRANDS] = [
    Vec3::new(-0.955, 0.000, -0.296),
    Vec3::new(-0.680, 0.680, -0.274),
    Vec3::new(-0.680, -0.680, -0.274),
    Vec3::new(0.420, 0.865, -0.274),
    Vec3::new(0.420, -0.865, -0.274),
    Vec3::new(0.940, 0.000, -0.341),
];

/// Default scalp-exit offsets relative to `skull_center_h` (scaled by `head_scale`).
const ZONE_DEFAULT_ROOT_OFF: [Vec3; HAIR_STRANDS] = [
    Vec3::new(-0.114, 0.000, 0.028),
    Vec3::new(-0.082, 0.080, 0.015),
    Vec3::new(-0.082, -0.080, 0.015),
    Vec3::new(0.042, 0.088, 0.050),
    Vec3::new(0.042, -0.088, 0.050),
    Vec3::new(0.095, 0.000, 0.055),
];

/// Default natural hang directions in `mHead` local space.
const ZONE_DEFAULT_HANG: [Vec3; HAIR_STRANDS] = [
    Vec3::new(-0.22, 0.00, -0.975),
    Vec3::new(-0.16, 0.16, -0.974),
    Vec3::new(-0.16, -0.16, -0.974),
    Vec3::new(0.12, 0.16, -0.980),
    Vec3::new(0.12, -0.16, -0.980),
    Vec3::new(0.22, 0.00, -0.975),
];

/// Smooth directional lobe exponents so adjacent ponytail & shoulder locks blend silkily
/// without zone seams while keeping side bangs cleanly independent from the back ponytail.
const ZONE_SHARPNESS: [f32; HAIR_STRANDS] = [2.8, 2.7, 2.7, 3.0, 3.0, 3.2];

/// Resolved skeleton indices + precomputed O(1) GPU joint-group bitfield for hair physics.
#[derive(Clone, Copy, Debug)]
pub struct HairRig {
    pub pelvis: usize,
    pub head: usize,
    pub skull: Option<usize>,
    /// The 8 body bone groups stripped off long hair:
    /// `[mNeck, mChest, mTorso, mPelvis, mCollarLeft, mCollarRight, mShoulderLeft, mShoulderRight]`.
    pub body_bones: [Option<usize>; HAIR_BODY_GROUPS],
    pub elbow_l: Option<usize>,
    pub elbow_r: Option<usize>,
    pub wrist_l: Option<usize>,
    pub wrist_r: Option<usize>,
    pub hip_l: Option<usize>,
    pub hip_r: Option<usize>,
    pub pec_l: Option<usize>,
    pub pec_r: Option<usize>,
    /// 32 exact 24-bit floats packing 4-bit body-group IDs for joints `0..192`
    /// (`0` = head, `1..=8` = `body_bones[grp - 1]`, `9` = pass-through).
    pub joint_group_words: [f32; 32],
    /// The fitted BUTT joint and its saved pose before the body springs run.
    butt_binding: Option<(usize, usize)>,
}

impl HairRig {
    pub fn new(rig: &Rig) -> Option<Self> {
        let j = |name: &str| rig.names.get(name).copied();
        let head = j("mHead")?;
        let skull = j("mSkull");
        let neck = j("mNeck");
        let chest = j("mChest");
        let torso = j("mTorso");
        let pelvis = rig.pelvis;
        let collar_l = j("mCollarLeft");
        let collar_r = j("mCollarRight");
        let shoulder_l = j("mShoulderLeft");
        let shoulder_r = j("mShoulderRight");

        let body_bones = [neck, chest, torso, Some(pelvis), collar_l, collar_r, shoulder_l, shoulder_r];

        // Classify every joint `0..192` into its nearest un-skin group by direct match
        // first, then walking `rig.parent` upward (automatically covers all child collision
        // volumes `HEAD`, `NECK`, `CHEST`, `UPPER_BACK`, `LEFT_PEC`, `RIGHT_PEC`, `BELLY`,
        // `LOWER_BACK`, `L/R_CLAVICLE`, `L/R_UPPER_ARM`, `PELVIS`, and Bento spine bones!).
        let spine3 = j("mSpine3");
        let spine4 = j("mSpine4");
        let spine1 = j("mSpine1");
        let spine2 = j("mSpine2");

        let classify_joint = |idx: usize| -> u32 {
            if idx == head || Some(idx) == skull {
                return 0;
            }
            if Some(idx) == spine3 || Some(idx) == spine4 {
                return 2; // mChest group
            }
            if Some(idx) == spine1 || Some(idx) == spine2 {
                return 3; // mTorso group
            }
            let mut cur = Some(idx);
            let mut hops = 0u32;
            while let Some(c) = cur {
                if hops > 32 {
                    break;
                }
                hops += 1;
                if c == head || Some(c) == skull {
                    return 0;
                }
                for (g, &bone) in body_bones.iter().enumerate() {
                    if bone == Some(c) {
                        return (g + 1) as u32;
                    }
                }
                cur = rig.parent.get(c).copied().flatten();
            }
            9
        };

        let mut joint_group_words = [0.0f32; 32];
        for (word_i, dst) in joint_group_words.iter_mut().enumerate() {
            let mut packed = 0u32;
            for lane in 0..6usize {
                let joint_idx = word_i * 6 + lane;
                let grp = if joint_idx < rig.len() { classify_joint(joint_idx) } else { 9 };
                packed |= (grp & 0xF) << (lane * 4);
            }
            // Exact 24-bit integer stored in f32 mantissa (zero NaN risk, exact `u32(val)` in WGSL).
            *dst = packed as f32;
        }

        Some(Self {
            pelvis,
            head,
            skull,
            body_bones,
            elbow_l: j("mElbowLeft"),
            elbow_r: j("mElbowRight"),
            wrist_l: j("mWristLeft"),
            wrist_r: j("mWristRight"),
            hip_l: j("mHipLeft"),
            hip_r: j("mHipRight"),
            pec_l: j("LEFT_PEC"),
            pec_r: j("RIGHT_PEC"),
            joint_group_words,
            butt_binding: j("BUTT").and_then(|joint| super::skin_binds::saved_pelvic_joint(rig, joint).map(|saved| (joint, saved))),
        })
    }
}

fn is_head_hair_bone(name: &str) -> bool {
    matches!(name, "mHead" | "HEAD" | "mSkull" | "Skull")
}

fn is_non_hair_bone(name: &str) -> bool {
    name.starts_with("mFace")
        || name.starts_with("mEye")
        || name.starts_with("mElbow")
        || name.starts_with("mWrist")
        || name.starts_with("mHand")
        || name.starts_with("mHip")
        || name.starts_with("mKnee")
        || name.starts_with("mAnkle")
        || name.starts_with("mFoot")
        || name.starts_with("mToe")
        || name.starts_with("mTail")
        || name.starts_with("mWing")
        || name.starts_with("mGroin")
        || name.starts_with("mHind")
        || matches!(
            name,
            "Left Ear"
                | "Right Ear"
                | "Alt Left Ear"
                | "Alt Right Ear"
                | "L_LOWER_ARM"
                | "R_LOWER_ARM"
                | "L_HAND"
                | "R_HAND"
                | "L_UPPER_LEG"
                | "R_UPPER_LEG"
                | "L_LOWER_LEG"
                | "R_LOWER_LEG"
                | "L_FOOT"
                | "R_FOOT"
        )
}

fn is_hair_trunk_bone(name: &str) -> bool {
    matches!(
        name,
        "mChest"
            | "mTorso"
            | "mPelvis"
            | "mSpine1"
            | "mSpine2"
            | "mSpine3"
            | "mSpine4"
            | "mCollarLeft"
            | "mCollarRight"
            | "mShoulderLeft"
            | "mShoulderRight"
            | "CHEST"
            | "UPPER_BACK"
            | "LOWER_BACK"
            | "BELLY"
            | "BUTT"
            | "PELVIS"
            | "L_CLAVICLE"
            | "R_CLAVICLE"
            | "L_UPPER_ARM"
            | "R_UPPER_ARM"
            | "LEFT_PEC"
            | "RIGHT_PEC"
    )
}

/// Prefer weighted joints: some exporters also list unused face and limb bones.
/// A rig that spans the head and torso can carry incidental weights on these
/// bones. A head-mounted mesh can also use only chest and shoulder weights.
fn skin_is_hair_candidate(skin: &SkinInfo, bounds: Option<&[JointBounds]>, head_attachment: bool) -> bool {
    let mut head = false;
    let mut trunk = false;
    let mut unrelated = false;
    let mut note = |name: &str| {
        head |= is_head_hair_bone(name) || matches!(name, "mNeck" | "NECK");
        trunk |= is_hair_trunk_bone(name);
        unrelated |= is_non_hair_bone(name);
    };
    if let Some(bounds) = bounds.filter(|bounds| !bounds.is_empty()) {
        for bound in bounds {
            if let Some(name) = skin.joint_names.get(bound.joint as usize) {
                note(name);
            }
        }
    } else {
        for name in &skin.joint_names {
            note(name);
        }
    }
    if unrelated {
        head && trunk
    } else {
        head || (head_attachment && trunk)
    }
}

#[inline]
fn smootherstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0).max(1e-5)).clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline]
fn hair_soft_max0(a: f32, b: f32, k: f32) -> f32 {
    let m = a.max(b);
    let mn = a.min(b);
    if mn <= 1e-6 {
        return m;
    }
    let h = (k - (m - mn)).max(0.0) / k;
    let fade = smoothstep(0.0, k, mn);
    m + h * h * k * 0.25 * fade
}

/// Compute the avatar's rest-pose close-hugging $C^2$ asymmetric cranium dome `(center_h, radii)`
/// in `mHead` local space. Hugs closely around the actual skull (`0.118, 0.108, 0.148`) so the
/// quintic falloff starts feather-soft right near the head with zero sharp transition creases.
pub fn skull_shell_in_head(hrig: &HairRig, neutral: &[Mat4]) -> (Vec3, Vec3) {
    let head_m = neutral.get(hrig.head).copied().unwrap_or(Mat4::IDENTITY);
    let head_inv = head_m.inverse();
    let skull_h = hrig
        .skull
        .and_then(|s| neutral.get(s).copied())
        .map(|m| head_inv.transform_point3(m.w_axis.truncate()))
        .filter(|v| v.is_finite() && v.length() > 0.02 && v.length() < 0.30)
        .unwrap_or(Vec3::new(0.0, 0.0, 0.079));
    let head_scale = (skull_h.length() / 0.079).clamp(0.65, 1.65);
    let center = skull_h * 0.70 + Vec3::new(0.010 * head_scale, 0.0, 0.0);
    let radii = Vec3::new(0.118, 0.108, 0.148) * head_scale;
    (center, radii)
}

/// Distance `s_away` outside the close-hugging $C^2$ scalp dome and anatomical hairline in
/// `mHead` local rest space (100% identical to `object.wgsl` and `rt_common.wgsl`).
#[inline]
pub fn scalp_away_distance(p_h: Vec3, skull_center_h: Vec3, skull_radii: Vec3) -> f32 {
    let r_up = skull_radii.max(Vec3::splat(0.05));
    let hs = (r_up.x / 0.118).clamp(0.65, 1.65);
    let rel = p_h - skull_center_h;
    let rz_t = smootherstep(-0.055 * hs, 0.065 * hs, rel.z);
    let rz = r_up.z * (0.56 + 0.44 * rz_t);
    let r_eff = Vec3::new(r_up.x, r_up.y, rz);
    let r_avg = (r_eff.x + r_eff.y + r_eff.z) * (1.0 / 3.0);
    let d_scalp = ((rel / r_eff).length() - 1.0).max(0.0) * r_avg;
    let front_t = smootherstep(-0.065 * hs, 0.055 * hs, rel.x);
    let z_line = (-0.032 + 0.058 * front_t) * hs;
    let d_drop = (z_line - p_h.z).max(0.0);
    let base = hair_soft_max0(d_scalp, d_drop, 0.032 * hs);
    // A fringe can run a long way down the face while staying fairly close to the dome.
    // Blend its hanging length in only after it clears the shell at the front or temples.
    let front_side = smootherstep(-0.005 * hs, 0.060 * hs, rel.x + 0.50 * rel.y.abs());
    let detached = smootherstep(0.006 * hs, 0.031 * hs, d_scalp);
    let fall = (0.060 * hs - rel.z).max(0.0);
    let fringe = (1.35 * fall + d_scalp).min(0.22 * hs);
    base + front_side * detached * (fringe - base).max(0.0)
}

/// Only the name of the worn linkset opts it in. Geometry determines which vertices move.
pub fn classify_hair_attachment(
    named_hair: bool,
    is_system_skin: bool,
    skin: Option<&SkinInfo>,
    bounds: Option<&[JointBounds]>,
    head_attachment: bool,
) -> HairKind {
    if !named_hair || is_system_skin {
        return HairKind::None;
    }
    match skin {
        Some(skin) if skin_is_hair_candidate(skin, bounds, head_attachment) => HairKind::Rigged,
        None if head_attachment => HairKind::UnriggedSkull,
        _ => HairKind::None,
    }
}

/// Input descriptor for one worn hair mesh passed to [`HairGeometry::measure`].
pub struct HairMeshInput<'a> {
    pub kind: HairKind,
    pub skin: Option<&'a SkinInfo>,
    pub joint_bounds: Option<&'a [JointBounds]>,
    pub pick_faces: Option<&'a [Option<PickFace>]>,
    /// Original texture-entry indices hidden by the current style.
    pub hidden_faces: u64,
    /// For `UnriggedSkull`: transform mapping mesh-local vertices directly into `mHead` rest space.
    pub unrigged_to_head: Option<Mat4>,
}

fn visible_hair_faces(faces: &[Option<PickFace>], hidden: u64) -> impl Iterator<Item = &PickFace> {
    faces.iter().enumerate().filter_map(move |(i, face)| {
        face.as_ref()
            .filter(|f| !f.positions.is_empty() && super::hair_chest::face_shown(hidden, i))
    })
}

// A hidden variant must not return through the joint-bounds fallback.
// Keep waiting for geometry that has not arrived yet.
pub(super) fn all_hair_hidden(faces: &[Option<PickFace>], hidden: u64) -> bool {
    hidden != 0 && faces.iter().flatten().any(|f| !f.positions.is_empty()) && visible_hair_faces(faces, hidden).next().is_none()
}

/// Measured rest-pose geometry for one directional 4-link hair guide strand.
#[derive(Clone, Copy, Debug)]
pub struct HairStrandGeom {
    pub active: bool,
    /// Directional lobe center in `mHead` local rest space (unit).
    pub zone_dir_h: Vec3,
    /// Lobe cosine sharpness exponent.
    pub sharpness: f32,
    /// Scalp-exit anchor in `mHead` local rest space.
    pub root_h: Vec3,
    /// Measured natural hang direction in `mHead` local rest space (unit).
    pub hang_h: Vec3,
    /// Measured total strand length (m) from scalp root to hair tips.
    pub total_length: f32,
    /// 4-link chain geometry in link-local space (used directly by `ChainState<4>`).
    pub chain: ChainGeometry<HAIR_LINKS>,
    /// Half-width of loose hair across the guide, estimated from the mesh.
    contact_span: f32,
}

impl Default for HairStrandGeom {
    fn default() -> Self {
        Self {
            active: false,
            zone_dir_h: Vec3::NEG_X,
            sharpness: 2.5,
            root_h: Vec3::ZERO,
            hang_h: Vec3::NEG_Z,
            total_length: 0.0,
            chain: ChainGeometry::default(),
            contact_span: 0.0,
        }
    }
}

// Inner depth on the two sides of a hairstyle at six heights in head-rest
// space. Mirror the back into positive X to give both stacks the same units.
// Measure the whole hairstyle once, including separate mesh attachments.
// Measuring each ribbon alone cannot distinguish stacked, flat sheets.
struct LayerSamples([[[u32; 64]; 2]; 6]);

impl LayerSamples {
    fn add(&mut self, rel: Vec3) {
        if !(0.10..0.70).contains(&-rel.z) || !(0.020..0.254).contains(&rel.x) || rel.y.abs() > 0.21 {
            return;
        }
        let row = ((-rel.z - 0.10) * 10.0) as usize;
        let bin = (rel.x * 250.0).round() as usize;
        self.0[row.min(5)][usize::from(rel.y >= 0.0)][bin.min(63)] += 1;
    }

    fn finish(self) -> HairLayers {
        // Ignore isolated vertices behind a lock. Four six-bit depths
        // (4 mm per bin) fit in one float of H[63] (back) or H[64] (front).
        let mut packed = [0; 3];
        for (row, sides) in self.0.iter().enumerate() {
            for (side, samples) in sides.iter().enumerate() {
                let count = samples.iter().sum::<u32>();
                if count < 3 {
                    continue;
                }
                let mut seen = 0;
                for (bin, &n) in samples.iter().enumerate() {
                    seen += n;
                    if seen > count / 10 {
                        packed[row / 2] |= (bin as u32) << (12 * (row % 2) + 6 * side);
                        break;
                    }
                }
            }
        }
        HairLayers(packed)
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct HairLayers([u32; 3]);

impl HairLayers {
    // Match hair_layer_row in both shaders. Empty rows contribute
    // neither depth nor weight, so sparse styles fade to ordinary contact.
    fn sample(self, rel: Vec3) -> (f32, f32) {
        let side = smoothstep(-0.05, 0.05, rel.y);
        let row = |i: usize| {
            let pair = self.0[i / 2] >> (12 * (i % 2));
            let a = (pair & 63) as f32;
            let b = ((pair >> 6) & 63) as f32;
            glam::Vec2::new(a, a.min(1.0)).lerp(glam::Vec2::new(b, b.min(1.0)), side)
        };
        let v = (-10.0 * rel.z - 1.5).clamp(0.0, 5.0);
        let i = (v as usize).min(4);
        let hit = row(i).lerp(row(i + 1), v - i as f32);
        (hit.x * 0.004 / hit.y.max(1e-5), hit.y)
    }

    // The guide is straight in the reference pose. Where a sculpted
    // lock already curves out in front of it, test the inside sheet
    // against the chest so this bend is not added twice.
    fn guide_offset(self, rel: Vec3, scale: f32) -> f32 {
        let (inner, weight) = self.sample(rel / scale);
        (inner * scale - rel.x).clamp(0.0, 0.04 * scale) * weight
    }

    #[cfg(test)]
    fn padding(self, rel: Vec3, scale: f32, long_w: f32) -> f32 {
        let (inner, weight) = self.sample(rel / scale);
        let drop = -rel.z / scale;
        let collar = smoothstep(0.0, 0.12, long_w) * smoothstep(0.065, 0.19, drop) * (1.0 - smoothstep(0.20, 0.345, drop));
        let depth = (rel.x / scale - inner - 0.002 + collar * 0.006).max(0.0);
        let ratio = depth / (0.048 + 0.012 * collar);
        let gain = 0.56 * long_w * (1.0 - collar) + 0.74 * collar;
        weight * scale * gain * depth / (1.0 + ratio * ratio).sqrt()
    }

    #[cfg(test)]
    fn back_padding(self, rel: Vec3, scale: f32, rear: f32) -> f32 {
        let (inner, weight) = self.sample(rel / scale);
        let raw = -rel.x / scale - inner;
        let depth = 0.5 * (raw + (raw * raw + 0.0001).sqrt());
        let pad = scale * 0.72 * depth / (1.0 + (depth / 0.068).powi(2)).sqrt();
        pad * weight * rear * smoothstep(0.06 * scale, 0.20 * scale, -rel.z)
    }
}

/// Measured per-avatar hair silhouette (computed once per outfit/appearance rebuild).
#[derive(Clone, Debug)]
pub struct HairGeometry {
    pub skull_center_h: Vec3,
    pub skull_radii: Vec3,
    pub max_length: f32,
    pub strands: [HairStrandGeom; HAIR_STRANDS],
    pub active_mask: u8,
    pub pending_mesh: bool,
    /// True when back hair exits through a gathered center ponytail/tie rather than wide
    /// shoulder-spanning loose hair, so leaning forward glides all back strands coherently
    /// over one shoulder instead of splitting down the middle through the neck/back.
    pub ponytail_gathered: bool,
    /// Resting lateral offset (`+Y` = left, `-Y` = right) of back hair near the scalp exit.
    pub back_y_bias: f32,
    pub(super) front_layers: HairLayers,
    pub(super) rear_layers: HairLayers,
    pub(super) pec_fit: [Option<PecFit>; 2],
    pub(super) wall_fit: Option<WallFit>,
    pub(super) body_map: Option<Arc<BodySurfaceMap>>,
    /// Base index in `skin_binds` where the 32-slice `body_map` is uploaded for GPU shaders.
    pub(super) body_map_base: Option<u32>,
    /// Shared with soft tissue even when the hair strength is zero.
    pub(super) body_cage: Option<Arc<super::body_proxy::BodyCage>>,
    pub(super) live_surface: Option<Arc<super::hair_live::Surface>>,
    pub(super) limb_fit: LimbFit,
}

impl Default for HairGeometry {
    fn default() -> Self {
        Self {
            skull_center_h: Vec3::new(0.010, 0.0, 0.055),
            skull_radii: Vec3::new(0.118, 0.108, 0.148),
            max_length: 0.0,
            strands: [HairStrandGeom::default(); HAIR_STRANDS],
            active_mask: 0,
            pending_mesh: false,
            ponytail_gathered: false,
            back_y_bias: 0.0,
            front_layers: HairLayers::default(),
            rear_layers: HairLayers::default(),
            pec_fit: [None; 2],
            wall_fit: None,
            body_map: None,
            body_map_base: None,
            body_cage: None,
            live_surface: None,
            limb_fit: LimbFit::default(),
        }
    }
}

impl HairGeometry {
    #[inline]
    pub fn has_any(&self) -> bool {
        self.active_mask != 0
    }

    /// Measure all worn hair meshes into 6 directional 4-link guide strands in `mHead` rest space.
    /// Samples real mesh vertices (`pick_faces`) whenever loaded so side bangs, shoulder locks,
    /// and ponytails each measure their true exact root exit, hang direction, and length without
    /// empty-air AABB inflation.
    pub fn measure<'a>(hrig: &HairRig, rig: &Rig, base: &SkeletonBase, meshes: impl Iterator<Item = HairMeshInput<'a>>) -> Self {
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let (skull_center_h, skull_radii) = skull_shell_in_head(hrig, &neutral);
        let head_inv = neutral.get(hrig.head).copied().unwrap_or(Mat4::IDENTITY).inverse();
        let head_scale = (skull_radii.x / 0.118).clamp(0.65, 1.65);

        struct ZoneAcc {
            side_sum: f32,
            side_sq_sum: f32,
            side_count: u32,
            root_sum: Vec3,
            root_w: f32,
            distal_sum: Vec3,
            distal_w: f32,
            max_reach: f32,
            max_away: f32,
            samples: u32,
        }
        let mut acc: [ZoneAcc; HAIR_STRANDS] = std::array::from_fn(|_| ZoneAcc {
            side_sum: 0.0,
            side_sq_sum: 0.0,
            side_count: 0,
            root_sum: Vec3::ZERO,
            root_w: 0.0,
            distal_sum: Vec3::ZERO,
            distal_w: 0.0,
            max_reach: 0.0,
            max_away: 0.0,
            samples: 0,
        });
        let mut pending_mesh = false;
        let mut layers = LayerSamples([[[0; 64]; 2]; 6]);
        let mut rear = LayerSamples([[[0; 64]; 2]; 6]);
        let mut back_exit_n = 0u32;
        let mut back_exit_y_sum = 0.0f32;
        let mut back_exit_y2_sum = 0.0f32;

        let mut add_point = |ph: Vec3, from_mesh: bool| {
            if !ph.is_finite() || ph.length_squared() > 1.8 * 1.8 {
                return;
            }
            let away = scalp_away_distance(ph, skull_center_h, skull_radii);
            if away < 0.020 {
                return;
            }
            let rel = ph - skull_center_h;
            if from_mesh {
                let p = rel / head_scale;
                if p.x < 0.0 {
                    rear.add(Vec3::new(-p.x, p.y, p.z));
                } else {
                    layers.add(p);
                }
            }
            if rel.x < -0.055 * head_scale && away >= 0.040 && away < 0.200 * head_scale {
                back_exit_n += 1;
                back_exit_y_sum += rel.y;
                back_exit_y2_sum += rel.y * rel.y;
            }
            let Some(dir) = Vec3::new(rel.x, rel.y, rel.z.min(-0.02)).try_normalize() else {
                return;
            };
            // Assign point to its primary directional zone around the head.
            let mut best_z = 0usize;
            let mut best_dot = f32::NEG_INFINITY;
            for (z, &zd) in ZONE_DIRS_H.iter().enumerate() {
                let d = dir.dot(zd);
                if d > best_dot {
                    best_dot = d;
                    best_z = z;
                }
            }
            let a = &mut acc[best_z];
            a.samples += 1;
            a.max_away = a.max_away.max(away);
            let default_root = skull_center_h + ZONE_DEFAULT_ROOT_OFF[best_z] * head_scale;
            let reach = ph.distance(default_root);
            a.max_reach = a.max_reach.max(reach);
            // Temple and fringe guides pivot above the cheek. Lower, loose samples
            // measure the hanging length without pulling the root down toward the tip.
            if away < 0.075 && (best_z < 3 || rel.z > 0.016 * head_scale) {
                let rw = (1.0 - (away - 0.020) / 0.060).max(0.05);
                a.root_sum += ph * rw;
                a.root_w += rw;
            }
            if from_mesh && away > 0.12 && rel.z < -0.12 {
                let side = rel.dot(hair_contact_axis(ZONE_DIRS_H[best_z]));
                a.side_sum += side;
                a.side_sq_sum += side * side;
                a.side_count += 1;
            }
            if away > 0.045 {
                let dw = away.min(0.65);
                a.distal_sum += ph * dw;
                a.distal_w += dw;
            }
        };

        for item in meshes {
            match item.kind {
                HairKind::None => continue,
                HairKind::Rigged => {
                    let Some(skin) = item.skin else {
                        continue;
                    };
                    // Prefer real bind-pose mesh vertices (`pick_faces`) mapped through the head
                    // bind matrix so side bangs and ponytails each get exact per-zone lengths!
                    let mut sampled_verts = false;
                    if let Some(faces) = item.pick_faces {
                        let head_bind_idx = ["mHead", "HEAD", "mSkull", "mNeck"]
                            .iter()
                            .find_map(|target| skin.joint_names.iter().position(|n| n == target))
                            .or_else(|| {
                                item.joint_bounds.and_then(|bs| {
                                    bs.iter()
                                        .map(|b| b.joint as usize)
                                        .find(|&i| skin.joint_names.get(i).is_some_and(|name| !is_non_hair_bone(name)))
                                })
                            });
                        if let Some(bi) = head_bind_idx
                            && let (Some(name), Some(&ib_raw)) = (skin.joint_names.get(bi), skin.inverse_bind.get(bi))
                        {
                            let (joint, ib) = rig.skin_bind(name, ib_raw);
                            let jw = neutral.get(joint).copied().unwrap_or(Mat4::IDENTITY);
                            let to_h = head_inv * jw * ib;
                            for face in visible_hair_faces(faces, item.hidden_faces) {
                                let n = face.positions.len();
                                sampled_verts = true;
                                let stride = (n / 512).max(1);
                                for p in face.positions.iter().step_by(stride) {
                                    add_point(to_h.transform_point3(Vec3::from_array(*p)), true);
                                }
                            }
                        }
                    }
                    if !sampled_verts {
                        if let Some(bounds) = item.joint_bounds
                            && !bounds.is_empty()
                        {
                            for b in bounds {
                                let bi = b.joint as usize;
                                let (Some(name), Some(&ib_raw)) = (skin.joint_names.get(bi), skin.inverse_bind.get(bi)) else {
                                    continue;
                                };
                                if is_non_hair_bone(name) {
                                    continue;
                                }
                                let (joint, ib) = rig.skin_bind(name, ib_raw);
                                let jw = neutral.get(joint).copied().unwrap_or(Mat4::IDENTITY);
                                let to_h = head_inv * jw * ib;
                                // Fallback when `pick_faces` is unavailable (e.g. headless fixtures).
                                let mid = 0.5 * (b.min + b.max);
                                for mask in 0..8u8 {
                                    let c = Vec3::new(
                                        if mask & 1 != 0 { b.max.x } else { b.min.x },
                                        if mask & 2 != 0 { b.max.y } else { b.min.y },
                                        if mask & 4 != 0 { b.max.z } else { b.min.z },
                                    );
                                    add_point(to_h.transform_point3(c), false);
                                }
                                add_point(to_h.transform_point3(mid), false);
                                add_point(to_h.transform_point3(Vec3::new(mid.x, mid.y, b.min.z)), false);
                                add_point(to_h.transform_point3(Vec3::new(b.min.x, mid.y, b.min.z)), false);
                                add_point(to_h.transform_point3(Vec3::new(b.max.x, mid.y, b.min.z)), false);
                                add_point(to_h.transform_point3(Vec3::new(mid.x, b.min.y, b.min.z)), false);
                                add_point(to_h.transform_point3(Vec3::new(mid.x, b.max.y, b.min.z)), false);
                            }
                        } else {
                            pending_mesh = true;
                        }
                    }
                }
                HairKind::UnriggedSkull => {
                    let Some(to_h) = item.unrigged_to_head else {
                        continue;
                    };
                    let mut sampled = false;
                    if let Some(faces) = item.pick_faces {
                        for face in visible_hair_faces(faces, item.hidden_faces) {
                            let n = face.positions.len();
                            sampled = true;
                            let stride = (n / 512).max(1);
                            for p in face.positions.iter().step_by(stride) {
                                add_point(to_h.transform_point3(Vec3::from_array(*p)), true);
                            }
                        }
                    }
                    if !sampled {
                        pending_mesh = true;
                    }
                }
            }
        }

        let mut strands = [HairStrandGeom::default(); HAIR_STRANDS];
        let mut active_mask = 0u8;
        let mut max_length = 0.0f32;

        // First build directly populated zones (lower per-zone threshold `ZONE_MIN_AWAY_M`
        // guarantees medium/long side bangs always receive dedicated exact-length strands!).
        for z in 0..HAIR_STRANDS {
            let a = &acc[z];
            if a.samples == 0 || a.max_away < ZONE_MIN_AWAY_M {
                continue;
            }
            let default_root = skull_center_h + ZONE_DEFAULT_ROOT_OFF[z] * head_scale;
            let root_h = if a.root_w > 1e-4 {
                let measured_root = a.root_sum / a.root_w;
                // Keep scalp exit anchored right at the hair-tie / temple hairline so the entire
                // free-hanging length below the tie maps cleanly onto links 0..3.
                let off = measured_root - skull_center_h;
                let max_r = skull_radii.x * 1.18;
                skull_center_h + off.clamp_length_max(max_r)
            } else {
                default_root
            };
            let hang_h = if a.distal_w > 1e-4 {
                let d_avg = a.distal_sum / a.distal_w;
                let raw = (d_avg - root_h).normalize_or(ZONE_DEFAULT_HANG[z]);
                // Keep natural hang mostly downward so resting hair never points straight up.
                let blended = (raw * 0.72 + ZONE_DEFAULT_HANG[z] * 0.28).normalize_or(ZONE_DEFAULT_HANG[z]);
                if blended.z > 0.15 {
                    Vec3::new(blended.x, blended.y, -0.35).normalize_or(ZONE_DEFAULT_HANG[z])
                } else {
                    blended
                }
            } else {
                ZONE_DEFAULT_HANG[z]
            };
            let total_length = a.max_reach.max(a.max_away * 1.15).clamp(0.10, 1.05);
            let mut strand = build_strand_geom(z, root_h, hang_h, total_length);
            if a.side_count >= 8 && total_length >= 0.24 {
                let n = a.side_count as f32;
                let spread = (a.side_sq_sum / n - (a.side_sum / n).powi(2)).max(0.0).sqrt();
                if spread >= 0.016 {
                    strand.contact_span = (1.5 * spread).clamp(0.024, 0.075);
                }
            }
            strands[z] = strand;
            active_mask |= 1 << z;
            max_length = max_length.max(total_length);
        }

        let back_exit_rms_y = if back_exit_n > 0 {
            (back_exit_y2_sum / back_exit_n as f32).sqrt()
        } else {
            0.0
        };
        let back_y_bias = if back_exit_n > 0 {
            back_exit_y_sum / back_exit_n as f32
        } else {
            0.0
        };
        let side_back_samples = acc[1].samples + acc[2].samples;
        let ponytail_gathered = (active_mask & 1) != 0
            && (acc[1].samples == 0
                || acc[2].samples == 0
                || (back_exit_n >= 4 && back_exit_rms_y < 0.072 * head_scale)
                || acc[0].samples >= side_back_samples.max(1));

        // If a central ponytail (zone 0) is active, ensure its immediate back-left/back-right
        // neighbors (zones 1 & 2) also have companion strands so thick ponytails drape smoothly
        // over both shoulders without any sudden lateral edge drop-off. For gathered ponytails,
        // keep synthetic companions anchored close to the hair-tie so twisting the head never
        // swings phantom roots forward over the shoulder!
        if (active_mask & 1) != 0 {
            let pony_len = strands[0].total_length;
            let pony_root = strands[0].root_h;
            let pony_hang = strands[0].hang_h;
            for z in [1usize, 2usize] {
                if (active_mask & (1 << z)) == 0 {
                    let side = if z == 1 { 1.0 } else { -1.0 };
                    let (root_h, hang_h, len_scale) = if ponytail_gathered {
                        (
                            Vec3::new(pony_root.x, pony_root.y + side * 0.028 * head_scale, pony_root.z * 0.94),
                            (pony_hang + Vec3::new(0.0, side * 0.05, 0.0)).normalize_or(pony_hang),
                            0.92,
                        )
                    } else {
                        (
                            Vec3::new(pony_root.x, side * 0.065 * head_scale, pony_root.z * 0.85),
                            ZONE_DEFAULT_HANG[z],
                            0.82,
                        )
                    };
                    let len = (pony_len * len_scale).clamp(0.14, 0.95);
                    strands[z] = build_strand_geom(z, root_h, hang_h, len);
                    active_mask |= 1 << z;
                }
            }
        }

        Self {
            skull_center_h,
            skull_radii,
            max_length,
            strands,
            active_mask,
            pending_mesh,
            ponytail_gathered,
            back_y_bias,
            front_layers: layers.finish(),
            rear_layers: rear.finish(),
            pec_fit: [None; 2],
            wall_fit: None,
            body_map: None,
            body_map_base: None,
            body_cage: None,
            live_surface: None,
            limb_fit: LimbFit::default(),
        }
    }
}

fn build_strand_geom(zone: usize, root_h: Vec3, hang_h: Vec3, total_length: f32) -> HairStrandGeom {
    let dir = hang_h.normalize_or(Vec3::NEG_Z);
    // Progressive link spacing: slightly shorter near root (smoother arch over hair-tie/shoulders),
    // slightly longer down the free flowing tips.
    const FRACS: [f32; HAIR_LINKS] = [0.21, 0.24, 0.27, 0.28];
    let mut link_lens = [0.0f32; HAIR_LINKS];
    let mut link_vecs = [Vec3::ZERO; HAIR_LINKS];
    for i in 0..HAIR_LINKS {
        let l = (total_length * FRACS[i]).max(0.03);
        link_lens[i] = l;
        link_vecs[i] = dir * l;
    }
    HairStrandGeom {
        active: true,
        zone_dir_h: ZONE_DIRS_H[zone],
        sharpness: ZONE_SHARPNESS[zone],
        root_h,
        hang_h: dir,
        total_length,
        contact_span: 0.0,
        chain: ChainGeometry {
            active_links: HAIR_LINKS,
            total_length,
            link_vecs,
            link_lens,
            from_mesh_bounds: true,
        },
    }
}

/// Transverse axis used for both measuring guide spread and attaching the render mesh.
fn hair_contact_axis(zone: Vec3) -> Vec3 {
    Vec3::new(-zone.y, zone.x, 0.0).normalize_or(Vec3::Y)
}

// A caught edge can be many centimetres behind the central guide. Limit
// differential motion by the width it has to bend across. Stretching along
// that width takes less travel than bending perpendicular to it. Scale the
// whole curve together so the Hermite tangents and shading rotations agree.
fn contact_lane_gain(delta: Mat4, axis: Vec3, span: f32) -> f32 {
    let peak = delta
        .to_cols_array_2d()
        .into_iter()
        .map(|v| {
            let d = Vec4::from_array(v).truncate();
            let across = d.dot(axis);
            d.length_squared() + 3.0 * across * across
        })
        .fold(0.0, f32::max);
    let limit = (0.64 * span).max(1e-4);
    (1.0 + peak / (limit * limit)).sqrt().recip()
}

// Adjacent sheets can have opposite response times. Keep their mean
// trajectory and their relative motion along the hair, but soften excess
// lag through the lock. Work on the four guide knots, not every vertex.
fn limit_rear_lag(center: &mut Mat4, spread: &mut Mat4, axes: [Vec3; HAIR_LINKS], scale: f32) {
    for (i, axis) in axes.into_iter().enumerate() {
        let depth = spread.col(i).truncate().dot(axis);
        let excess = (depth.abs() - 0.0015 * scale).max(0.0);
        if excess > 0.0 {
            let along = smootherstep(0.075 * scale, 0.20 * scale, center.col(i).w);
            let ratio = excess / (0.0025 * scale);
            let removed = axis * (depth.signum() * along * excess * (1.0 - (1.0 + ratio * ratio).sqrt().recip()));
            *center.col_mut(i) += (0.5 * removed).extend(0.0);
            *spread.col_mut(i) -= removed.extend(0.0);
        }
    }
}

// Convert a sample partway down a rigid link into a tip correction. The
// pivot stays fixed, so a displacement at fraction u needs 1/u as much tip
// travel. Ease the change of contact instead of switching winners abruptly.
fn hair_link_contact(tip: Vec3, middle: Vec3, limit: f32) -> Vec3 {
    let middle = middle / HAIR_MID_SAMPLE;
    let tip_len = tip.length();
    let middle_len = middle.length();
    let blend = (0.35 * tip_len.max(middle_len)).max(1e-5);
    middle
        .lerp(tip, smoothstep(-blend, blend, tip_len - middle_len))
        .clamp_length_max(limit)
}

const HAIR_MID_SAMPLE: f32 = 0.55;

fn contact_lane(strand: &HairStrandGeom, side: usize) -> ChainGeometry<HAIR_LINKS> {
    let offset = hair_contact_axis(strand.zone_dir_h) * strand.contact_span * (2.0 * side as f32 - 1.0);
    let mut chain = strand.chain;
    for (k, link) in chain.link_vecs.iter_mut().enumerate() {
        let u = k as f32 / HAIR_LINKS as f32;
        let next = (k + 1) as f32 / HAIR_LINKS as f32;
        *link = (*link + offset * (next * next - u * u)).normalize_or(strand.hang_h) * chain.link_lens[k];
    }
    chain
}

/// Per-frame world-anchored kinematic snapshot for all 6 hair guide strands.
#[derive(Clone, Copy, Debug)]
pub struct HairPose {
    pub valid: bool,
    pub skel_pos: Vec3,
    pub skel_rot: Quat,
    pub skel_scale: Vec3,
    pub head_pos: Vec3,
    pub head_rot: Quat,
    pub chest_pos: Vec3,
    pub chest_rot: Quat,
    // Endpoints of the lower back while the fitted surface streams.
    lower_back: [Vec3; 2],
    pub floor_z_world: Option<f32>,
    /// Left & right thigh forward pitch cosines (`mHipLeft`/`mHipRight`) for smooth walking bob.
    pub thigh_fwd: [f32; 2],
    /// Live outdoor-sheltered world wind velocity (m/s) sampled from SL region wind.
    pub wind_world: Vec3,
}

impl Default for HairPose {
    fn default() -> Self {
        Self {
            valid: false,
            skel_pos: Vec3::ZERO,
            skel_rot: Quat::IDENTITY,
            skel_scale: Vec3::ONE,
            head_pos: Vec3::ZERO,
            head_rot: Quat::IDENTITY,
            chest_pos: Vec3::ZERO,
            chest_rot: Quat::IDENTITY,
            lower_back: [Vec3::ZERO; 2],
            floor_z_world: None,
            thigh_fwd: [0.0; 2],
            wind_world: Vec3::ZERO,
        }
    }
}

impl HairPose {
    pub fn from_palette(hrig: &HairRig, skel_to_world: Mat4, palette: &[[[f32; 4]; 4]], ground_z: Option<f32>) -> Self {
        let (skel_scale, skel_rot, skel_pos) = skel_to_world.to_scale_rotation_translation();
        if !(skel_pos.is_finite() && skel_rot.is_finite() && skel_scale.is_finite()) {
            return Self::default();
        }
        let Some(hm) = palette.get(hrig.head).map(Mat4::from_cols_array_2d) else {
            return Self::default();
        };
        let (_, hr, hp) = hm.to_scale_rotation_translation();
        if !(hp.is_finite() && hr.is_finite()) {
            return Self::default();
        }
        let pelvis_m = palette.get(hrig.pelvis).map(Mat4::from_cols_array_2d).unwrap_or(Mat4::IDENTITY);
        let (_, pelvis_rot_raw, pelvis_pos) = pelvis_m.to_scale_rotation_translation();
        let pelvis_rot = if pelvis_rot_raw.is_finite() {
            pelvis_rot_raw.normalize()
        } else {
            Quat::IDENTITY
        };
        let (chest_pos, chest_rot) = hrig.body_bones[1]
            .and_then(|j| palette.get(j).map(Mat4::from_cols_array_2d))
            .map(|m| {
                let (_, r, p) = m.to_scale_rotation_translation();
                (
                    if p.is_finite() { p } else { pelvis_pos },
                    if r.is_finite() { r.normalize() } else { pelvis_rot },
                )
            })
            .unwrap_or((pelvis_pos, pelvis_rot));
        let pelvis_fwd = (pelvis_rot * Vec3::X).normalize_or(Vec3::X);
        let thigh_pitch = |hip: Option<usize>| -> f32 {
            let Some(h_idx) = hip else {
                return 0.0;
            };
            let Some(m) = palette.get(h_idx).map(Mat4::from_cols_array_2d) else {
                return 0.0;
            };
            let (_, r, _) = m.to_scale_rotation_translation();
            if !r.is_finite() {
                return 0.0;
            }
            (r.normalize() * Vec3::NEG_Z).dot(pelvis_fwd).clamp(-1.0, 1.0)
        };
        let joint_position = |joint: Option<usize>| {
            joint
                .and_then(|j| palette.get(j))
                .map(|m| Vec4::from_array(m[3]).truncate())
                .filter(|v| v.is_finite())
        };
        let torso = joint_position(hrig.body_bones[2]).unwrap_or(chest_pos.lerp(pelvis_pos, 0.5));
        // Same lower endpoint as LiveSpine while the body mesh loads.
        let body_scale = joint_position(hrig.body_bones[0]).map_or(1.0, |neck| (neck.distance(chest_pos) / 0.251).clamp(0.65, 1.65));
        let hip = pelvis_pos - (pelvis_rot * Vec3::Z) * (0.15 * body_scale);
        Self {
            valid: true,
            skel_pos,
            skel_rot: skel_rot.normalize(),
            skel_scale: skel_scale.max(Vec3::splat(0.1)),
            head_pos: hp,
            head_rot: hr.normalize(),
            chest_pos,
            chest_rot,
            lower_back: [torso, hip],
            // The avatar origin is not a floor when sitting on furniture.
            floor_z_world: ground_z.filter(|z| z.is_finite()),
            thigh_fwd: [thigh_pitch(hrig.hip_l), thigh_pitch(hrig.hip_r)],
            wind_world: Vec3::ZERO,
        }
    }

    /// Attach sheltered world-space wind velocity (m/s) to this pose snapshot.
    #[inline]
    pub fn with_wind(mut self, wind_world: Vec3) -> Self {
        self.wind_world = if wind_world.is_finite() { wind_world } else { Vec3::ZERO };
        self
    }

    pub fn lerp(&self, other: &Self, f: f32) -> Self {
        if !(self.valid && other.valid) {
            return if other.valid { *other } else { *self };
        }
        Self {
            valid: true,
            skel_pos: self.skel_pos.lerp(other.skel_pos, f),
            skel_rot: self.skel_rot.slerp(other.skel_rot, f).normalize(),
            skel_scale: self.skel_scale.lerp(other.skel_scale, f),
            head_pos: self.head_pos.lerp(other.head_pos, f),
            head_rot: self.head_rot.slerp(other.head_rot, f).normalize(),
            chest_pos: self.chest_pos.lerp(other.chest_pos, f),
            chest_rot: self.chest_rot.slerp(other.chest_rot, f).normalize(),
            lower_back: std::array::from_fn(|i| self.lower_back[i].lerp(other.lower_back[i], f)),
            floor_z_world: match (self.floor_z_world, other.floor_z_world) {
                (Some(a), Some(b)) => Some(a + (b - a) * f),
                (_, height) => height,
            },
            thigh_fwd: [
                self.thigh_fwd[0] + (other.thigh_fwd[0] - self.thigh_fwd[0]) * f,
                self.thigh_fwd[1] + (other.thigh_fwd[1] - self.thigh_fwd[1]) * f,
            ],
            wind_world: self.wind_world.lerp(other.wind_world, f),
        }
    }
}

/// Per-frame external world surfaces and body/peer capsules gathered for hair collisions.
#[derive(Clone, Copy, Debug)]
pub struct HairContacts {
    pub surfaces: [AppendageSurface; MAX_HAIR_SURFACES],
    pub capsules: [AppendageCapsule; MAX_HAIR_CAPSULES],
    pub(super) front: Option<ChestSurface>,
    pub(super) body_spine: Option<LiveSpine>,
}

impl Default for HairContacts {
    fn default() -> Self {
        Self {
            surfaces: [AppendageSurface::default(); MAX_HAIR_SURFACES],
            capsules: [AppendageCapsule::default(); MAX_HAIR_CAPSULES],
            front: None,
            body_spine: None,
        }
    }
}

/// Previous-frame simulated world-space strand tip positions for contact probe tracking.
#[derive(Clone, Copy, Debug, Default)]
pub struct HairSimProbes {
    pub tips: [[Option<Vec3>; HAIR_LINKS]; HAIR_STRANDS],
    pub contact_tips: [[[Option<Vec3>; 2]; 2]; HAIR_STRANDS],
}

/// Length-scaled silky air-damped viscoelastic tuning for one 4-link hair strand.
/// Higher aerodynamic damping (`zeta = 0.40..0.52`) eliminates rubbery "jello" wobble,
/// while lighter natural frequencies on side/front bangs (`strand_idx >= 3`) let fine
/// face-framing strands flow with full responsiveness alongside long ponytails.
fn hair_strand_tuning(total_length_m: f32, strand_idx: usize) -> [LinkTuning; HAIR_LINKS] {
    let is_front_or_side = strand_idx >= 3;
    const FREQ_MULT: [f32; HAIR_STRANDS] = [0.95, 1.07, 0.91, 1.08, 0.92, 1.12];
    const ZETA_MULT: [f32; HAIR_STRANDS] = [1.00, 0.94, 1.06, 0.93, 1.05, 0.96];
    let f_var = FREQ_MULT[strand_idx.min(HAIR_STRANDS - 1)];
    let z_var = ZETA_MULT[strand_idx.min(HAIR_STRANDS - 1)];

    let l = total_length_m.clamp(0.10, 1.05);
    let l_norm = ((l - 0.14) / 0.65).clamp(0.0, 1.0);
    // Maintain softer tips while bringing the longer locks back under the scalp sooner.
    let freq_root = (if is_front_or_side { 2.03 } else { 2.25 }) / (l / 0.24).clamp(0.75, 4.5).powf(0.36);
    let bang_gain = if is_front_or_side { 1.08 } else { 1.0 };

    std::array::from_fn(|i| {
        let s = i as f32 / (HAIR_LINKS - 1) as f32;
        // Supple hair-tie/temple hinge (`link 0`) softening further into wispy tips (`link 3`)
        // so the entire upper-to-lower length swings fluidly while the scalp cap stays rigid.
        let freq_i = freq_root * (0.94 - 0.30 * s.powf(0.85)) * f_var;
        // Damp repeated reversals. Leave the tips a little freer than the root.
        let zeta_i = ((0.76 - 0.08 * s) * (1.0 + 0.16 * l_norm) * z_var).clamp(0.56, 0.88);
        let grav_scale = if strand_idx == 5 { 0.92 } else { 1.0 };
        let gravity_i = (2.10 + 2.70 * s.powf(0.90)) * (0.84 + 0.35 * l_norm) * grav_scale;
        let wind_i = (0.50 + 0.72 * s) * (0.85 + 0.35 * l_norm);
        let max_deg = (21.0 + 10.0 * s) * (1.0 - 0.22 * l_norm);
        LinkTuning {
            omega: TAU * freq_i,
            zeta: zeta_i,
            gravity: gravity_i,
            wind_drag: wind_i,
            drive_gain: (0.75 + 0.20 * s.powf(0.85)) * (1.0 - 0.36 * l_norm) * bang_gain,
            max_accel: (8.0 + 4.0 * s) * (1.0 - 0.14 * l_norm),
            couple_gain: if i == 0 { 0.0 } else { 0.34 + 0.12 * s },
            max_angle_rad: max_deg.to_radians(),
            col_max_angle_rad: (88.0 + 18.0 * s).to_radians(),
            link_radius: (0.006 - 0.003 * s) * (0.90 + 0.15 * l_norm),
        }
    })
}

/// Build the 14 precision anatomical hair-to-body tapered capsules in skeleton space:
/// `[0]` Neck, `[1]` Upper Chest Core, `[2..4]` Left/Right Trapezius & Shoulders,
/// `[4..6]` Left/Right Scapula & Ribcage Lobes, `[6..8]` LIVE Shaped Left/Right Breasts,
/// `[8..10]` Left/Right Upper Arms, `[10..12]` Left/Right Forearms & Hands,
/// `[12]` Lower Torso / Pelvis / Butt, `[13]` Cranium / Cheek-Jaw Guard.
/// Shared by both GPU `write_hair_deform` (`H[25..32]`) and CPU `gather_hair_contacts`.
pub fn build_hair_body_capsules(
    hrig: &HairRig,
    erig: Option<&EnhancedRig>,
    rig: &Rig,
    base: &SkeletonBase,
    geom: &HairGeometry,
    palette: &[[[f32; 4]; 4]],
) -> [Option<(Vec3, f32, Vec3, f32)>; 14] {
    let jmat = |opt: Option<usize>| -> Option<Mat4> {
        let m = Mat4::from_cols_array_2d(palette.get(opt?)?);
        (m.is_finite() && m.w_axis.truncate().is_finite()).then_some(m)
    };
    let jpos = |opt: Option<usize>| -> Option<Vec3> { jmat(opt).map(|m| m.w_axis.truncate()) };
    let jrot = |opt: Option<usize>| -> Quat {
        jmat(opt)
            .map(|m| m.to_scale_rotation_translation().1)
            .filter(|q| q.is_finite())
            .map_or(Quat::IDENTITY, Quat::normalize)
    };
    let scale_of = |j: usize| {
        base.scale
            .get(j)
            .copied()
            .unwrap_or_else(|| rig.scale.get(j).copied().unwrap_or(Vec3::ONE))
    };

    let head_m = jmat(Some(hrig.head));
    let head_pos = head_m.map_or(Vec3::ZERO, |m| m.w_axis.truncate());
    let head_rot = jrot(Some(hrig.head));
    let neck_p = jpos(hrig.body_bones[0]);
    let chest_p = jpos(hrig.body_bones[1]);
    let torso_p = jpos(hrig.body_bones[2]);
    let pelvis_p = jpos(Some(hrig.pelvis));
    let chest_rot = jrot(hrig.body_bones[1]);
    let torso_rot = jrot(hrig.body_bones[2]);
    let pelvis_rot = jrot(Some(hrig.pelvis));
    let sh_l = jpos(hrig.body_bones[6]);
    let sh_r = jpos(hrig.body_bones[7]);
    let el_l = jpos(hrig.elbow_l);
    let el_r = jpos(hrig.elbow_r);
    let wr_l = jpos(hrig.wrist_l);
    let wr_r = jpos(hrig.wrist_r);

    let half_sh = sh_l.zip(sh_r).map_or(0.165, |(l, r)| (l.distance(r) * 0.5).clamp(0.10, 0.28));
    let bs = sh_l
        .zip(sh_r)
        .map(|(l, r)| l.distance(r) / 0.33)
        .or_else(|| neck_p.zip(chest_p).map(|(n, c)| n.distance(c) / 0.25))
        .unwrap_or(1.0)
        .clamp(0.72, 1.45);
    let head_scale = (geom.skull_radii.x / 0.118).clamp(0.65, 1.65);

    let shaped_radii = erig.map(|er| shaped_targets(er, rig, base).1);

    // [0] Neck (`mNeck -> mHead` base, sealed cleanly up to the nape so pitched-forward ponytails
    // never slip into the back of the neck/collar while staying strictly inside the locked scalp dome!)
    let neck_cap = neck_p.zip(head_m.map(|_| head_pos)).map(|(n, h)| {
        (
            n + chest_rot * Vec3::new(-0.004 * bs, 0.0, -0.012 * bs),
            0.060 * bs,
            h + head_rot * Vec3::new(0.002 * head_scale, 0.0, -0.006 * head_scale),
            0.056 * bs,
        )
    });

    // [1] Central Upper Chest / Spine Core (`mChest` -> 72% up toward `mNeck`).
    // When `wall_fit` is available from the worn mesh body, cap the anterior (+X) face so slender
    // avatars don't get front strands pushed 3 cm forward off the collarbones/upper chest, while
    // keeping full posterior (-X) upper-back coverage!
    let upper_chest_core = neck_p.zip(chest_p).map(|(n, c)| {
        let mut top_x = -0.008 * bs;
        let mut top_r = 0.096 * bs;
        let mut bot_x = 0.008 * bs;
        let mut bot_r = 0.114 * bs;
        if let Some(wf) = geom.wall_fit {
            let back_top = top_x - top_r;
            let front_top_max = (wf.offset.x + wf.radii.x * 0.72 - 0.006 * bs).max(back_top + 0.10 * bs);
            if top_x + top_r > front_top_max {
                top_r = 0.5 * (front_top_max - back_top);
                top_x = back_top + top_r;
            }
            let back_bot = bot_x - bot_r;
            let front_bot_max = (wf.offset.x + wf.radii.x - 0.006 * bs).max(back_bot + 0.12 * bs);
            if bot_x + bot_r > front_bot_max {
                bot_r = 0.5 * (front_bot_max - back_bot);
                bot_x = back_bot + bot_r;
            }
        }
        let top = c.lerp(n, 0.72) + chest_rot * Vec3::new(top_x, 0.0, 0.0);
        let bot = c + chest_rot * Vec3::new(bot_x, 0.0, 0.0);
        (top, top_r, bot, bot_r)
    });

    // [2..4] Left & Right Trapezius / Shoulders (seals the neck-to-shoulder gap!)
    let shoulder_cap = |sh: Option<Vec3>, side: f32| -> Option<(Vec3, f32, Vec3, f32)> {
        let (n, s) = neck_p.zip(sh)?;
        let a = n + chest_rot * Vec3::new(-0.014 * bs, side * 0.036 * bs, -0.036 * bs);
        let b = s + chest_rot * Vec3::new(-0.010 * bs, -side * 0.008 * bs, -0.008 * bs);
        Some((a, 0.068 * bs, b, 0.062 * bs))
    };
    let trap_l = shoulder_cap(sh_l, 1.0);
    let trap_r = shoulder_cap(sh_r, -1.0);

    // [4..6] Left & Right Scapula / Upper-Back / Ribcage Lobes (wide elliptical torso!)
    let lat = (half_sh * 0.45).clamp(0.056 * bs, 0.095 * bs);
    let ribcage_cap = |side: f32| -> Option<(Vec3, f32, Vec3, f32)> {
        let (n, c) = neck_p.zip(chest_p)?;
        let t = torso_p.unwrap_or(c + chest_rot * Vec3::new(0.0, 0.0, -0.18 * bs));
        let a = c.lerp(n, 0.62) + chest_rot * Vec3::new(-0.024 * bs, side * lat, 0.0);
        let b = c.lerp(t, 0.40) + torso_rot * Vec3::new(-0.018 * bs, side * lat * 0.80, 0.0);
        Some((a, 0.084 * bs, b, 0.076 * bs))
    };
    let back_l = ribcage_cap(1.0);
    let back_r = ribcage_cap(-1.0);

    // [6..8] LIVE Shaped Left & Right Breasts (tracks real-time `EnhancedPhysics` breast bounce
    // AND exact fitted-mesh breast size from `shaped_targets` / `LEFT_PEC` scale!)
    let breast_cap = |pec_idx: Option<usize>, target_i: usize, side: f32| -> Option<(Vec3, f32, Vec3, f32)> {
        let base_r = shaped_radii.map(|rs| rs[target_i]).unwrap_or_else(|| {
            pec_idx
                .map(|j| {
                    let s = scale_of(j);
                    let mean = (s.x.abs() + s.y.abs() + s.z.abs()) / 3.0;
                    (mean * 1.15).clamp(0.045, 0.095)
                })
                .unwrap_or(0.064 * bs)
        });
        let r = (base_r * 1.16 + 0.008).clamp(0.060 * bs, 0.128 * bs);
        let fwd_ext = 0.044 * (r / 0.075).clamp(0.75, 1.75);
        if let Some(pp) = jpos(pec_idx) {
            if let Some(fit) = geom.pec_fit[target_i] {
                let center = pp + chest_rot * fit.offset;
                let radius = (fit.radii.y.min(fit.radii.z) * 0.90).min(fit.radii.x);
                let half_segment = (fit.radii.x - radius).max(0.0);
                let dir = chest_rot * Vec3::X;
                return Some((center - dir * half_segment, radius, center + dir * half_segment, radius));
            }
            let a = pp + chest_rot * Vec3::new(-0.004 * bs, 0.0, 0.004 * bs);
            let b = pp + chest_rot * Vec3::new(fwd_ext, 0.0, -0.012 * bs);
            return Some((a, r * 1.04, b, r * 0.94));
        }
        let cp = chest_p?;
        let pp = cp + chest_rot * Vec3::new(0.119 * bs, side * 0.082 * bs, 0.042 * bs);
        let a = pp + chest_rot * Vec3::new(-0.004 * bs, 0.0, 0.004 * bs);
        let b = pp + chest_rot * Vec3::new(fwd_ext, 0.0, -0.012 * bs);
        Some((a, r * 1.04, b, r * 0.94))
    };
    let breast_l = breast_cap(hrig.pec_l, 0, 1.0);
    let breast_r = breast_cap(hrig.pec_r, 1, -1.0);

    // [8..10] Left & Right Upper Arms (measured directly from worn body mesh when available!)
    let (arm_l_ra, arm_l_rb) = geom.limb_fit.upper_arm[0].unwrap_or((0.056 * bs, 0.044 * bs));
    let (arm_r_ra, arm_r_rb) = geom.limb_fit.upper_arm[1].unwrap_or((0.056 * bs, 0.044 * bs));
    let arm_l = sh_l.zip(el_l).map(|(s, e)| (s, arm_l_ra, e, arm_l_rb));
    let arm_r = sh_r.zip(el_r).map(|(s, e)| (s, arm_r_ra, e, arm_r_rb));

    // [10..12] Left & Right Forearms + Hands (extends 9 cm into fingers to brush hair aside!)
    let hand_cap = |el: Option<Vec3>, wr: Option<Vec3>, fit: Option<(f32, f32)>| -> Option<(Vec3, f32, Vec3, f32)> {
        let (e, w) = el.zip(wr)?;
        let dir = (w - e).normalize_or(Vec3::NEG_Z);
        let (ra, rb) = fit.unwrap_or((0.040 * bs, 0.044 * bs));
        Some((e, ra, w + dir * (0.090 * bs), rb))
    };
    let fore_l = hand_cap(el_l, wr_l, geom.limb_fit.forearm[0]);
    let fore_r = hand_cap(el_r, wr_r, geom.limb_fit.forearm[1]);

    // [12] Lower Torso / Belly / Pelvis / Butt (keeps waist-length ponytails outside back & butt!)
    let butt_r = shaped_radii.map_or(0.115 * bs, |rs| rs[3]);
    let lower_torso = torso_p.or(chest_p).zip(pelvis_p).map(|(t, p)| {
        let a = t + torso_rot * Vec3::new(0.004 * bs, 0.0, 0.020 * bs);
        let b = p + pelvis_rot * Vec3::new(-0.020 * bs, 0.0, -0.018 * bs);
        (a, 0.104 * bs, b, (butt_r * 1.06).clamp(0.112 * bs, 0.165 * bs))
    });

    // [13] Cranium / Cheek-Jaw Guard (well inside the locked scalp zone so resting scalp hair is
    // untouched, while loose bangs/side-locks never clip through the cheeks or face!)
    let cranium_cap = head_m.map(|_| {
        let cranium_c = head_pos + head_rot * (geom.skull_center_h * 0.88);
        let cranium_r = (geom.skull_radii.x * 0.72).clamp(0.060, 0.115);
        let jaw_c = head_pos + head_rot * Vec3::new(0.042 * head_scale, 0.0, -0.012 * head_scale);
        let jaw_r = geom.limb_fit.jaw_radius.unwrap_or(0.056 * head_scale);
        (cranium_c, cranium_r, jaw_c, jaw_r)
    });

    [
        neck_cap,
        upper_chest_core,
        trap_l,
        trap_r,
        back_l,
        back_r,
        breast_l,
        breast_r,
        arm_l,
        arm_r,
        fore_l,
        fore_r,
        lower_torso,
        cranium_cap,
    ]
}

pub(super) fn chest_surface(
    hrig: &HairRig,
    rig: &Rig,
    geom: &HairGeometry,
    caps: &[Option<(Vec3, f32, Vec3, f32)>; 14],
    palette: &[[[f32; 4]; 4]],
) -> Option<ChestSurface> {
    let chest = Mat4::from_cols_array_2d(palette.get(hrig.body_bones[1]?)?);
    let (_, rotation, origin) = chest.to_scale_rotation_translation();
    if !(rotation.is_finite() && origin.is_finite()) {
        return None;
    }
    let rotation = rotation.normalize();
    let (upper, _, lower, rib_radius) = caps[1]?;
    let scale = (rib_radius / 0.114).clamp(0.65, 1.65);
    let (wall_center, wall_radii) = if let Some(wf) = geom.wall_fit {
        (origin + rotation * wf.offset, wf.radii)
    } else {
        (
            upper.lerp(lower, 0.56) + rotation * Vec3::new(0.014 * scale, 0.0, -0.006 * scale),
            Vec3::new(rib_radius * 0.90, 0.152 * scale, 0.5 * upper.distance(lower) + 0.115 * scale),
        )
    };
    let mut surface = ChestSurface {
        center: [wall_center, Vec3::ZERO, Vec3::ZERO],
        radii: [wall_radii, Vec3::ZERO, Vec3::ZERO],
        origin,
        rotation,
    };
    let chest_fwd = rotation * Vec3::X;
    for (side, pec) in [hrig.pec_l, hrig.pec_r].into_iter().enumerate() {
        if let Some(fit) = geom.pec_fit[side]
            && let Some(joint) = pec
            && let Some(raw_m) = palette.get(joint)
        {
            let m = Mat4::from_cols_array_2d(raw_m);
            let (_, pec_rot, pp) = m.to_scale_rotation_translation();
            if pp.is_finite() {
                // Track both live breast bounce translation (`pp`) AND gravity-driven breast
                // pitch/roll (`apply_pec_poses`) while staying chest-aligned at neutral!
                let rest_local_rot = rig.local_rot.get(joint).copied().unwrap_or(Quat::IDENTITY);
                let live_rot = if pec_rot.is_finite() {
                    (pec_rot.normalize() * rest_local_rot.inverse()).normalize()
                } else {
                    rotation
                };
                surface.center[side + 1] = pp + live_rot * fit.offset;
                surface.radii[side + 1] = fit.radii;
            }
        } else if let Some((a, ra, b, rb)) = caps[6 + side] {
            // Root fallback breast dome back into the chest wall so there is zero equator cliff
            // while still reaching the full anterior breast apex (`b + chest_fwd * rb`).
            let apex_x = (b - origin).dot(chest_fwd) + rb;
            let base_x = (a - origin)
                .dot(chest_fwd)
                .min((wall_center - origin).dot(chest_fwd) + wall_radii.x * 0.80);
            let mid = a.lerp(b, 0.55);
            let mid_x = (mid - origin).dot(chest_fwd);
            surface.center[side + 1] = mid + chest_fwd * (base_x - mid_x);
            surface.radii[side + 1] = Vec3::new((apex_x - base_x).max(rb * 0.85), ra * 0.96, ra * 0.96);
        }
    }
    Some(surface)
}

// Keep tied hair together through a shoulder change. Near the midpoint
// gravity can carry the whole tail down the back before it rolls over.
fn rear_support(gathered: bool, forward: Vec3, shoulder: f32) -> f32 {
    if gathered {
        1.0 - smootherstep(0.50, 0.77, -forward.z) * smoothstep(0.0, 0.85, shoulder.abs())
    } else {
        1.0
    }
}

fn back_load(forward: Vec3, left: Vec3) -> f32 {
    smootherstep(0.0, 0.18, -forward.z) * smootherstep(-0.35, -0.05, forward.cross(left).z)
}

#[derive(Clone, Copy, Default)]
struct BackContact {
    inward: Vec3,
    load: f32,
}

impl BackContact {
    fn reaction(self) -> Vec3 {
        self.inward * (self.inward.z.min(0.0) * self.load * 0.85)
    }
}

// Broad support for gravity, distinct from the final millimetre-scale
// skin clearance. Read just three cross sections per avatar per tick.
struct BackProfile {
    spine: [Vec3; 3],
    // Posterior reach, half width, lateral centre (world metres).
    bounds: [Vec3; 3],
    scale: f32,
}

impl BackProfile {
    fn fitted(map: &BodySurfaceMap, spine: LiveSpine, world: Mat4, scale: f32) -> Self {
        use super::hair_chest::{BODY_MAP_ANGLES, BODY_MAP_SLICES};
        let bounds = [spine.knots[1], spine.knots[0], 0.0].map(|height| {
            let i = (height.clamp(0.0, 1.0) * (BODY_MAP_SLICES - 1) as f32).round() as usize;
            let row = &map.radii[i];
            let [cx, cy] = map.centers[i];
            let quarter = BODY_MAP_ANGLES / 4;
            let reach = 0.5 * (row[0] + row[BODY_MAP_ANGLES - 1]) - cx;
            let width = 0.5 * (row[quarter] + row[3 * quarter]);
            Vec3::new(reach.max(0.025), width.max(0.025), cy) * scale
        });
        let spine = [spine.pts[2], spine.pts[1], spine.pts[0]].map(|p| world.transform_point3(p));
        Self { spine, bounds, scale }
    }
}

// Follow the chest, waist and pelvis independently. Sample along the lock
// so that a swing cannot instantly change which vertebra a link follows.
// The measured distance to the last simulated position lets a lifted or
// off-shoulder link fall away from the local surface.
fn back_contacts(
    sg: &HairStrandGeom,
    root: Vec3,
    tips: [Option<Vec3>; HAIR_LINKS],
    back: &BackProfile,
    forward: Vec3,
    left: Vec3,
    release: [f32; HAIR_LINKS],
) -> [BackContact; HAIR_LINKS] {
    let [chest, waist, hip] = back.spine;
    let scale = back.scale;
    let down = -forward.cross(left);
    let lumbar = (waist - chest).normalize_or(down);
    let pelvis = (hip - waist).normalize_or(lumbar);
    let to_chest = (chest - root).dot(down).max(0.0);
    let upper_len = chest.distance(waist);
    let lower_len = waist.distance(hip);
    let to_waist = to_chest + upper_len;
    let end = to_waist + lower_len;
    let mut along = 0.0;
    std::array::from_fn(|k| {
        let len = (sg.chain.link_lens[k] * scale).max(0.02);
        along += len;
        // Each joint turns its entire link. Release a link as the pivot
        // clears the support, not as soon as the very end leaves it.
        let at = along - 0.68 * len;
        let bend = 0.60 * len;
        let axis = down
            .lerp(lumbar, smoothstep(to_chest - bend, to_chest + bend, at))
            .lerp(pelvis, smoothstep(to_waist - bend, to_waist + bend, at));
        let inward = axis.cross(left).normalize_or(forward);
        let extent = 1.0 - smoothstep(end - 0.45 * len, end + 0.45 * len, at);
        let mut load = back_load(inward, left) * extent;
        if let Some(tip) = tips[k] {
            let anchor = chest
                + down * (along - to_chest).min(0.0)
                + lumbar * (along - to_chest).clamp(0.0, upper_len)
                + pelvis * (along - to_waist).clamp(0.0, lower_len);
            let rel = tip - anchor;
            let upper = ((along - to_chest) / upper_len.max(1e-4)).clamp(0.0, 1.0);
            let lower = ((along - to_waist) / lower_len.max(1e-4)).clamp(0.0, 1.0);
            let bounds = back.bounds[0].lerp(back.bounds[1], upper).lerp(back.bounds[2], lower);
            let gap = -rel.dot(inward) - bounds.x;
            // A swaying end can cross the side of a shoulder while the
            // pivot still lies on it. Measure the occupied span of the link.
            let pivot = if k == 0 { root } else { tips[k - 1].unwrap_or(tip) };
            let side = ((tip.lerp(pivot, 0.48) - anchor).dot(left) - bounds.z).abs() - bounds.y;
            // The free end should only follow the back near the skin.
            let reach = release[k];
            let air = smootherstep((0.025 - 0.018 * reach) * scale, (0.125 - 0.050 * reach) * scale, gap);
            load *= 1.0 - air.max(smootherstep(0.025 * scale, 0.125 * scale, side));
        }
        BackContact { inward, load }
    })
}

// Use distance along the lock, independent of its current height or
// pose. A short fringe stays close to its authored orientation. Long
// sections progressively stop inheriting a rotation of the scalp.
fn orientation_release(sg: &HairStrandGeom) -> [f32; HAIR_LINKS] {
    let mut arc = 0.0;
    sg.chain.link_lens.map(|length| {
        arc += length;
        smoothstep(0.16, 0.70, arc - 0.5 * length)
    })
}

// The solver stores rest bends relative to the previous link. Restore
// part of the previous world direction before easing toward the new
// gravity target. Distribute only the increase in release at each joint
// so a head turn is never subtracted repeatedly down the chain.
fn transport_drape(
    current: &mut [Quat; HAIR_LINKS],
    target: [Quat; HAIR_LINKS],
    undo_head_turn: Quat,
    release: [f32; HAIR_LINKS],
    alpha: f32,
) {
    let mut parent = Quat::IDENTITY;
    let mut previous = 0.0;
    for k in 0..HAIR_LINKS {
        let share = release[k] - previous;
        previous = release[k];
        let mut prior = current[k];
        if share > 0.0 {
            let offset = Quat::IDENTITY.lerp(undo_head_turn, share);
            prior = (parent.inverse() * offset * parent * prior).normalize();
        }
        parent = (parent * prior).normalize();
        current[k] = prior.slerp(target[k], alpha).normalize();
    }
}

/// Gravity targets for a four-link strand. Preserve the authored roots and
/// ease out of pose guidance toward gravity, with a slope only on contact.
#[allow(clippy::too_many_arguments)]
fn compute_gravity_drape_rots(
    sg: &HairStrandGeom,
    strand_idx: usize,
    head_world_rot: Quat,
    chest_fwd_w: Vec3,
    chest_left_w: Vec3,
    side_w: Vec3,
    prone_w: f32,
    support: f32,
    contacts: &[BackContact; HAIR_LINKS],
    release: [f32; HAIR_LINKS],
    default_side_w: Vec3,
    forward_trail_w: Vec3,
    head_off_neutral: f32,
    yaw_center_bias: f32,
    root_fwd_clear: f32,
) -> [Quat; HAIR_LINKS] {
    // Preserve sculpted bangs at rest. Distance down the lock releases
    // the lower links even while the head is between upright and bent.
    let neutral_pull: [f32; HAIR_LINKS] = if strand_idx >= 3 {
        [0.28, 0.52, 0.74, 0.88]
    } else {
        [0.32, 0.56, 0.78, 0.90]
    };
    let tilted_pull: [f32; HAIR_LINKS] = if strand_idx >= 3 {
        [0.44, 0.82, 0.95, 0.99]
    } else {
        [0.44, 0.86, 0.96, 0.99]
    };
    let off_w = head_off_neutral.clamp(0.0, 1.0);
    let mut base_pull: [f32; HAIR_LINKS] = std::array::from_fn(|k| neutral_pull[k] + (tilted_pull[k] - neutral_pull[k]) * off_w);
    let glide_w = if strand_idx <= 2 { prone_w } else { 0.0 };
    if glide_w > 1e-4 {
        // Progressive shoulder-clearance steering without sharp hair-tie kinking.
        base_pull[0] = (base_pull[0] + 0.14 * glide_w).min(0.72);
        base_pull[1] = (base_pull[1] + 0.08 * glide_w).min(0.92);
    }
    let l_norm = ((sg.total_length - 0.12) / 0.55).clamp(0.0, 1.0);
    let len_scale = 0.86 + 0.14 * l_norm;
    let dir_local = sg.hang_h.normalize_or(Vec3::NEG_Z);
    let fall_side_w = (head_world_rot * sg.zone_dir_h)
        .with_z(0.0)
        .try_normalize()
        .unwrap_or(default_side_w);

    let g = Vec3::NEG_Z;
    let back_w = -chest_fwd_w;
    // Add a sideways component along the support plane only for a
    // gathered lock. Never blend opposite unit directions when it rolls
    // from one shoulder to the other.
    let across = side_w * (1.0 - support);
    // When twisting the head left/right while upright, upper links of back hair clear smoothly
    // behind the shoulder blade (`back_w`) and ease back toward center-of-back rather than
    // snagging on the scapula and staying pulled off to one side, while lower links hang straight
    // downward with gravity!
    const YAW_CENTER_W: [f32; HAIR_LINKS] = [0.24, 0.34, 0.14, 0.0];
    const YAW_BACK_CLEAR: [f32; HAIR_LINKS] = [0.16, 0.22, 0.04, 0.0];
    const FWD_BACK_CLEAR: [f32; HAIR_LINKS] = [0.34, 0.20, 0.0, 0.0];
    let upright_back = if strand_idx <= 2 { 1.0 - glide_w } else { 0.0 };

    let mut cur_rot_w = head_world_rot;
    let mut out = [Quat::IDENTITY; HAIR_LINKS];
    for k in 0..HAIR_LINKS {
        let cur_dir_w = (cur_rot_w * dir_local).normalize_or(Vec3::NEG_Z);
        let BackContact { inward, load } = contacts[k];
        let guided = 1.0 - release[k];
        let mut target_w = if load > 0.0 {
            let gravity_in = (-inward.z).max(0.0);
            let tangent = g - inward * gravity_in;
            let slope = tangent - inward.cross(chest_left_w) * (0.38 * smoothstep(0.35, 0.95, gravity_in));
            let pressure = [0.015, 0.025, 0.055, 0.095][k];
            let shoulder = [0.48, 0.372, 0.168, 0.054][k];
            let downhill = (slope + g * pressure + across * shoulder * guided).normalize_or(g);
            g.lerp(downhill, load).normalize_or(g)
        } else {
            g
        };
        if upright_back > 1e-3 && (yaw_center_bias.abs() > 1e-3 || root_fwd_clear > 1e-3) {
            let back_amt = (yaw_center_bias.abs() * YAW_BACK_CLEAR[k] + root_fwd_clear * FWD_BACK_CLEAR[k]) * upright_back;
            let lat_amt = yaw_center_bias * YAW_CENTER_W[k] * upright_back;
            if back_amt > 1e-4 || lat_amt.abs() > 1e-4 {
                target_w = (target_w + (chest_left_w * lat_amt + back_w * back_amt) * guided).normalize_or(target_w);
            }
        }
        // Upright front/side locks sculpted slightly forward over the breasts should settle gently
        // down onto the fitted breast contour under gravity rather than hovering high above them,
        // while keeping a light forward bias so upright locks don't dive behind the sternum.
        if strand_idx >= 3 && glide_w <= 1e-4 {
            let fwd_hang = cur_dir_w.dot(chest_fwd_w).max(0.0);
            let already_down = smootherstep(-0.55, -0.88, cur_dir_w.z);
            let upright = smootherstep(0.35, 0.78, (1.0 - chest_fwd_w.z.abs()).max(0.0));
            if fwd_hang > 1e-3 && already_down > 1e-3 && upright > 1e-3 {
                target_w = (target_w + chest_fwd_w * (fwd_hang * already_down * upright * 0.25 * guided)).normalize_or(target_w);
            }
        }
        // Sustained airflow sweeps the loose ends back. Keep most of the
        // change below the root so layers do not puff out around the scalp,
        // and keep front-draping locks from being driven backward into the chest.
        let along = (k + 1) as f32 / HAIR_LINKS as f32;
        let length_weight = smootherstep(0.16, 0.47, sg.total_length);
        let fall_weight = if strand_idx >= 3 { 0.14 } else { 1.0 };
        let raw_target_w = (target_w + forward_trail_w * (along * length_weight * fall_weight)).normalize_or(target_w);

        // Smoothly steer antiparallel upside-down hair along the strand's natural outward side
        // so handstands or lying upside-down never flip abruptly at 180 deg.
        let down_target_w = if cur_dir_w.dot(raw_target_w) < -0.90 {
            let anti_side = if glide_w > 1e-4 { side_w } else { fall_side_w };
            (raw_target_w + anti_side * 0.28).normalize_or(raw_target_w)
        } else {
            raw_target_w
        };
        let q_world = Quat::from_rotation_arc(cur_dir_w, down_target_w);
        // At full release only gravity, contact and forward motion
        // set the target. The spring can still swing past it.
        let authored = (base_pull[k] * len_scale).clamp(0.0, 0.99);
        let pull = authored + (1.0 - authored) * release[k];
        let q_step_w = Quat::IDENTITY.slerp(q_world, pull).normalize();
        let q_local = (cur_rot_w.inverse() * q_step_w * cur_rot_w).normalize();
        let q_local = if q_local.is_finite() { q_local } else { Quat::IDENTITY };
        out[k] = q_local;
        cur_rot_w = (cur_rot_w * q_local).normalize();
    }
    out
}

/// A slower bend response for each link, integrated in the guide's local rotation
/// coordinates. A closed-form critically damped step has no overshoot at rest.
#[derive(Clone, Copy, Debug, Default)]
struct CardBend {
    previous: Vec3,
    angle: Vec3,
    velocity: Vec3,
}

impl CardBend {
    #[cfg(test)]
    fn step(&mut self, bend: Quat, distal: f32, length: f32, dt: f32) {
        self.step_with_fan(bend, Vec3::ZERO, distal, length, dt);
    }

    fn step_with_fan(&mut self, bend: Quat, extra_fan: Vec3, distal: f32, length: f32, dt: f32) {
        self.previous = self.angle;
        let target = bend.to_scaled_axis() * (1.08 + 0.24 * distal) + extra_fan * distal;
        let omega = (24.0 - 8.0 * distal) / (0.85 + 0.45 * length);
        let decay = (-omega * dt).exp();
        let offset = self.angle - target;
        let slope = self.velocity + omega * offset;
        self.angle = target + (offset + slope * dt) * decay;
        self.velocity = (self.velocity - omega * slope * dt) * decay;
    }
}

/// Lightweight 1-DOF Cosserat axial ribbon twist state per hair strand (rolls the hair ribbon
/// naturally during head turns, shoulder sweeps, and wind gusts without stretching cards).
#[derive(Clone, Copy, Debug, Default)]
struct TwistState {
    prev_angle: f32,
    angle: f32,
    vel: f32,
}

impl TwistState {
    fn step(&mut self, target_angle: f32, omega: f32, zeta: f32, max_rad: f32, dt: f32) {
        self.prev_angle = self.angle;
        let clamped_target = target_angle.clamp(-max_rad, max_rad);
        let k = omega * omega;
        let c = 2.0 * zeta * omega;
        let denom = 1.0 + c * dt + k * dt * dt;
        let a = k * (clamped_target - self.angle);
        self.vel = ((self.vel + dt * a) / denom).clamp(-8.0, 8.0);
        self.angle = (self.angle + self.vel * dt).clamp(-max_rad, max_rad);
    }
}

/// Per-avatar 6-strand Ã— 4-link colliding hair simulation state.
#[derive(Clone, Debug)]
pub struct HairPhysics {
    strands: [ChainState<HAIR_LINKS>; HAIR_STRANDS],
    contact_lanes: [[ChainState<HAIR_LINKS>; 2]; HAIR_STRANDS],
    prev_grav_rot: [[Quat; HAIR_LINKS]; HAIR_STRANDS],
    cur_grav_rot: [[Quat; HAIR_LINKS]; HAIR_STRANDS],
    back_loads: [[f32; HAIR_LINKS]; 3],
    card_bends: [[CardBend; HAIR_LINKS]; HAIR_STRANDS],
    strand_twist: [TwistState; HAIR_STRANDS],
    prev_head_world_rot: Option<Quat>,
    smooth_head_omega_w: Vec3,
    prev_travel_pos: Option<Vec3>,
    filtered_travel_w: Vec3,
    wind_phase: f32,
    last_contacts: HairContacts,
    last_floor_z: Option<f32>,
    gait_init: bool,
    prev_thigh_fwd: [f32; 2],
    gait_sep_vel: f32,
    gait_bob_acc: f32,
    gait_sway_vel: f32,
    /// Sticky shoulder glide target (`+1.0` = left shoulder, `-1.0` = right shoulder) with wide
    /// hysteresis so breathing/bobbing animations never flip-flop across the neck.
    back_glide_side: f32,
    /// The guides and render contacts use the same filtered shoulder preference.
    smooth_glide_side: f32,
    /// Smooth forward-lean / head-down / prone factor (`0..1`) forwarded to GPU.
    last_prone_w: f32,
    /// Recumbent torso weight, also sent to the render contact projection.
    recline: f32,
    prone_init: bool,
    /// Temporally smoothed world-space GPU obstacle slots `(point_w, shape_r, normal_w, patch_ext)`
    /// so adjacent pillow/furniture triangles swapping rank never pop GPU vertices in 1 frame.
    smooth_gpu_obs: [(Vec3, f32, Vec3, f32); 3],
    /// Smoothly filtered head off-neutral tilt/twist factor (`0..1`) so quick turns keep full
    /// inertial swing before settling smoothly into vertical gravity drape.
    smooth_head_off: f32,
    /// Per-strand filtered head-twist re-centering bias (`-1..+1`) so back hair swings naturally
    /// with a head turn first, then relaxes back behind the back instead of snapping instantly.
    smooth_yaw_center: [f32; HAIR_STRANDS],
}

impl Default for HairPhysics {
    fn default() -> Self {
        Self {
            strands: std::array::from_fn(|_| ChainState::default()),
            contact_lanes: std::array::from_fn(|_| std::array::from_fn(|_| ChainState::default())),
            prev_grav_rot: [[Quat::IDENTITY; HAIR_LINKS]; HAIR_STRANDS],
            cur_grav_rot: [[Quat::IDENTITY; HAIR_LINKS]; HAIR_STRANDS],
            back_loads: [[0.0; HAIR_LINKS]; 3],
            card_bends: [[CardBend::default(); HAIR_LINKS]; HAIR_STRANDS],
            strand_twist: [TwistState::default(); HAIR_STRANDS],
            prev_head_world_rot: None,
            smooth_head_omega_w: Vec3::ZERO,
            prev_travel_pos: None,
            filtered_travel_w: Vec3::ZERO,
            wind_phase: 0.0,
            last_contacts: HairContacts::default(),
            last_floor_z: None,
            gait_init: false,
            prev_thigh_fwd: [0.0; 2],
            gait_sep_vel: 0.0,
            gait_bob_acc: 0.0,
            gait_sway_vel: 0.0,
            back_glide_side: 0.0,
            smooth_glide_side: 0.0,
            last_prone_w: 0.0,
            recline: 0.0,
            prone_init: false,
            smooth_gpu_obs: [(Vec3::ZERO, 0.0, Vec3::Z, 0.0); 3],
            smooth_head_off: 0.0,
            smooth_yaw_center: [0.0; HAIR_STRANDS],
        }
    }
}

impl HairPhysics {
    pub fn reset(&mut self) {
        for s in self.strands.iter_mut().chain(self.contact_lanes.iter_mut().flatten()) {
            s.reset();
        }
        self.prev_grav_rot = [[Quat::IDENTITY; HAIR_LINKS]; HAIR_STRANDS];
        self.cur_grav_rot = [[Quat::IDENTITY; HAIR_LINKS]; HAIR_STRANDS];
        self.back_loads = [[0.0; HAIR_LINKS]; 3];
        self.card_bends = [[CardBend::default(); HAIR_LINKS]; HAIR_STRANDS];
        self.strand_twist = [TwistState::default(); HAIR_STRANDS];
        self.prev_head_world_rot = None;
        self.smooth_head_omega_w = Vec3::ZERO;
        self.prev_travel_pos = None;
        self.filtered_travel_w = Vec3::ZERO;
        self.wind_phase = 0.0;
        self.last_contacts = HairContacts::default();
        self.last_floor_z = None;
        self.gait_init = false;
        self.prev_thigh_fwd = [0.0; 2];
        self.gait_sep_vel = 0.0;
        self.gait_bob_acc = 0.0;
        self.gait_sway_vel = 0.0;
        self.back_glide_side = 0.0;
        self.smooth_glide_side = 0.0;
        self.last_prone_w = 0.0;
        self.recline = 0.0;
        self.prone_init = false;
        self.smooth_gpu_obs = [(Vec3::ZERO, 0.0, Vec3::Z, 0.0); 3];
        self.smooth_head_off = 0.0;
        self.smooth_yaw_center = [0.0; HAIR_STRANDS];
    }

    pub fn sim_probes(&self) -> HairSimProbes {
        HairSimProbes {
            tips: std::array::from_fn(|s| self.strands[s].sim_tips()),
            contact_tips: std::array::from_fn(|s| {
                self.contact_lanes[s].each_ref().map(|lane| {
                    let tips = lane.sim_tips();
                    [tips[1], tips[HAIR_LINKS - 1]]
                })
            }),
        }
    }

    /// Advance all active hair guide strands by one fixed `120 Hz` substep `h`.
    pub fn substep(&mut self, geom: &HairGeometry, pose: &HairPose, contacts: &HairContacts, h: f32) {
        if !geom.has_any() || !pose.valid {
            self.reset();
            return;
        }
        self.last_contacts = *contacts;
        self.last_floor_z = pose.floor_z_world;
        let skel_xform = {
            let skel_to_world = Mat4::from_scale_rotation_translation(pose.skel_scale, pose.skel_rot, pose.skel_pos);
            (skel_to_world.determinant().abs() > 1e-8).then(|| (skel_to_world, skel_to_world.inverse()))
        };
        let front_contact = contacts.front.zip(skel_xform).map(|(surface, (w, inv))| (surface, w, inv));
        let body_contact = geom
            .body_map
            .as_deref()
            .zip(contacts.body_spine)
            .zip(skel_xform)
            .map(|((map, spine), (w, inv))| (map, spine, w, inv));

        // Rhythmic femoral walking bob (2x step bounce) + subtle lateral sway (strictly zero when still).
        let inv_h = 1.0 / h.max(1e-4);
        let gait_alpha = 1.0 - (-h / GAIT_FILTER_TAU).exp();
        if !self.gait_init {
            self.prev_thigh_fwd = pose.thigh_fwd;
            self.gait_sep_vel = 0.0;
            self.gait_bob_acc = 0.0;
            self.gait_sway_vel = 0.0;
            self.gait_init = true;
        } else {
            let prev_diff = self.prev_thigh_fwd[0] - self.prev_thigh_fwd[1];
            let cur_diff = pose.thigh_fwd[0] - pose.thigh_fwd[1];
            let pose_snap = (cur_diff - prev_diff).abs() > 0.35;
            let prev_sep = prev_diff.abs();
            let cur_sep = cur_diff.abs();
            let raw_sep_vel = if pose_snap {
                0.0
            } else {
                ((cur_sep - prev_sep) * inv_h).clamp(-6.0, 6.0)
            };
            let old_sep_vel = self.gait_sep_vel;
            self.gait_sep_vel += (raw_sep_vel - old_sep_vel) * gait_alpha;
            let raw_bob = ((self.gait_sep_vel - old_sep_vel) * inv_h * 0.45).clamp(-6.0, 6.0);
            self.gait_bob_acc += (raw_bob - self.gait_bob_acc) * gait_alpha;

            let raw_sway = if pose_snap {
                0.0
            } else {
                ((cur_diff - prev_diff) * inv_h).clamp(-6.0, 6.0)
            };
            self.gait_sway_vel += (raw_sway - self.gait_sway_vel) * gait_alpha;
            self.prev_thigh_fwd = pose.thigh_fwd;
        }

        let head_world_rot = (pose.skel_rot * pose.head_rot).normalize();
        // Smooth world-space head angular velocity for Cosserat axial ribbon twist & turn-whip fanning.
        let omega_alpha = 1.0 - (-h / 0.045).exp();
        if let Some(prev_hr) = self.prev_head_world_rot {
            let mut dq = head_world_rot * prev_hr.inverse();
            if dq.w < 0.0 {
                dq = -dq;
            }
            let dq_axis = dq.to_scaled_axis();
            // Reject single-substep animation loop / pose-menu rotation snaps (> ~16 deg in 8.3 ms)
            // so looped idle animations never spike head omega to 12 rad/s!
            let raw_omega = if dq_axis.is_finite() && dq_axis.length() <= 0.28 {
                (dq_axis * inv_h).clamp_length_max(12.0)
            } else {
                Vec3::ZERO
            };
            if raw_omega.is_finite() {
                self.smooth_head_omega_w = self.smooth_head_omega_w.lerp(raw_omega, omega_alpha);
            }
        } else {
            self.smooth_head_omega_w = Vec3::ZERO;
        }
        let undo_head_turn = self
            .prev_head_world_rot
            .map_or(Quat::IDENTITY, |prev| (head_world_rot.inverse() * prev).normalize());
        self.prev_head_world_rot = Some(head_world_rot);
        let head_omega_h = head_world_rot.inverse() * self.smooth_head_omega_w;
        let wind_base_w = if pose.wind_world.is_finite() {
            pose.wind_world.clamp_length_max(10.0)
        } else {
            Vec3::ZERO
        };
        let wind_speed = wind_base_w.length();
        self.wind_phase = (self.wind_phase + h * (2.4 + 0.45 * wind_speed)) % (TAU * 64.0);

        let chest_world_rot = (pose.skel_rot * pose.chest_rot).normalize();
        let chest_fwd_w = (chest_world_rot * Vec3::X).normalize_or(Vec3::X);
        let head_fwd_w = (head_world_rot * Vec3::X).normalize_or(chest_fwd_w);
        let chest_left_w = (chest_world_rot * Vec3::Y).normalize_or(Vec3::Y);
        let lat_w = (head_world_rot * Vec3::Y).normalize_or(Vec3::Y);
        let head_center_w = pose.skel_pos + pose.skel_rot * ((pose.head_pos + pose.head_rot * geom.skull_center_h) * pose.skel_scale);
        let chest_pos_w = pose.skel_pos + pose.skel_rot * (pose.chest_pos * pose.skel_scale);
        let has_head_cap = contacts.capsules.iter().any(|c| c.active && (c.flags & CAP_FLAG_SELF_HEAD) != 0);

        // Forward-lean / head-down / prone detector: triggers promptly whenever the CHEST itself
        // leans forward (`-chest_fwd_w.z >= 0.18`, ~10 deg+) so back hair clears behind the neck
        // & shoulders instead of diving through the upper back, while letting small upright idle
        // head nods (`< ~20 deg`) stay calm without steering back hair sideways.
        let inward = (-chest_fwd_w.z).max(((-head_fwd_w.z) - 0.16).max(0.0) * 0.90).clamp(0.0, 1.0);
        let target_prone_w = smootherstep(0.18, 0.66, inward);
        let torso_vertical = (chest_world_rot * Vec3::Z).z.abs();
        let target_recline = 1.0 - smootherstep(0.36, 0.76, torso_vertical);
        if !self.prone_init {
            self.last_prone_w = target_prone_w;
            self.recline = target_recline;
            self.prone_init = true;
        } else {
            let prone_alpha = 1.0 - (-h / 0.12).exp();
            self.last_prone_w += (target_prone_w - self.last_prone_w) * prone_alpha;
            self.recline += (target_recline - self.recline) * prone_alpha;
        }
        // A deep lean needs shoulder clearance. In a resting pose let the
        // contact surfaces carry more of the load instead of steering every root sideways.
        let prone_w = self.last_prone_w * (1.0 - 0.48 * self.recline);

        let travel = pose.skel_pos.with_z(0.0);
        if let Some(previous) = self.prev_travel_pos.replace(travel) {
            let step = travel - previous;
            if step.length_squared() < 0.12 * 0.12 {
                let speed = (step * inv_h).clamp_length_max(5.0);
                self.filtered_travel_w = self.filtered_travel_w.lerp(speed, 1.0 - (-h / 0.16).exp());
            } else {
                self.filtered_travel_w = Vec3::ZERO;
            }
        }
        let forward = chest_fwd_w.with_z(0.0).normalize_or(Vec3::X);
        let speed = self.filtered_travel_w.dot(forward).max(0.0);
        let forward_trail_w = -forward * (0.34 * smootherstep(0.20, 2.75, speed) * (1.0 - self.recline));

        // Temporally smooth the 3 GPU world obstacle slots so adjacent pillow/furniture triangles
        // swapping rank by 1 mm never pop GPU hair vertices instantaneously.
        let obs_alpha = 1.0 - (-h / 0.050).exp();
        let obs_decay = (-h / 0.045).exp();
        let mut used_in = [false; MAX_HAIR_SURFACES];
        for slot in &mut self.smooth_gpu_obs {
            if slot.3 > 1e-3 {
                let mut best_match = None;
                let mut best_d2 = 0.22 * 0.22;
                for (si, surf) in contacts.surfaces.iter().enumerate() {
                    if !surf.active || used_in[si] || !surf.point.is_finite() || !surf.normal.is_finite() {
                        continue;
                    }
                    let d2 = surf.point.distance_squared(slot.0);
                    if d2 < best_d2 && surf.normal.dot(slot.2) > 0.50 {
                        best_d2 = d2;
                        best_match = Some(si);
                    }
                }
                if let Some(si) = best_match {
                    used_in[si] = true;
                    let surf = &contacts.surfaces[si];
                    let target_ext = if surf.patch_extent.is_finite() {
                        surf.patch_extent.clamp(0.05, 0.28)
                    } else {
                        100.0
                    };
                    slot.0 = slot.0.lerp(surf.point, obs_alpha);
                    slot.1 += (surf.shape_radius.max(0.0) - slot.1) * obs_alpha;
                    slot.2 = slot.2.lerp(surf.normal, obs_alpha).normalize_or(surf.normal);
                    slot.3 = if target_ext >= 90.0 || slot.3 >= 90.0 {
                        target_ext
                    } else {
                        slot.3 + (target_ext - slot.3) * obs_alpha
                    };
                } else {
                    if slot.3 >= 90.0 {
                        slot.3 = 0.0;
                    } else {
                        slot.3 *= obs_decay;
                        if slot.3 < 0.015 {
                            slot.3 = 0.0;
                        }
                    }
                }
            }
        }
        for (si, surf) in contacts.surfaces.iter().enumerate() {
            if !surf.active || used_in[si] || !surf.point.is_finite() || !surf.normal.is_finite() {
                continue;
            }
            let target_ext = if surf.patch_extent.is_finite() {
                surf.patch_extent.clamp(0.05, 0.28)
            } else {
                100.0
            };
            if let Some(empty_slot) = self.smooth_gpu_obs.iter_mut().find(|s| s.3 <= 1e-3) {
                *empty_slot = (
                    surf.point,
                    surf.shape_radius.max(0.0),
                    surf.normal.normalize_or(Vec3::Z),
                    target_ext,
                );
            }
        }

        // Keep a shoulder preference through small rolls. Ease the lateral
        // force through zero when a sustained roll changes the preferred side.
        let roll_left_down = -chest_left_w.z;
        let tie_root_h = if geom.strands[0].active {
            geom.strands[0].root_h
        } else {
            geom.skull_center_h + ZONE_DEFAULT_ROOT_OFF[0]
        };
        let tie_pos_w = pose.skel_pos + pose.skel_rot * ((pose.head_pos + pose.head_rot * tie_root_h) * pose.skel_scale);
        let tie_side_cue = ((tie_pos_w - chest_pos_w).dot(chest_left_w) / 0.14).clamp(-1.0, 1.0);
        let side_score = roll_left_down + 0.35 * tie_side_cue;
        // A long tied lock can drape down the middle of a bent back.
        // Do not force it over a shoulder just because the tie is centred.
        let shoulder_drive = 1.0 - smoothstep(0.64, 0.95, geom.max_length) * (1.0 - smoothstep(0.09, 0.43, side_score.abs()));
        if self.back_glide_side.abs() < 0.5 {
            self.back_glide_side = if side_score > 0.12 {
                1.0
            } else if side_score < -0.12 {
                -1.0
            } else if geom.back_y_bias >= -0.005 {
                1.0
            } else {
                -1.0
            };
            self.smooth_glide_side = self.back_glide_side * shoulder_drive;
        } else if side_score > 0.30 {
            self.back_glide_side = 1.0;
        } else if side_score < -0.30 {
            self.back_glide_side = -1.0;
        }
        let side_alpha = 1.0 - (-h / 0.35).exp();
        self.smooth_glide_side += (self.back_glide_side * shoulder_drive - self.smooth_glide_side) * side_alpha;
        let coherent_side = self.smooth_glide_side;

        let gait_accel_w =
            Vec3::new(0.0, 0.0, (self.gait_bob_acc * 0.82).clamp(-2.8, 2.8)) + lat_w * (self.gait_sway_vel * 0.33).clamp(-1.3, 1.3);

        // Smoothly detect how far the head is tilted from vertical or twisted relative to the
        // torso so quick glances keep natural inertial swing while held tilts & turns settle down.
        let mut head_rel_chest = head_world_rot * chest_world_rot.inverse();
        if head_rel_chest.w < 0.0 {
            head_rel_chest = -head_rel_chest;
        }
        let head_rel_axis = head_rel_chest.to_scaled_axis();
        let head_up_xy = (head_world_rot * Vec3::Z).truncate().length();
        let tilt_cue = smootherstep(0.12, 0.50, head_up_xy);
        let twist_cue = smootherstep(0.20, 0.65, head_rel_axis.length());
        let target_head_off = tilt_cue.max(twist_cue);
        let head_off_alpha = 1.0 - (-h / 0.28).exp();
        self.smooth_head_off += (target_head_off - self.smooth_head_off) * head_off_alpha;
        let yaw_center_alpha = 1.0 - (-h / 0.36).exp();

        let support = rear_support(geom.ponytail_gathered, chest_fwd_w, coherent_side);
        let scale = (pose.skel_scale.abs().element_sum() / 3.0).clamp(0.25, 4.0);
        let back = if let Some((map, spine, world, _)) = body_contact {
            Some(BackProfile::fitted(map, spine, world, scale))
        } else if contacts.front.is_some()
            || contacts.capsules.iter().any(|cap| {
                cap.active && cap.a.distance_squared(chest_pos_w).min(cap.b.distance_squared(chest_pos_w)) < cap.radius * cap.radius
            })
        {
            let [waist, hip] = pose.lower_back.map(|p| pose.skel_pos + pose.skel_rot * (p * pose.skel_scale));
            let bounds = geom
                .wall_fit
                .map_or(Vec3::new(0.105, 0.148, 0.0), |w| Vec3::new(w.radii.x, w.radii.y, w.offset.y));
            Some(BackProfile {
                spine: [chest_pos_w, waist, hip],
                bounds: [bounds * scale; 3],
                scale,
            })
        } else {
            None
        };
        let grav_alpha = 1.0 - (-h / 0.080).exp();
        for s in 0..HAIR_STRANDS {
            let sg = &geom.strands[s];
            if sg.contact_span <= 0.0 {
                self.contact_lanes[s].iter_mut().for_each(ChainState::reset);
            }
            if !sg.active {
                self.card_bends[s] = [CardBend::default(); HAIR_LINKS];
                self.strand_twist[s] = TwistState::default();
                self.smooth_yaw_center[s] = 0.0;
                self.strands[s].reset();
                self.prev_grav_rot[s] = [Quat::IDENTITY; HAIR_LINKS];
                self.cur_grav_rot[s] = [Quat::IDENTITY; HAIR_LINKS];
                continue;
            }
            let release = orientation_release(sg);
            // Loose locks can trail immediately. A gathered tail still
            // transmits the tie's motion through its upper section. Let
            // the same free tip emerge progressively below the tie.
            let gathered = s <= 2 && geom.ponytail_gathered;
            let rotation_filter: [f32; HAIR_LINKS] = std::array::from_fn(|k| {
                let t = k as f32 / (HAIR_LINKS - 1) as f32;
                0.90 * release[k] * if gathered { t * t } else { 1.0 }
            });
            let tuning = hair_strand_tuning(sg.total_length, s);
            let strand_side = if s <= 2 && geom.ponytail_gathered {
                coherent_side
            } else {
                match s {
                    0 => 0.0,
                    1 | 3 => 1.0,
                    2 | 4 => -1.0,
                    _ => self.back_glide_side,
                }
            };
            let shoulder_side_w = chest_left_w * strand_side;
            // Loose hair at the centre can slide straight down. Only a
            // gathered tail shares one signed preference across all guides.
            let default_side_h = match s {
                0..=2 => Vec3::new(-0.25, 0.95 * strand_side, 0.08),
                3 => Vec3::new(0.20, 0.96, 0.12),
                4 => Vec3::new(0.20, -0.96, 0.12),
                _ => Vec3::new(0.35, 0.90 * strand_side, 0.15),
            };
            // Excess sideways & forward shift of this strand's root caused purely by twisting the
            // head relative to the chest (immune to AO torso/hip lateral sway, zero when facing
            // forward so authored side ponytails stay exact!).
            let root_rel_w = head_world_rot * (sg.root_h * pose.skel_scale);
            let rest_root_y = sg.root_h.y * pose.skel_scale.y.abs();
            let rest_root_x = sg.root_h.x * pose.skel_scale.x.abs();
            let yaw_shift = root_rel_w.dot(chest_left_w) - rest_root_y;
            let raw_yaw_center = (-yaw_shift / 0.10).clamp(-1.0, 1.0);
            self.smooth_yaw_center[s] += (raw_yaw_center - self.smooth_yaw_center[s]) * yaw_center_alpha;
            let root_fwd_shift = (root_rel_w.dot(chest_fwd_w) - rest_root_x).max(0.0);
            let root_fwd_clear = if s <= 2 {
                (root_fwd_shift / 0.08).clamp(0.0, 1.0) * self.smooth_head_off
            } else {
                0.0
            };

            let head_side_w = (head_world_rot * default_side_h).normalize_or(lat_w);
            let default_side_w = if s <= 2 {
                // Blend the head-turn escape with the downhill route. A
                // small change in lean must not switch off a large yaw bias.
                let back_esc_w = self.smooth_yaw_center[s].abs().max(root_fwd_clear).clamp(0.0, 1.0);
                let back_escape = (-chest_fwd_w * 0.82 + chest_left_w * (self.smooth_yaw_center[s] * 0.57)).normalize_or(-chest_fwd_w);
                let upright = head_side_w.lerp(back_escape, back_esc_w).normalize_or(back_escape);
                let around = (shoulder_side_w * 0.90 - chest_fwd_w * 0.25).normalize_or(-chest_fwd_w);
                upright.lerp(around, prone_w).normalize_or(around)
            } else {
                head_side_w
            };

            // Always-on downward gravity drape with body-aware over-the-shoulder glide so tilted,
            // leaning, or lying-down hair falls off the side of the body instead of through it.
            let mut back_links = [BackContact::default(); HAIR_LINKS];
            if s <= 2
                && let Some(profile) = &back
            {
                let root = pose.skel_pos + pose.skel_rot * (pose.head_pos * pose.skel_scale) + head_world_rot * (sg.root_h * scale);
                back_links = back_contacts(sg, root, self.strands[s].sim_tips(), profile, chest_fwd_w, chest_left_w, release);
            }
            // Smooth the change in load at a shoulder edge. Keep the
            // collision normals and the actual contact response live.
            if let Some(loads) = self.back_loads.get_mut(s) {
                let blend = if self.strands[s].is_initialized() && back.is_some() {
                    grav_alpha
                } else {
                    1.0
                };
                for (link, load) in back_links.iter_mut().zip(loads) {
                    *load += (link.load - *load) * blend;
                    link.load = *load;
                }
            }
            let reactions = back_links.map(BackContact::reaction);
            let target_grav = compute_gravity_drape_rots(
                sg,
                s,
                head_world_rot,
                chest_fwd_w,
                chest_left_w,
                shoulder_side_w,
                prone_w,
                support,
                &back_links,
                release,
                default_side_w,
                forward_trail_w,
                self.smooth_head_off,
                self.smooth_yaw_center[s],
                root_fwd_clear,
            );
            if !self.strands[s].is_initialized() {
                self.prev_grav_rot[s] = target_grav;
                self.cur_grav_rot[s] = target_grav;
            } else {
                self.prev_grav_rot[s] = self.cur_grav_rot[s];
                transport_drape(&mut self.cur_grav_rot[s], target_grav, undo_head_turn, release, grav_alpha);
            }

            let mut local_pos = [Vec3::ZERO; HAIR_LINKS];
            local_pos[0] = sg.root_h;
            local_pos[1..HAIR_LINKS].copy_from_slice(&sg.chain.link_vecs[..(HAIR_LINKS - 1)]);
            let chain_pose = ChainPose {
                valid: true,
                parent_pos: pose.head_pos,
                parent_rot: pose.head_rot,
                local_pos,
                local_rot: self.cur_grav_rot[s],
            };
            let seated_hint = 0.0;

            // Multi-frequency turbulent outdoor breeze eddy per strand (strictly zero when wind == 0!).
            let strand_wind_w = if wind_speed > 0.05 {
                let ph = self.wind_phase + s as f32 * 1.67;
                let gust = 0.78 + 0.24 * ph.sin() + 0.14 * (ph * 2.13 + 0.7 * s as f32).cos();
                let w_dir = wind_base_w / wind_speed;
                let w_cross = w_dir.cross(Vec3::Z).normalize_or(Vec3::Y);
                let flutter = 0.22 * (ph * 1.71 + 1.1 * s as f32).sin();
                let lift = 0.08 * (ph * 1.37).cos();
                (wind_base_w * gust + (w_cross * flutter + Vec3::Z * lift) * wind_speed).clamp_length_max(11.0)
            } else {
                Vec3::ZERO
            };
            let hair_extras = ChainStepExtras {
                // Use the same surface response for the dynamic force as
                // for the resting curve. Otherwise the links keep accelerating
                // through the back even when the curve runs along it.
                gravity_support_w: &reactions,
                rotation_filter: &rotation_filter,
                ambient_wind_w: strand_wind_w,
                anisotropic_drag: 1.0,
                surface_friction: 0.48,
            };

            let head_scale = (geom.skull_radii.x / 0.118).clamp(0.65, 1.65);
            let front_align = (pose.head_rot * Vec3::X).dot(pose.chest_rot * Vec3::X).max(0.0);
            let profile_gain = front_align * smoothstep(0.20, 0.36, sg.total_length / head_scale);
            let step =
                |state: &mut ChainState<HAIR_LINKS>, chain: &ChainGeometry<HAIR_LINKS>, cp: &ChainPose<HAIR_LINKS>, friction: f32| {
                    state.step(
                        chain,
                        cp,
                        pose.skel_pos,
                        pose.skel_rot,
                        pose.skel_scale,
                        &tuning,
                        1.0,
                        gait_accel_w,
                        default_side_w,
                        seated_hint,
                        pose.floor_z_world,
                        ChainStepExtras {
                            surface_friction: friction,
                            ..hair_extras
                        },
                        |link_idx, pivot_w, x_pred, target_tip_w, tip_vel, link_r, bone_len, target_dir_w, wrap_hint| {
                            let mut hit = resolve_chain_collisions(
                                link_idx,
                                pivot_w,
                                x_pred,
                                target_tip_w,
                                tip_vel,
                                link_r,
                                bone_len,
                                target_dir_w,
                                wrap_hint,
                                default_side_w,
                                &contacts.surfaces,
                                &contacts.capsules,
                                if has_head_cap { None } else { Some(head_center_w) },
                                (geom.skull_radii.x * 0.88).max(0.065),
                                None,
                                None,
                                None,
                                pose.floor_z_world,
                                HAIR_CONTACT_MARGIN,
                            );
                            let sample_offset = |u: f32| {
                                if s < 3 || profile_gain == 0.0 || front_contact.is_none() {
                                    return 0.0;
                                }
                                let rel = sg.root_h - geom.skull_center_h
                                    + chain.link_vecs[..link_idx].iter().sum::<Vec3>()
                                    + chain.link_vecs[link_idx] * u;
                                geom.front_layers.guide_offset(rel, head_scale) * profile_gain
                            };
                            let tip_offset = sample_offset(1.0);
                            let mid_offset = sample_offset(HAIR_MID_SAMPLE);
                            if let Some((body_map, spine, to_world, to_skel)) = body_contact {
                                let chest_fwd_s = spine.fwd[2];
                                let chest_left_s = spine.left[2];
                                let escape_dir_s = (chest_left_s * (0.82 * strand_side) - chest_fwd_s * (1.0 - 0.42 * strand_side.abs()))
                                    .normalize_or(-chest_fwd_s);
                                let support_up_s = to_skel.transform_vector3(Vec3::Z).normalize_or(Vec3::Z);
                                let rest_pose_s = support_up_s.extend(self.recline);
                                let margin = (link_r * 0.5).max(0.002);
                                let sample_contact = |u: f32, offset: f32| {
                                    let sample_w = pivot_w.lerp(hit.pos, u);
                                    let p_s = to_skel.transform_point3(sample_w) + chest_fwd_s * offset;
                                    let before_s = to_skel.transform_point3(pivot_w.lerp(target_tip_w, u));
                                    let torso_front = (before_s - spine.pts[2]).dot(chest_fwd_s);
                                    let fl = if s >= 3 {
                                        smoothstep(-0.065, -0.015, torso_front + 0.080)
                                    } else {
                                        0.0
                                    };
                                    let bl = if s <= 2 { 1.0 - smoothstep(0.065, 0.125, torso_front) } else { 0.0 };
                                    let at = if s <= 2 {
                                        prone_w * (1.0 - smoothstep(0.015, 0.085, torso_front))
                                    } else {
                                        0.0
                                    };
                                    let push_s = body_map.push(
                                        &spine,
                                        p_s,
                                        before_s,
                                        chest_fwd_s,
                                        escape_dir_s,
                                        at,
                                        fl,
                                        bl,
                                        rest_pose_s,
                                        BodyContact::guide(margin),
                                    );
                                    let push_s = match (&geom.live_surface, contacts.front) {
                                        (Some(live), Some(frame)) if s <= 2 => live.refine(frame, p_s, false, bl, margin, push_s),
                                        (Some(live), Some(frame)) => push_s * (1.0 - live.front_coverage(frame, p_s, fl)),
                                        _ => push_s,
                                    };
                                    let (shoulder, weight) = body_map.collar_contact(&spine, geom.live_surface.as_deref(), p_s, margin);
                                    to_world.transform_vector3(push_s.lerp(shoulder, weight))
                                };
                                let corr =
                                    hair_link_contact(sample_contact(1.0, tip_offset), sample_contact(HAIR_MID_SAMPLE, mid_offset), 0.095);
                                let body_push = corr.length();
                                if body_push > 1e-5 {
                                    let dir = (hit.pos + corr - pivot_w).normalize_or(target_dir_w);
                                    hit.pos = pivot_w + dir * bone_len;
                                    hit.damp = hit.damp.min(0.84);
                                    let n = corr / body_push;
                                    if body_push > hit.pushed {
                                        hit.pushed = body_push;
                                        hit.normal = n;
                                    }
                                }
                            }
                            if let Some((front, to_world, to_skel)) = front_contact {
                                let head_front = if s >= 3 { 1.0 } else { 0.0 };
                                // Back strands (`s <= 2`) must NEVER get front-recovery pull inside
                                // the torso; only front/side strands (`s >= 3`) anchor in front!
                                let back_anchor_s = front.origin - (front.rotation * Vec3::X) * 0.15;
                                let rest_tip_s = if s >= 3 {
                                    to_skel.transform_point3(target_tip_w)
                                } else {
                                    back_anchor_s
                                };
                                let rest_mid_s = if s >= 3 {
                                    to_skel.transform_point3(pivot_w.lerp(target_tip_w, HAIR_MID_SAMPLE))
                                } else {
                                    back_anchor_s
                                };
                                // Tight 2-3 mm clearance so front strands rest snugly on the breasts
                                // instead of floating high above them!
                                let margin = (link_r * 0.5).max(0.002);
                                let sample_contact = |u: f32, rest_s, offset: f32| {
                                    let sample_w = pivot_w.lerp(hit.pos, u);
                                    let p_s = to_skel.transform_point3(sample_w) + (front.rotation * Vec3::X) * offset;
                                    let side = front.side_with_rest(p_s, p_s, rest_s, head_front);
                                    let push = front.contact_push(p_s, side, 0.90, BodyContact::guide(margin));
                                    let push = geom
                                        .live_surface
                                        .as_ref()
                                        .map_or(push, |live| live.refine(front, p_s, true, side, margin, push));
                                    let covered = body_contact.map_or(0.0, |(map, spine, _, _)| {
                                        map.collar_contact(&spine, geom.live_surface.as_deref(), p_s, margin).1
                                    });
                                    to_world.transform_vector3(push * (1.0 - covered))
                                };
                                let corr = hair_link_contact(
                                    sample_contact(1.0, rest_tip_s, tip_offset),
                                    sample_contact(HAIR_MID_SAMPLE, rest_mid_s, mid_offset),
                                    0.085,
                                );
                                let chest_push = corr.length();
                                if chest_push > 1e-5 {
                                    let dir = (hit.pos + corr - pivot_w).normalize_or(target_dir_w);
                                    hit.pos = pivot_w + dir * bone_len;
                                    hit.damp = hit.damp.min(0.84);
                                    let n = corr / chest_push;
                                    if chest_push > hit.pushed {
                                        hit.pushed = chest_push;
                                        hit.normal = n;
                                    }
                                }
                            }
                            hit
                        },
                        h,
                    )
                };

            step(&mut self.strands[s], &sg.chain, &chain_pose, hair_extras.surface_friction);
            if sg.contact_span > 0.0 {
                for (side, state) in self.contact_lanes[s].iter_mut().enumerate() {
                    let chain = contact_lane(sg, side);
                    let mut cp = chain_pose;
                    cp.local_pos[1..].copy_from_slice(&chain.link_vecs[..HAIR_LINKS - 1]);
                    step(state, &chain, &cp, hair_extras.surface_friction);
                }
            }

            // Advance 1-DOF Cosserat axial ribbon twist:
            // - `static_untwist` counter-rotates the lower ponytail/locks smoothly out of a held
            //   head twist relative to the torso so hair relaxes back to face down the back/chest!
            // - `yaw_lag` + `sweep_roll` + `wind_swirl` add natural transient ribbon roll.
            let deltas = self.strands[s].interpolated_deltas(1.0, 1.0);
            let bend_mid = deltas[1].to_scaled_axis();
            let spine_w = (head_world_rot * sg.hang_h).normalize_or(Vec3::NEG_Z);
            let head_twist_around_spine = head_rel_axis.dot(spine_w);
            let static_untwist = (-head_twist_around_spine * 0.55).clamp(-0.34, 0.34);
            let yaw_lag = -head_omega_h.dot(sg.hang_h) * 0.065;
            let sweep_roll = bend_mid.x * 0.16;
            let wind_swirl = if wind_speed > 0.05 {
                let ph = self.wind_phase + s as f32 * 1.67;
                (0.055 * (wind_speed / 5.0).clamp(0.0, 1.0)) * (ph * 1.31).sin()
            } else {
                0.0
            };
            self.strand_twist[s].step(static_untwist + yaw_lag + sweep_roll + wind_swirl, 7.5, 0.72, 0.38, h);

            // Subtle cross-axis aerodynamic card fanning during fast turns or wind (strictly zero at rest).
            let whip_fan = head_omega_h.cross(sg.hang_h) * 0.014;
            let wind_fan = if wind_speed > 0.05 {
                let ph = self.wind_phase + s as f32 * 2.094;
                let w_loc = head_world_rot.inverse() * strand_wind_w;
                sg.hang_h.cross(w_loc) * (0.012 * (ph * 1.93).sin())
            } else {
                Vec3::ZERO
            };
            let extra_fan = (whip_fan + wind_fan).clamp_length_max(0.14);
            for (k, bend) in deltas.into_iter().enumerate() {
                let distal = k as f32 / (HAIR_LINKS - 1) as f32;
                self.card_bends[s][k].step_with_fan(bend, extra_fan, distal, sg.total_length, h);
            }
        }
    }

    /// Clear the GPU hair sentinel when hair physics is disabled, Legacy mode, or no hair is worn.
    pub fn clear_palette(palette: &mut [[[f32; 4]; 4]]) {
        let base_idx = AVATAR_HAIR_PHYSICS as usize;
        if let Some(m) = palette.get_mut(base_idx) {
            *m = Mat4::IDENTITY.to_cols_array_2d();
        }
    }

    /// Pack the GPU hair weight-transfer, 6-strand spline, and live body/world
    /// collision guard block into `palette[AVATAR_HAIR_PHYSICS..+AVATAR_HAIR_MATRICES]`.
    #[allow(clippy::too_many_arguments)]
    pub fn write_hair_deform(
        &self,
        hrig: &HairRig,
        erig: Option<&EnhancedRig>,
        rig: &Rig,
        base: &SkeletonBase,
        geom: &HairGeometry,
        skel_to_world: Mat4,
        alpha: f32,
        strength: f32,
        palette: &mut [[[f32; 4]; 4]],
    ) {
        let h_base = AVATAR_HAIR_PHYSICS as usize;
        let h_end = h_base + AVATAR_HAIR_MATRICES as usize;
        if palette.len() < h_end {
            return;
        }
        // The pelvis un-skin matrix cancels ordinary animation, but cannot
        // cancel an extra offset on its BUTT child. Read the saved pose for
        // that influence before blending. Keep its original group and weight.
        // H[0][3].xy is zero outside Enhanced mode. A binding can be present
        // independently of the hair simulation marker in .w.
        let (joint, saved) = hrig.butt_binding.filter(|&(_, slot)| slot < palette.len()).unwrap_or_default();
        let s = strength.clamp(0.0, 1.0);
        if !geom.has_any() || s <= 1e-4 || !self.strands.iter().any(ChainState::is_initialized) {
            Self::clear_palette(palette);
            palette[h_base][3] = [joint as f32, saved as f32, 0.0, 1.0];
            return;
        }
        let Some(head_pal) = palette.get(hrig.head).map(Mat4::from_cols_array_2d) else {
            Self::clear_palette(palette);
            return;
        };
        if !head_pal.is_finite() || head_pal.determinant().abs() < 1e-8 {
            Self::clear_palette(palette);
            return;
        }
        let head_pal_inv = head_pal.inverse();
        let (_, head_rot, _) = head_pal.to_scale_rotation_translation();
        let head_rot = head_rot.normalize();

        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let head_rest = neutral.get(hrig.head).copied().unwrap_or(Mat4::IDENTITY);
        let head_rest_inv = head_rest.inverse();

        // H[0]: Header + cranium ellipsoid shell + smooth body-weight transfer radii + sentinel.
        // Keep the gathered flag separate from the signed glide. A ponytail
        // is still tied as its shoulder preference passes through zero.
        let gpu_glide_side = if geom.ponytail_gathered { self.smooth_glide_side } else { 0.0 };
        let h0 = Mat4::from_cols(
            Vec4::new(
                geom.skull_center_h.x,
                geom.skull_center_h.y,
                geom.skull_center_h.z,
                geom.skull_radii.x,
            ),
            Vec4::new(geom.skull_radii.y, geom.skull_radii.z, HAIR_RELEASE_START_M, HAIR_RELEASE_END_M),
            Vec4::new(s, geom.max_length, hrig.head as f32, gpu_glide_side),
            Vec4::new(
                joint as f32,
                saved as f32,
                u8::from(geom.ponytail_gathered) as f32,
                AVATAR_HAIR_MARK,
            ),
        );
        palette[h_base] = h0.to_cols_array_2d();
        // H[1] = M_head_posed, H[2] = M_head_inv
        palette[h_base + 1] = head_pal.to_cols_array_2d();
        palette[h_base + 2] = head_pal_inv.to_cols_array_2d();

        // H[3..11]: 8 exact body-bone un-skinning matrices `M_rest[head]^-1 * M_rest[b] * M_pal[b]^-1`.
        for (g, &bone_opt) in hrig.body_bones.iter().enumerate() {
            let u_mat = bone_opt
                .and_then(|j| {
                    let m_pal = palette.get(j).map(Mat4::from_cols_array_2d)?;
                    let m_rest = neutral.get(j).copied()?;
                    (m_pal.is_finite() && m_pal.determinant().abs() > 1e-8).then(|| head_rest_inv * m_rest * m_pal.inverse())
                })
                .unwrap_or(head_pal_inv);
            palette[h_base + 3 + g] = u_mat.to_cols_array_2d();
        }

        // H[11..13]: O(1) 4-bit joint-group bitfield (24-bit exact floats, zero NaNs).
        let pack_mat = |slice: &[f32]| -> [[f32; 4]; 4] {
            [
                [slice[0], slice[1], slice[2], slice[3]],
                [slice[4], slice[5], slice[6], slice[7]],
                [slice[8], slice[9], slice[10], slice[11]],
                [slice[12], slice[13], slice[14], slice[15]],
            ]
        };
        palette[h_base + 11] = pack_mat(&hrig.joint_group_words[0..16]);
        palette[h_base + 12] = pack_mat(&hrig.joint_group_words[16..32]);

        // H[13..25]: 6 strands Ã— 2 matrices (smooth alpha-interpolated 4-node spline deltas + bend rotations).
        // H[43..55]: off-center collision curves relative to the central guide.
        // H[55..61]: corresponding mid/tip rotations; H[61..63]: span and transverse axis, plus resting pose.
        palette[h_base + 61..h_base + 63].fill([[0.0; 4]; 4]);
        for si in 0..HAIR_STRANDS {
            let sg = &geom.strands[si];
            let slot = h_base + 13 + 2 * si;
            if !sg.active || !self.strands[si].is_initialized() {
                palette[slot] = [[0.0; 4]; 4];
                palette[slot + 1] = [[0.0; 4]; 4];
                continue;
            }
            let gravity: [Quat; HAIR_LINKS] = std::array::from_fn(|k| {
                let q = self.prev_grav_rot[si][k].slerp(self.cur_grav_rot[si][k], alpha);
                Quat::IDENTITY.slerp(q, s).normalize()
            });
            let curve = |chain: &ChainGeometry<HAIR_LINKS>, bends: [Quat; HAIR_LINKS], mut axes: Option<&mut [Vec3; HAIR_LINKS]>| {
                let mut rest = sg.root_h;
                let mut posed = head_pal.transform_point3(rest);
                let mut rotation = Quat::IDENTITY;
                let mut length = 0.0;
                let mut cols = [Vec4::ZERO; HAIR_LINKS];
                let mut normals = [Vec3::ZERO; 2];
                for k in 0..HAIR_LINKS {
                    let link = chain.link_vecs[k];
                    rest += link;
                    length += chain.link_lens[k];
                    rotation = (rotation * gravity[k] * bends[k]).normalize();
                    let frame = head_rot * rotation;
                    posed += frame * link;
                    if let Some(axis) = axes.as_mut() {
                        axis[k] = frame * Vec3::X;
                    }
                    cols[k] = (posed - head_pal.transform_point3(rest)).extend(length);
                    if k == 1 || k == 3 {
                        // The accumulated rotation is continuous through a half turn. Keep
                        // that branch for interpolation between neighboring card responses.
                        normals[k / 2] = head_rot * rotation.to_scaled_axis();
                    }
                }
                (Mat4::from_cols(cols[0], cols[1], cols[2], cols[3]), normals)
            };
            let mut axes = [Vec3::ZERO; HAIR_LINKS];
            let layered_rear = sg.zone_dir_h.x < 0.0 && geom.rear_layers.0 != [0; 3];
            let (mut s_disp, [rot_mid, rot_tip]) = curve(
                &sg.chain,
                self.strands[si].interpolated_deltas(alpha, s),
                layered_rear.then_some(&mut axes),
            );
            let (soft, soft_normals) = curve(
                &sg.chain,
                self.card_bends[si].map(|b| Quat::from_scaled_axis(b.previous.lerp(b.angle, alpha) * s)),
                None,
            );
            // Share the rest arc lengths. Limit card-to-card spread smoothly so overlapping alpha
            // cards trail naturally without separating into a fuzzy cloud during fast motion.
            let difference = soft - s_disp;
            let limit = (0.14 * sg.total_length).clamp(0.012, 0.060);
            let peak_sq = difference
                .to_cols_array_2d()
                .into_iter()
                .map(|v| Vec4::from_array(v).length_squared())
                .fold(0.0, f32::max);
            let scale = (1.0 + peak_sq / (limit * limit)).sqrt().recip();
            let mut spread = difference * scale;
            let normals = &mut palette[h_base + 40 + si / 2];
            for (k, original) in [rot_mid, rot_tip].into_iter().enumerate() {
                normals[2 * (si % 2) + k] = ((soft_normals[k] - original) * scale).extend(0.0).to_array();
            }
            if sg.contact_span > 0.0 && self.contact_lanes[si].iter().all(ChainState::is_initialized) {
                palette[h_base + 61 + si / 4][si % 4] = hair_contact_axis(sg.zone_dir_h).extend(sg.contact_span).to_array();
                for (side, state) in self.contact_lanes[si].iter().enumerate() {
                    let (edge, turns) = curve(&contact_lane(sg, side), state.interpolated_deltas(alpha, s), None);
                    let diff = edge - s_disp;
                    let axis = head_rot * hair_contact_axis(sg.zone_dir_h);
                    let gain = contact_lane_gain(diff, axis, sg.contact_span);
                    palette[h_base + 43 + 2 * si + side] = (diff * gain).to_cols_array_2d();
                    for (k, original) in [rot_mid, rot_tip].into_iter().enumerate() {
                        palette[h_base + 55 + si][2 * side + k] = ((turns[k] - original) * gain).extend(0.0).to_array();
                    }
                }
            }
            if layered_rear {
                limit_rear_lag(&mut s_disp, &mut spread, axes, (geom.skull_radii.x / 0.118).clamp(0.65, 1.65));
            }
            palette[h_base + 34 + si] = spread.to_cols_array_2d();
            let tw = self.strand_twist[si];
            let twist_rad = (tw.prev_angle + (tw.angle - tw.prev_angle) * alpha) * s;
            let s_meta = Mat4::from_cols(
                Vec4::new(sg.zone_dir_h.x, sg.zone_dir_h.y, sg.zone_dir_h.z, sg.sharpness),
                Vec4::new(sg.root_h.x, sg.root_h.y, sg.root_h.z, sg.total_length),
                Vec4::new(rot_mid.x, rot_mid.y, rot_mid.z, twist_rad),
                Vec4::new(rot_tip.x, rot_tip.y, rot_tip.z, 1.0),
            );
            palette[slot] = s_disp.to_cols_array_2d();
            palette[slot + 1] = s_meta.to_cols_array_2d();
        }

        // H[25..32]: 14 live shaped anatomical body collision capsules in skeleton space (2 per mat4x4!).
        let pack_cap_pair = |c0: Option<(Vec3, f32, Vec3, f32)>, c1: Option<(Vec3, f32, Vec3, f32)>| -> [[f32; 4]; 4] {
            let (a0, ra0, b0, rb0) = c0.unwrap_or((Vec3::ZERO, 0.0, Vec3::ZERO, 0.0));
            let (a1, ra1, b1, rb1) = c1.unwrap_or((Vec3::ZERO, 0.0, Vec3::ZERO, 0.0));
            Mat4::from_cols(
                Vec4::new(a0.x, a0.y, a0.z, ra0),
                Vec4::new(b0.x, b0.y, b0.z, rb0),
                Vec4::new(a1.x, a1.y, a1.z, ra1),
                Vec4::new(b1.x, b1.y, b1.z, rb1),
            )
            .to_cols_array_2d()
        };
        let body_caps = build_hair_body_capsules(hrig, erig, rig, base, geom, palette);
        let front = chest_surface(hrig, rig, geom, &body_caps, palette).map_or([[[0.0; 4]; 4]; 2], ChestSurface::palette);
        let body_map_slot_1 = if let (Some(map), Some(base_idx)) = (geom.body_map.as_deref(), geom.body_map_base)
            && let Some(live_spine) = LiveSpine::from_palette(hrig, map, palette)
        {
            // When the mesh-fitted body surface map is active, H[25..28] carries the live
            // articulated spine polyline replacing the 7 puffy torso capsules (`neck`, `upper_chest`,
            // `trap_l/r`, `back_l/r`, `lower_torso`), while H[28..31] and H[31][2..4] keep live
            // breast fallback + measured arms, forearms, and jaw/cranium!
            let spine_mats = live_spine.palette();
            palette[h_base + 25..h_base + 28].copy_from_slice(&spine_mats);
            for ci in 3..6usize {
                palette[h_base + 25 + ci] = pack_cap_pair(body_caps[2 * ci], body_caps[2 * ci + 1]);
            }
            palette[h_base + 31] = pack_cap_pair(None, body_caps[13]);
            (base_idx + 1) as f32
        } else {
            for ci in 0..7usize {
                palette[h_base + 25 + ci] = pack_cap_pair(body_caps[2 * ci], body_caps[2 * ci + 1]);
            }
            0.0f32
        };
        palette[h_base + 63..h_base + 65].copy_from_slice(&front);
        // The centers use xyz. Their w slots can hold the back profile
        // because all three radii are already available in H[64].xyz.
        for (row, depth) in geom.rear_layers.0.into_iter().enumerate() {
            palette[h_base + 63][row][3] = depth as f32;
        }
        for (row, depth) in geom.front_layers.0.into_iter().enumerate() {
            palette[h_base + 64][row][3] = depth as f32;
        }

        // H[32..34]: Closest 3 temporally-smoothed solid world obstacles + floor plane in skeleton space.
        let world_to_skel = if skel_to_world.is_finite() && skel_to_world.determinant().abs() > 1e-8 {
            skel_to_world.inverse()
        } else {
            Mat4::IDENTITY
        };
        let to_skel_obs = |(pt_w, sr, n_w, ext): (Vec3, f32, Vec3, f32)| -> (Vec3, f32, Vec3, f32) {
            if ext <= 1e-3 {
                return (Vec3::ZERO, 0.0, Vec3::ZERO, 0.0);
            }
            let p_s = world_to_skel.transform_point3(pt_w);
            let n_s = world_to_skel.transform_vector3(n_w).normalize_or(Vec3::Z);
            if p_s.is_finite() && n_s.is_finite() {
                (p_s, sr.max(0.0), n_s, ext)
            } else {
                (Vec3::ZERO, 0.0, Vec3::ZERO, 0.0)
            }
        };
        let obs0 = to_skel_obs(self.smooth_gpu_obs[0]);
        let obs1 = to_skel_obs(self.smooth_gpu_obs[1]);
        let obs2 = to_skel_obs(self.smooth_gpu_obs[2]);
        palette[h_base + 32] = Mat4::from_cols(
            Vec4::new(obs0.0.x, obs0.0.y, obs0.0.z, obs0.1),
            Vec4::new(obs0.2.x, obs0.2.y, obs0.2.z, obs0.3),
            Vec4::new(obs1.0.x, obs1.0.y, obs1.0.z, obs1.1),
            Vec4::new(obs1.2.x, obs1.2.y, obs1.2.z, obs1.3),
        )
        .to_cols_array_2d();

        // H[33]: Floor plane in skeleton space (`col 0 = (n.xyz, d)` where `dot(p, n) >= d`, `col 1.w = active`)
        // + 3rd world obstacle in `col 2..3`.
        let (floor_n, floor_d, floor_act) = if let Some(fz) = self.last_floor_z {
            let p_s = world_to_skel.transform_point3(Vec3::new(skel_to_world.w_axis.x, skel_to_world.w_axis.y, fz + 0.003));
            let n_s = world_to_skel.transform_vector3(Vec3::Z).normalize_or(Vec3::Z);
            (n_s, p_s.dot(n_s), 1.0f32)
        } else {
            (Vec3::Z, -100.0, 0.0f32)
        };
        let chest_fwd_s = hrig.body_bones[1]
            .and_then(|j| palette.get(j).map(Mat4::from_cols_array_2d))
            .map(|m| m.to_scale_rotation_translation().1)
            .filter(|q| q.is_finite())
            .map_or(Vec3::X, |q| (q.normalize() * Vec3::X).normalize_or(Vec3::X));
        let anti_tunnel_vec = chest_fwd_s * (self.last_prone_w * (1.0 - 0.48 * self.recline));
        let support_up = world_to_skel.transform_vector3(Vec3::Z).normalize_or(Vec3::Z);
        palette[h_base + 62][2] = support_up.extend(self.recline).to_array();
        palette[h_base + 62][3] = chest_fwd_s.extend(body_map_slot_1).to_array();
        palette[h_base + 33] = Mat4::from_cols(
            Vec4::new(floor_n.x, floor_n.y, floor_n.z, floor_d),
            Vec4::new(anti_tunnel_vec.x, anti_tunnel_vec.y, anti_tunnel_vec.z, floor_act),
            Vec4::new(obs2.0.x, obs2.0.y, obs2.0.z, obs2.1),
            Vec4::new(obs2.2.x, obs2.2.y, obs2.2.z, obs2.3),
        )
        .to_cols_array_2d();
    }
}

/// One response per connected sheet, including duplicated vertices along UV/material seams.
/// Positions are in mesh rest space and are shared by all instances of this LOD.
#[derive(Clone, Copy, Default)]
pub(super) struct HairCardVertex {
    pub response: u8,
    // Two 10-bit offsets to the shared guide in bind space, then two
    // 6-bit distances from the inner edge (back and front contact).
    pub anchor: u32,
}

#[cfg(test)]
fn hair_card_responses(faces: &[Option<PickFace>]) -> Vec<Vec<u8>> {
    hair_card_vertices(faces)
        .into_iter()
        .map(|face| face.into_iter().map(|v| v.response).collect())
        .collect()
}

pub(super) fn hair_card_vertices(faces: &[Option<PickFace>]) -> Vec<Vec<HairCardVertex>> {
    use crate::fast_hash::FastMap;
    fn root(parents: &mut [usize], mut i: usize) -> usize {
        while parents[i] != i {
            parents[i] = parents[parents[i]];
            i = parents[i];
        }
        i
    }
    let total_verts: usize = faces.iter().flatten().map(|f| f.positions.len()).sum();
    let total_tris: usize = faces.iter().flatten().map(|f| f.indices.len() / 3).sum();
    // Connect sheets across manifold edges, including UV/material seams. A single
    // coincident point or a fan of edges at the scalp does not join the loose tips.
    let mut parents = Vec::with_capacity(total_tris);
    let mut triangles = Vec::with_capacity(total_tris);
    let mut edges = FastMap::<(usize, usize), (usize, usize, u32)>::with_capacity_and_hasher(total_tris * 2, Default::default());
    let mut coincident = FastMap::<[usize; 3], usize>::with_capacity_and_hasher(total_tris, Default::default());
    let mut points = Vec::with_capacity(total_verts);
    let mut welded = FastMap::with_capacity_and_hasher(total_verts, Default::default());
    let mut face_ids = Vec::with_capacity(faces.len());
    for face in faces {
        let mut ids = Vec::new();
        if let Some(face) = face {
            ids.reserve(face.positions.len());
            for p in &face.positions {
                let key = p.map(|x| if x == 0.0 { 0 } else { x.to_bits() });
                ids.push(*welded.entry(key).or_insert_with(|| {
                    let i = points.len();
                    points.push(Vec3::from_array(*p));
                    i
                }));
            }
            for tri in face.indices.as_chunks::<3>().0 {
                let (Some(&a), Some(&b), Some(&c)) = (ids.get(tri[0] as usize), ids.get(tri[1] as usize), ids.get(tri[2] as usize)) else {
                    continue;
                };
                if a == b || b == c || c == a {
                    continue;
                }
                let index = triangles.len();
                triangles.push([a, b, c]);
                // Merge double-sided coincident back-face triangles into the same card instead of
                // raising interior edge counts from 2 -> 4 and shattering cards into per-triangle noise.
                let mut sorted = [a, b, c];
                sorted.sort_unstable();
                if let Some(&first) = coincident.get(&sorted) {
                    parents.push(first);
                    continue;
                }
                coincident.insert(sorted, index);
                parents.push(index);
                for (a, b) in [(a, b), (b, c), (c, a)] {
                    // A seam has one triangle on either side. Two cards starting
                    // at the same edge in the same direction remain separate.
                    let pair = edges.entry((a.min(b), a.max(b))).or_insert((usize::MAX, usize::MAX, 0));
                    if a < b {
                        pair.0 = index;
                    } else {
                        pair.1 = index;
                    }
                    pair.2 += 1;
                }
            }
        }
        face_ids.push(ids);
    }
    for &(a, b, count) in edges.values() {
        if count == 2 && a != usize::MAX && b != usize::MAX {
            let a = root(&mut parents, a);
            let b = root(&mut parents, b);
            parents[b] = a;
        }
    }
    let mut bounds = FastMap::default();
    for (i, tri) in triangles.iter().enumerate() {
        let (lo, hi) = bounds.entry(root(&mut parents, i)).or_insert((points[tri[0]], points[tri[0]]));
        for &v in tri {
            *lo = lo.min(points[v]);
            *hi = hi.max(points[v]);
        }
    }
    // Guide choice must vary between hanging strips, not across a single
    // strip as it crosses the shoulder. Average the hanging part, excluding
    // its scalp exit. A broad welded cap still uses the spatial field.
    let mut axes = vec![Vec3::ZERO; triangles.len()];
    for (i, tri) in triangles.iter().enumerate() {
        let id = root(&mut parents, i);
        let (lo, hi) = bounds[&id];
        let h = (hi.z - lo.z).max(0.001);
        let [a, b, c] = tri.map(|j| points[j]);
        let center = (a + b + c) / 3.0;
        let w = (b - a).cross(c - a).length() * smoothstep(0.05, 0.42, (hi.z - center.z) / h);
        axes[id] += center.truncate().extend(1.0) * w;
    }
    let single = bounds.len() == 1;
    let mut responses = vec![0u8; triangles.len()];
    for (&id, &(lo, hi)) in &bounds {
        let size = hi - lo;
        let gain = smoothstep(0.09, 0.22, size.z) * (1.0 - smoothstep(0.11, 0.24, size.y)) * (1.0 - smoothstep(0.18, 0.33, size.x));
        let axis = axes[id];
        axes[id] = if gain > 0.0 && axis.z > 1e-10 && axis.is_finite() {
            (axis.truncate() / axis.z).extend(gain)
        } else if single {
            return Vec::new();
        } else {
            Vec3::ZERO
        };
        let center = ((lo + hi) * 512.0).round().as_ivec3();
        let hash = center
            .to_array()
            .into_iter()
            .fold(2166136261u32, |h, x| (h ^ x as u32).wrapping_mul(16777619));
        responses[id] = ((hash ^ (hash >> 16)).wrapping_mul(0x85ebca6b) >> 24) as u8;
    }
    // Measure the actual width in the contact direction at successive
    // heights. A single bounding box would mistake curls for thickness.
    // Store x and -x so both extrema can use the same max/lerp operations.
    const SECTIONS: usize = 16;
    let mut profiles = FastMap::default();
    for (i, tri) in triangles.iter().enumerate() {
        let id = root(&mut parents, i);
        if axes[id].z <= 0.0 {
            continue;
        }
        let (lo, hi) = bounds[&id];
        let section = profiles
            .entry(id)
            .or_insert_with(|| [glam::Vec2::splat(f32::NEG_INFINITY); SECTIONS + 1]);
        let row = |v: usize| (points[v].z - lo.z) / (hi.z - lo.z) * SECTIONS as f32;
        for k in 0..3 {
            let (a, b) = (tri[k], tri[(k + 1) % 3]);
            let (u, v) = (row(a), row(b));
            if u == v {
                continue;
            }
            let first = u.min(v).ceil() as usize;
            let end = u.max(v).floor().min(SECTIONS as f32) as usize + 1;
            for (r, edge) in section.iter_mut().enumerate().take(end).skip(first) {
                let x = points[a].x + (points[b].x - points[a].x) * ((r as f32 - u) / (v - u));
                *edge = edge.max(glam::Vec2::new(x, -x));
            }
        }
    }
    // Coincident seam and junction vertices must still land at exactly the same
    // position. Average only here; each sheet retains its own response beyond it.
    let mut weights = vec![(0u64, 0u64, Vec3::ZERO, glam::Vec2::ZERO); points.len()];
    for (i, tri) in triangles.iter().enumerate() {
        let id = root(&mut parents, i);
        for &v in tri {
            weights[v].0 += u64::from(responses[id]);
            weights[v].1 += 1;
            weights[v].2 += axes[id];
            if let Some(profile) = profiles.get(&id) {
                let (lo, hi) = bounds[&id];
                let p = points[v];
                let row = (p.z - lo.z) / (hi.z - lo.z) * SECTIONS as f32;
                let r = (row as usize).min(SECTIONS - 1);
                let edge = profile[r].lerp(profile[r + 1], row - r as f32);
                if edge.is_finite() {
                    weights[v].3 += (edge - glam::Vec2::new(p.x, -p.x)).max(glam::Vec2::ZERO) * axes[id].z;
                }
            }
        }
    }
    face_ids
        .into_iter()
        .map(|ids| {
            ids.into_iter()
                .map(|i| {
                    let (sum, count, axes, width) = weights[i];
                    let response = (sum / count.max(1)) as u8;
                    let axis = axes / count.max(1) as f32;
                    let anchor = if axis.z > 0.0 {
                        let delta = ((axis.truncate() - points[i].truncate()) * axis.z).clamp_length_max(0.127);
                        let [x, y] = delta.to_array().map(|v| (v * 4000.0 + 512.0).round() as u32);
                        // Allow compression on contact but retain about half the
                        // original depth of a folded strip, capped at 15.75 mm.
                        let [back, front] = width.to_array().map(|d| (d * 2000.0 / count as f32).round().min(63.0) as u32);
                        x | (y << 10) | (back << 20) | (front << 26)
                    } else {
                        0
                    };
                    HairCardVertex { response, anchor }
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
fn soft_contact_ramp(u: f32, eps: f32) -> f32 {
    if u <= -eps {
        0.0
    } else if u < eps {
        let t = u + eps;
        (t * t) / (4.0 * eps)
    } else {
        u
    }
}

// Linearized length constraint in the contact tangent plane. Never remove
// the outward displacement that stopped the card crossing the surface.
#[cfg(test)]
fn hair_slide_ref(point: Vec3, normal: Vec3, tether: Vec4, axis: Vec3, long_w: f32) -> Vec3 {
    let v = point - tether.truncate();
    let reach = 1.035 * tether.w;
    let excess = v.length_squared() - reach * reach;
    if long_w <= 0.0 || tether.w <= 0.05 || excess <= 0.0 {
        return point;
    }
    // Prefer travel down the guide over shrinking the card across its width.
    let radial = v - normal * v.dot(normal);
    let along = axis - normal * axis.dot(normal);
    let tangent = radial.lerp(along * along.dot(radial), 0.80);
    let factor = 0.5 * excess / tangent.dot(radial).max(0.10 * reach * reach);
    point - tangent * (factor.min(0.15) * long_w * smootherstep(0.05, 0.15, tether.w))
}

/// CPU reference evaluator mirroring `object.wgsl`'s GPU hair weight-transfer,
/// 6-strand spline interpolation, and tapered capsule/world collision guard
/// (used by unit tests to prove exact parity and zero rest-pose seam).
#[cfg(test)]
pub fn eval_hair_rigged_vertex_ref(
    palette: &[[[f32; 4]; 4]],
    joints: [usize; 4],
    inv_binds: [Mat4; 4],
    weights: [f32; 4],
    vp: Vec3,
) -> (Vec3, f32) {
    eval_hair_rigged_vertex_with_body_map_ref(palette, None, joints, inv_binds, weights, vp)
}

#[cfg(test)]
pub(super) fn eval_hair_rigged_vertex_with_body_map_ref(
    palette: &[[[f32; 4]; 4]],
    body_map: Option<&BodySurfaceMap>,
    joints: [usize; 4],
    inv_binds: [Mat4; 4],
    weights: [f32; 4],
    vp: Vec3,
) -> (Vec3, f32) {
    let h_base = AVATAR_HAIR_PHYSICS as usize;
    let h0 = Mat4::from_cols_array_2d(&palette[h_base]);
    let pose_joint = |joint: usize| {
        if joint == h0.w_axis.x as usize && h0.w_axis.y > 0.0 {
            h0.w_axis.y as usize
        } else {
            joint
        }
    };
    if h0.w_axis.w != AVATAR_HAIR_MARK {
        let mut p = Vec3::ZERO;
        let mut ws = 0.0;
        for i in 0..4 {
            if weights[i] > 0.0 {
                let jm = Mat4::from_cols_array_2d(&palette[pose_joint(joints[i])]) * inv_binds[i];
                p += jm.transform_point3(vp) * weights[i];
                ws += weights[i];
            }
        }
        return (p / ws.max(1e-4), 0.0);
    }
    let h_posed = Mat4::from_cols_array_2d(&palette[h_base + 1]);
    let h_inv = Mat4::from_cols_array_2d(&palette[h_base + 2]);
    let joint_group = |j: usize| -> u32 {
        if j >= 192 {
            return 9;
        }
        let word_idx = j / 6;
        let lane = j % 6;
        let m = &palette[h_base + 11 + (word_idx >> 4)];
        let col = (word_idx >> 2) & 3;
        let row = word_idx & 3;
        let bits = m[col][row] as u32;
        (bits >> (lane * 4)) & 15
    };

    let mut p_orig = Vec3::ZERO;
    let mut p_head_rest = Vec3::ZERO;
    let mut ws = 0.0f32;
    for i in 0..4 {
        let wi = weights[i];
        if wi > 0.0 {
            let jm = Mat4::from_cols_array_2d(&palette[pose_joint(joints[i])]) * inv_binds[i];
            let qi = jm.transform_point3(vp);
            p_orig += qi * wi;
            let grp = joint_group(joints[i]);
            let ph_i = if grp == 0 {
                h_inv.transform_point3(qi)
            } else if grp <= 8 {
                Mat4::from_cols_array_2d(&palette[h_base + 2 + grp as usize]).transform_point3(qi)
            } else {
                h_inv.transform_point3(qi)
            };
            p_head_rest += ph_i * wi;
            ws += wi;
        }
    }
    let inv_w = 1.0 / ws.max(1e-4);
    p_orig *= inv_w;
    p_head_rest *= inv_w;

    let skull_c = h0.x_axis.truncate();
    let skull_r = Vec3::new(h0.x_axis.w, h0.y_axis.x, h0.y_axis.y);
    let s_away = scalp_away_distance(p_head_rest, skull_c, skull_r);
    let rel_start = h0.y_axis.z;
    let rel_end = h0.y_axis.w;
    let strength = h0.z_axis.x;
    let release_w = smootherstep(rel_start * 0.6, rel_start + 0.062, s_away) * strength;
    let flex_w = smootherstep(rel_start, rel_end, s_away) * strength;

    let p_head_rigid = h_posed.transform_point3(p_head_rest);
    let mut p_skel = p_orig.lerp(p_head_rigid, release_w);
    let hair_rest = p_skel;
    let hs = (skull_r.x / 0.118).clamp(0.65, 1.65);
    let rel = p_head_rest - skull_c;
    let rear_guide = 1.0 - smootherstep(-0.065 * hs, 0.0, rel.x);
    let mut long_w = 0.0;
    let mut tether = Vec4::ZERO;
    let mut hair_axis = Vec3::ZERO;

    if flex_w > 1e-4 {
        let hair_soft_min = |a: f32, b: f32, k: f32| -> f32 {
            let h = (k - (a - b).abs()).max(0.0) / k;
            (a.min(b) - h * h * k * 0.25).max(0.0)
        };
        let hair_hermite = |p0: Vec3, p1: Vec3, m0: Vec3, m1: Vec3, t: f32| -> Vec3 {
            let t2 = t * t;
            let t3 = t2 * t;
            (2.0 * t3 - 3.0 * t2 + 1.0) * p0 + (t3 - 2.0 * t2 + t) * m0 + (-2.0 * t3 + 3.0 * t2) * p1 + (t3 - t2) * m1
        };
        let dir_h = (Vec3::new(rel.x, rel.y, rel.z.min(-0.02)) + Vec3::new(0.0, 0.0, -1e-4)).normalize_or(Vec3::NEG_Z);
        let u_away = (s_away - rel_start * 0.40).max(0.0);
        let mut disp_acc = Vec3::ZERO;
        let mut root_acc = Vec3::ZERO;
        let mut spine_acc = Vec3::ZERO;
        let mut bend_acc = Vec3::ZERO;
        let mut zone_acc = Vec3::ZERO;
        let mut independent_acc = 0.0;
        let mut length_acc = 0.0;
        let mut twist_acc = 0.0f32;
        let mut w_acc = 0.0f32;
        for si in 0..HAIR_STRANDS {
            let response = 0.50 + 0.35 * (41.0 * rel.y + 17.0 * rel.x).sin() + 0.15 * (37.0 * rel.x - 9.0 * rel.y).sin();
            let s_disp_raw = Mat4::from_cols_array_2d(&palette[h_base + 13 + 2 * si]);
            let mut s_disp = s_disp_raw + Mat4::from_cols_array_2d(&palette[h_base + 34 + si]) * response;
            let s_meta = Mat4::from_cols_array_2d(&palette[h_base + 14 + 2 * si]);
            let act = s_meta.w_axis.w;
            if act <= 1e-4 {
                continue;
            }
            let cos_a = dir_h.dot(s_meta.x_axis.truncate()).max(0.0);
            let w_s = act * (cos_a + 0.08).powf(s_meta.x_axis.w);
            let root_h = s_meta.y_axis.truncate();
            let total_len = s_meta.y_axis.w.max(0.08);
            length_acc += w_s * total_len;
            let u = hair_soft_min(p_head_rest.distance(root_h), u_away * 1.55, 0.050);
            let lane = Vec4::from_array(palette[h_base + 61 + si / 4][si % 4]);
            if lane.w > 0.0 {
                let along = (u / total_len).clamp(0.0, 1.0);
                let span = (lane.w * (0.70 + 0.30 * along * along)).max(1e-4);
                let side = lane.truncate().dot(p_head_rest - root_h) / span;
                let blend = smoothstep(0.0, 1.0, side.abs()) * smoothstep(0.16, 0.62, along);
                let edge = h_base + 43 + 2 * si + usize::from(side > 0.0);
                s_disp += Mat4::from_cols_array_2d(&palette[edge]) * blend;
                independent_acc += blend * w_s;
            }
            let d0 = s_disp.x_axis.w.max(1e-4);
            let d1 = s_disp.y_axis.w.max(d0 + 1e-4);
            let d2 = s_disp.z_axis.w.max(d1 + 1e-4);
            let d3 = s_disp.w_axis.w.max(d2 + 1e-4);
            let v0 = s_disp.x_axis.truncate();
            let v1 = s_disp.y_axis.truncate();
            let v2 = s_disp.z_axis.truncate();
            let v3 = s_disp.w_axis.truncate();
            let w0 = d0;
            let w1 = d1 - d0;
            let w2 = d2 - d1;
            let w3 = d3 - d2;
            let s0 = v0 / w0;
            let s1 = (v1 - v0) / w1;
            let s2 = (v2 - v1) / w2;
            let s3 = (v3 - v2) / w3;
            let g0 = Vec3::ZERO;
            let g1 = 0.5 * (s0 + s1);
            let g2 = 0.5 * (s1 + s2);
            let g3 = 0.5 * (s2 + s3);
            let g4 = s3;
            let delta = if u <= d0 {
                hair_hermite(Vec3::ZERO, v0, g0 * w0, g1 * w0, (u / w0).clamp(0.0, 1.0))
            } else if u <= d1 {
                hair_hermite(v0, v1, g1 * w1, g2 * w1, ((u - d0) / w1).clamp(0.0, 1.0))
            } else if u <= d2 {
                hair_hermite(v1, v2, g2 * w2, g3 * w2, ((u - d1) / w2).clamp(0.0, 1.0))
            } else if u <= d3 {
                hair_hermite(v2, v3, g3 * w3, g4 * w3, ((u - d2) / w3).clamp(0.0, 1.0))
            } else {
                let extra = ((u - d3) / w3.max(0.04)).clamp(0.0, 0.75);
                v3 + (v3 - v2) * extra
            };
            disp_acc += delta * w_s;
            root_acc += root_h * w_s;
            let tip_s = h_posed.transform_point3(root_h + Vec3::new(0.0, 0.0, -total_len)) + s_disp_raw.w_axis.truncate();
            let root_s = h_posed.transform_point3(root_h);
            spine_acc += (tip_s - root_s).normalize_or(Vec3::NEG_Z) * w_s;
            let u_norm = (u / total_len).clamp(0.0, 1.0);
            let mid_rot = s_meta.z_axis.truncate();
            let tip_rot = s_meta.w_axis.truncate();
            let bend_rot = (mid_rot * (2.0 * u_norm).min(1.0)).lerp(tip_rot, (2.0 * u_norm - 1.0).clamp(0.0, 1.0));
            bend_acc += bend_rot * w_s;
            zone_acc += s_meta.x_axis.truncate() * w_s;
            twist_acc += (s_meta.z_axis.w * u_norm) * w_s;
            w_acc += w_s;
        }
        if w_acc > 1e-4 {
            let inv_w = 1.0 / w_acc;
            let disp = (disp_acc * inv_w) * flex_w;
            let root_posed = h_posed.transform_point3(root_acc * inv_w);
            let v_rest = p_skel - root_posed;
            let r_rest = v_rest.length();
            let p_moved = p_skel + disp;
            let v_new = p_moved - root_posed;
            let r_new = v_new.length();
            let arc_w = flex_w
                * (1.0f32 - independent_acc * inv_w).clamp(0.0, 1.0)
                * smootherstep(0.05, 0.14, r_rest)
                * (1.0 - smoothstep(0.96, 1.01, r_new / r_rest.max(1e-4)));
            let shortfall = (r_rest - r_new).max(0.0);
            let restore = 0.70 * arc_w * shortfall / (r_new + 0.80 * shortfall).max(1e-4);
            p_skel = root_posed + v_new * (1.0 + restore);

            // Cosserat ribbon cross-section alignment: un-tilts the hair ribbon width axis (`t_w`,
            // tangent to the head circumference and strictly zero along the radial spine) out of
            // the tilted head frame into the live gravity-draped strand frame (C2 smooth, Lipschitz = 1.0).
            let cross_ramp = smootherstep(0.05, 0.15, r_rest);
            let bend_rad = (bend_acc * inv_w) * (flex_w * cross_ramp);
            if bend_rad.length_squared() > 1e-6 {
                let bend_ang = bend_rad.length();
                let t_h = Vec3::new(-zone_acc.y, zone_acc.x, 0.0).normalize_or(Vec3::Y);
                let t_w = h_posed.transform_vector3(t_h).normalize_or(Vec3::Y);
                let cross_off = v_rest.dot(t_w).clamp(-0.075, 0.075);
                if cross_off.abs() > 1e-4 {
                    let r_scaled = t_w * cross_off;
                    let r_aligned = Quat::from_axis_angle(bend_rad / bend_ang, bend_ang) * r_scaled;
                    p_skel += r_aligned - r_scaled;
                }
            }

            let twist_rad = (twist_acc * inv_w) * (flex_w * cross_ramp);
            if twist_rad.abs() > 1e-4 && spine_acc.length_squared() > 1e-6 {
                let spine_axis = spine_acc.normalize();
                let v_cur = p_skel - root_posed;
                let along = v_cur.dot(spine_axis);
                let r_lat = v_cur - spine_axis * along;
                let lat_len = r_lat.length();
                if lat_len > 1e-4 {
                    let lat_scale = (0.115 / lat_len).min(1.0);
                    let r_rot = Quat::from_axis_angle(spine_axis, twist_rad * lat_scale) * r_lat;
                    p_skel = root_posed + spine_axis * along + r_rot;
                }
            }
            // Face-length fringe needs its extra reach to yield to a raised hand.
            let long_guide = smoothstep(0.32 * hs, 0.43 * hs, length_acc * inv_w);
            let reach_w = long_guide + (1.0 - long_guide) * rear_guide;
            long_w = reach_w * smootherstep(0.065 * hs, 0.28 * hs, -rel.z);
            tether = root_posed.extend(r_rest);
            hair_axis = spine_acc * inv_w;
            let v = p_skel - root_posed;
            let len = v.length();
            let excess = soft_contact_ramp(len - (1.18 - 0.145 * reach_w) * r_rest, (0.015 * r_rest).max(1e-4));
            p_skel -= v * (excess * (0.65 * flex_w * (1.0 - reach_w) + reach_w) * cross_ramp / len.max(1e-4));
        }
    }

    // 3-pass smooth-union anatomical body & world obstacle collision guard (identical to `object.wgsl`).
    // Rear locks can slide tangentially, while locks in front of the chest
    // receive a coherent outward contour push and natural breast glide.
    let push_w = smootherstep(rel_start + 0.006, rel_end * 0.78, s_away) * strength;
    let col_w = smootherstep(rel_start + 0.006, rel_end * 0.68, s_away) * smoothstep(0.0, 0.12, strength);
    let rest_pose = Vec4::from_array(palette[h_base + 62][2]);
    let support_clearance = |rest_gap: f32, load: f32, thickness: f32| load * (0.24 * (rest_gap + 0.065)).clamp(0.002, thickness);
    if col_w > 1e-4 {
        let m26 = Mat4::from_cols_array_2d(&palette[h_base + 26]);
        let m32 = Mat4::from_cols_array_2d(&palette[h_base + 32]);
        let m33 = Mat4::from_cols_array_2d(&palette[h_base + 33]);
        let prone_w = m33.y_axis.truncate().length();
        let support3 = Vec4::from_array(palette[h_base + 62][3]);
        let use_body_map = support3.w > 0.5 && body_map.is_some();
        let live_spine = use_body_map.then(|| LiveSpine::from_packed(palette[h_base + 25], palette[h_base + 26], palette[h_base + 27]));
        let forward = support3.truncate();
        let chest_fwd = if forward.length_squared() > 0.5 { forward } else { Vec3::X };
        let front = ChestSurface::from_palette(palette[h_base + 63], palette[h_base + 64], chest_fwd);
        let rear_rest = 1.0 - smootherstep(-0.025 * hs, 0.025 * hs, rel.x);
        let head_front = smootherstep(0.003 * hs, 0.045 * hs, rel.x);
        let fallback_origin = if use_body_map {
            Vec4::from_array(palette[h_base + 25][2]).truncate()
        } else {
            Vec4::from_array(palette[h_base + 25][3]).truncate()
        };
        let chest_origin = front.map_or(fallback_origin, |s| s.origin);
        // A long lock may cross the centre even when its resting position
        // clears the neck. Turn inward travel into a slide before individual
        // vertices can pick opposite sides of the torso. Release at the sides.
        if let Some(surface) = front
            && rear_guide > 0.0
        {
            let left = Vec4::from_array(palette[h_base + 63][3]).truncate();
            let up = chest_fwd.cross(left);
            let neck = Vec4::from_array(palette[h_base + 25][if use_body_map { 3 } else { 0 }]).truncate();
            let hip = if use_body_map {
                Vec4::from_array(palette[h_base + 25][0]).truncate()
            } else {
                // The capsule endpoint is the centre of its round cap.
                // Release past the cap itself, as with the fitted spine.
                let capsule = &palette[h_base + 31];
                let a = Vec4::from_array(capsule[0]).truncate();
                let b = Vec4::from_array(capsule[1]);
                let axis = b.truncate() - a;
                b.truncate() + axis * (b.w / axis.length().max(1e-4))
            };
            let down = (neck - p_skel).dot(up);
            let axis = hip - chest_origin;
            let depth = axis.length().max(0.10 * hs);
            let along = axis / depth;
            let lower = (p_skel - chest_origin).dot(along);
            let turn = smoothstep(-0.06 * hs, 0.12 * hs, lower);
            let normal = chest_fwd.lerp(along.cross(left), turn).normalize_or(chest_fwd);
            let origin = chest_origin + along * lower.clamp(0.0, depth);
            let axis_point = tether.truncate() + hair_axis * tether.w;
            // An outlying strip should not be pulled back by a central
            // guide after it has already cleared the shoulder.
            let coherence = if h0.w_axis.z > 0.5 {
                1.0
            } else {
                0.60 * (1.0 - smoothstep(0.15 * hs, 0.30 * hs, rel.y.abs()))
            };
            let lateral = (p_skel.lerp(axis_point, coherence) - origin).dot(left);
            let span = lateral.abs() / surface.radii[0].y.max(0.10 * hs);
            let lean = prone_w.max(-h_posed.z_axis.truncate().dot(chest_fwd));
            let head_turn = smoothstep(-0.12 * hs, -0.05 * hs, (hair_rest - chest_origin).dot(chest_fwd)) * smoothstep(0.04, 0.32, lean);
            // A hanging end can stop advancing along the spine. Let its
            // material length carry it around the rim without releasing
            // any rows that still lie over the middle of the torso.
            let reach = tether.w - (tether.truncate() - chest_origin).dot(up);
            let overhang = lower.max(reach.min(lower + 0.085 * hs)) - depth;
            let guard = head_turn.max(long_w) * (1.0 - smoothstep(0.01 * hs, 0.30 * hs, overhang));
            let weight = col_w
                * guard
                * smoothstep(0.0, 0.65, rear_guide)
                * smoothstep(0.050 * hs, 0.135 * hs, -rel.z)
                * smoothstep(-0.095 * hs, 0.015 * hs, down)
                * (1.0 - smoothstep(0.78, 1.94, span));
            let shift = soft_contact_ramp((p_skel - origin).dot(normal) + 0.070 * hs, 0.020 * hs);
            if weight * shift > 0.0 {
                let drop = soft_contact_ramp(down, 0.018 * hs);
                let slide = (drop * drop + shift * shift).sqrt() - drop;
                p_skel -= (normal * shift + normal.cross(left) * slide) * weight;
            }
        }
        let p_before_col = p_skel;
        let push_cap = |p: Vec3, a: Vec3, ra: f32, b: Vec3, rb: f32| -> Vec3 {
            if ra <= 1e-4 && rb <= 1e-4 {
                return Vec3::ZERO;
            }
            let ab = b - a;
            let ab2 = ab.length_squared();
            let t = if ab2 > 1e-8 { ((p - a).dot(ab) / ab2).clamp(0.0, 1.0) } else { 0.0 };
            let q = a + ab * t;
            let r = ra + (rb - ra) * t;
            let diff = p - q;
            let d = diff.length();
            let pen = soft_contact_ramp(r - d, 0.006);
            if pen > 1e-5 {
                (diff / d.max(1e-4)) * (pen * smoothstep(0.06 * r, 0.62 * r, d))
            } else {
                Vec3::ZERO
            }
        };
        let push_torso_cap = |p: Vec3,
                              a: Vec3,
                              ra: f32,
                              b: Vec3,
                              rb: f32,
                              chest_fwd: Vec3,
                              escape_dir: Vec3,
                              anti_tunnel: f32,
                              front_lock: f32,
                              back_lock: f32|
         -> Vec3 {
            if ra <= 1e-4 && rb <= 1e-4 {
                return Vec3::ZERO;
            }
            let ab = b - a;
            let ab2 = ab.length_squared();
            let t = if ab2 > 1e-8 { ((p - a).dot(ab) / ab2).clamp(0.0, 1.0) } else { 0.0 };
            let q = a + ab * t;
            let r = ra + (rb - ra) * t;
            let diff = p - q;
            let d = diff.length();
            let n_rad = diff / d.max(1e-4);
            let load = rest_pose.w * smoothstep(-0.25, 0.45, n_rad.dot(rest_pose.truncate()));
            let clearance = support_clearance(p_before_col.distance(q) - r, load, 0.011);
            let pen = soft_contact_ramp(r + clearance - d, 0.008);
            if pen <= 1e-5 {
                return Vec3::ZERO;
            }
            let center_fade = smoothstep(0.06 * r, 0.62 * r, d);
            let eff_fade = center_fade + (1.0 - center_fade) * (0.85 * front_lock.max(back_lock));
            let push = pen * eff_fade;
            let fwd_n = n_rad.dot(chest_fwd);
            let direction = if front_lock > 1e-4 && fwd_n < 0.0 {
                (n_rad + chest_fwd * (-fwd_n * 1.80 * front_lock)).normalize_or(chest_fwd)
            } else if back_lock > 1e-4 && fwd_n > 0.0 {
                (n_rad - chest_fwd * (fwd_n * 1.65 * back_lock) + escape_dir * (0.45 * back_lock * fwd_n)).normalize_or(-chest_fwd)
            } else {
                let tilt = anti_tunnel * smootherstep(-0.10, 0.65, fwd_n);
                let slide = escape_dir - n_rad * escape_dir.dot(n_rad);
                n_rad + slide * (0.72 * tilt)
            };
            let anchor = front_lock - back_lock;
            let dx = diff.dot(chest_fwd);
            let transverse2 = (d * d - dx * dx).max(0.0);
            let core = super::hair_chest::hair_core_weight(anchor, dx, transverse2.sqrt(), r.max(1e-4), r + clearance - d);
            let sag = 0.5 * transverse2 / r.max(0.04);
            let signed_depth = r + clearance - sag - anchor.signum() * dx;
            (direction * push).lerp(chest_fwd * (anchor.signum() * signed_depth.max(0.0)), core)
        };
        let push_front_cap = |p: Vec3, a: Vec3, ra: f32, b: Vec3, rb: f32, forward: Vec3, allow_front: f32| {
            let radial = push_cap(p, a, ra, b, rb);
            if rb <= 1e-4 {
                return radial;
            }
            let front_weight = smoothstep(0.015, 0.060, (p_before_col - a).dot(forward)) * allow_front;
            if front_weight <= 1e-4 {
                return radial;
            }
            let delta = p - b;
            let depth = delta.dot(forward);
            let side = (delta - forward * depth).length() / rb;
            let patch_weight = 1.0 - smoothstep(0.68, 0.95, side);
            let surface = rb * (1.0 - side * side).max(0.0).sqrt();
            let outward = soft_contact_ramp(surface - depth, 0.007).min(0.095);
            radial.lerp(forward * outward, patch_weight * front_weight)
        };
        let push_obs = |p: Vec3, pt: Vec3, sr: f32, n: Vec3, ext: f32| -> Vec3 {
            if ext <= 1e-4 {
                return Vec3::ZERO;
            }
            if sr > 1e-4 {
                let c = pt - n * sr;
                let diff = p - c;
                let d = diff.length();
                let outward = diff / d.max(1e-4);
                let load = rest_pose.w * smoothstep(0.55, 0.90, outward.dot(rest_pose.truncate()));
                let clearance = support_clearance(p_before_col.distance(c) - sr, load, 0.017);
                let pen = soft_contact_ramp(sr + 0.003 + clearance - d, 0.006);
                if pen > 1e-5 {
                    return (diff / d.max(1e-4)) * pen;
                }
            } else {
                let delta = p - pt;
                let sd = delta.dot(n);
                let load = rest_pose.w * smoothstep(0.55, 0.90, n.dot(rest_pose.truncate()));
                let back = -0.045 - 0.045 * load;
                if sd > back {
                    let tang2 = (delta - n * sd).length_squared();
                    if ext >= 90.0 || tang2 <= (ext + 0.05) * (ext + 0.05) {
                        let depth_w = smoothstep(back, back + 0.017, sd);
                        let lim = ext + 0.05;
                        let edge_w = if ext >= 90.0 {
                            1.0
                        } else {
                            1.0 - smoothstep(lim - 0.020, lim, tang2.sqrt())
                        };
                        let clearance = support_clearance((p_before_col - pt).dot(n), load, 0.017);
                        let pen = soft_contact_ramp(0.003 + clearance - sd, 0.006).min(0.055) * depth_w * edge_w;
                        if pen > 1e-5 {
                            return n * pen;
                        }
                    }
                }
            }
            Vec3::ZERO
        };
        let front_rest_raw = if (p_orig - chest_origin).dot(chest_fwd) > (hair_rest - chest_origin).dot(chest_fwd) {
            p_orig
        } else {
            hair_rest
        };
        let front_rest = front_rest_raw.lerp(chest_origin - chest_fwd * 0.15, rear_rest);
        let front_lock = front.map_or(if use_body_map { head_front } else { 0.0 }, |surface| {
            surface.front_lock(p_before_col, front_rest, head_front)
        });
        let front_side_pre = front.map_or(0.0, |surface| {
            surface.side_with_rest(p_before_col, p_before_col, front_rest, head_front)
        });
        let chest_left_raw = if let Some(sp) = live_spine {
            sp.left[2]
        } else {
            let sh_diff = m26.y_axis.truncate() - m26.w_axis.truncate();
            if m26.y_axis.w > 1e-4 && m26.w_axis.w > 1e-4 && sh_diff.length_squared() > 1e-4 {
                sh_diff.normalize()
            } else {
                Vec3::Y
            }
        };
        let chest_left = (chest_left_raw - chest_fwd * chest_left_raw.dot(chest_fwd)).normalize_or(Vec3::Y);
        let lat_w = if h0.w_axis.z > 0.5 {
            h0.z_axis.w.clamp(-1.0, 1.0)
        } else {
            (rel.y / (0.045 * hs)).clamp(-1.0, 1.0)
        };
        let escape_dir = (chest_left * (0.82 * lat_w) - chest_fwd * (0.58 + 0.42 * (1.0 - lat_w.abs()))).normalize_or(-chest_fwd);
        let torso_front = (p_before_col - chest_origin).dot(chest_fwd);
        let mut rear_hold = 0.0;
        let mut back_lock = rear_rest * (1.0 - smoothstep(0.065, 0.125, torso_front));
        let rear_pose = 1.0 - smoothstep(0.015, 0.085, torso_front);
        let anti_tunnel = prone_w * rear_rest * rear_pose;
        if let Some(surface) = front {
            let chest_rel = p_before_col - chest_origin;
            let half_width = surface.radii[0].y.max(0.08);
            let along = chest_rel.dot(chest_fwd.cross(chest_left)) / surface.radii[0].z.max(0.12);
            let over = 1.0 - smoothstep(0.44, 1.36, chest_rel.dot(chest_left).abs() / half_width);
            // Below the ribs the back has already been routed around the
            // bent spine. A second push along the chest normal lifts the
            // middle of a falling lock by up to the entire collision budget.
            let chest_only = 1.0 - rear_guide * smoothstep(0.35, 1.0, -along);
            let vertical = smoothstep(-2.6, -1.4, along) * (1.0 - smoothstep(0.80, 1.40, along)) * chest_only;
            rear_hold = rear_guide * smoothstep(0.0, 0.050, (chest_origin - hair_rest).dot(chest_fwd)) * over * vertical;
            back_lock += (rear_rest - back_lock) * rear_hold;
            let held_front = head_front * smoothstep(0.015, 0.075, (hair_rest - chest_origin).dot(chest_fwd));
            let side = front_lock.max(held_front) - back_lock;
            let block = smoothstep(0.40, 0.90, side.abs()) * over * vertical * col_w * long_w;
            let into = soft_contact_ramp(0.045 - side.signum() * torso_front, 0.045);
            let rest = if side > 0.0 { front_rest_raw } else { hair_rest };
            let inward = side.signum() * (rest - p_before_col).dot(chest_fwd);
            p_skel += chest_fwd * (side.signum() * block * into.min(inward.max(0.0)));
        }
        let cap_scale = push_w.max(col_w);
        let ci_start = if use_body_map { 3usize } else { 0usize };
        let rear = HairLayers(std::array::from_fn(|i| palette[h_base + 63][i][3] as u32));
        let follow = smoothstep(0.025 * hs, 0.135 * hs, s_away);
        let rear_pad = rear.back_padding(rel, hs, rear_guide) * follow * back_lock;
        let collar_start = p_skel;
        let (shoulder, confidence) = body_map
            .zip(live_spine)
            .map_or((Vec3::ZERO, 0.0), |(map, sp)| map.collar_contact(&sp, None, p_skel, 0.002));
        for _ in 0..3 {
            let mut push = Vec3::ZERO;
            let mut max_pen = 0.0f32;
            let torso_point = p_skel + chest_fwd * rear_pad;
            if let (Some(map), Some(sp)) = (body_map, live_spine) {
                let bm = map.push(
                    &sp,
                    torso_point,
                    p_before_col,
                    chest_fwd,
                    escape_dir,
                    anti_tunnel,
                    front_lock,
                    back_lock,
                    rest_pose,
                    BodyContact::CARD,
                );
                let axial = bm.dot(chest_fwd);
                let amount = axial / bm.length().max(1e-5);
                let bm = bm.lerp(
                    chest_fwd * (axial / (amount * amount).max(0.45)),
                    0.58 * front_side_pre * smoothstep(0.15, 1.0, amount),
                );
                let spent = (p_skel - collar_start).dot(shoulder) / shoulder.length_squared().max(1e-10);
                let bm = bm.lerp(shoulder * (1.0 - spent).clamp(0.0, 1.0), confidence);
                push += bm;
                max_pen = max_pen.max(bm.length());
            }
            for ci in ci_start..7usize {
                let m = Mat4::from_cols_array_2d(&palette[h_base + 25 + ci]);
                let c0 = if ci <= 2 || ci == 6 {
                    push_torso_cap(
                        torso_point,
                        m.x_axis.truncate(),
                        m.x_axis.w,
                        m.y_axis.truncate(),
                        m.y_axis.w,
                        chest_fwd,
                        escape_dir,
                        anti_tunnel,
                        if ci == 0 { 0.0 } else { front_lock },
                        back_lock,
                    )
                } else if ci == 3 {
                    push_front_cap(
                        p_skel,
                        m.x_axis.truncate(),
                        m.x_axis.w,
                        m.y_axis.truncate(),
                        m.y_axis.w,
                        chest_fwd,
                        1.0 - back_lock,
                    ) * (1.0 - front_side_pre)
                } else {
                    push_cap(p_skel, m.x_axis.truncate(), m.x_axis.w, m.y_axis.truncate(), m.y_axis.w)
                };
                push += c0;
                max_pen = max_pen.max(c0.length());
                let c1 = if ci <= 2 {
                    push_torso_cap(
                        torso_point,
                        m.z_axis.truncate(),
                        m.z_axis.w,
                        m.w_axis.truncate(),
                        m.w_axis.w,
                        chest_fwd,
                        escape_dir,
                        anti_tunnel,
                        front_lock,
                        back_lock,
                    )
                } else if ci == 3 {
                    push_front_cap(
                        p_skel,
                        m.z_axis.truncate(),
                        m.z_axis.w,
                        m.w_axis.truncate(),
                        m.w_axis.w,
                        chest_fwd,
                        1.0 - back_lock,
                    ) * (1.0 - front_side_pre)
                } else {
                    push_cap(p_skel, m.z_axis.truncate(), m.z_axis.w, m.w_axis.truncate(), m.w_axis.w)
                };
                push += c1;
                max_pen = max_pen.max(c1.length());
            }
            let o0 = push_obs(p_skel, m32.x_axis.truncate(), m32.x_axis.w, m32.y_axis.truncate(), m32.y_axis.w);
            push += o0;
            max_pen = max_pen.max(o0.length());
            let o1 = push_obs(p_skel, m32.z_axis.truncate(), m32.z_axis.w, m32.w_axis.truncate(), m32.w_axis.w);
            push += o1;
            max_pen = max_pen.max(o1.length());
            let o2 = push_obs(p_skel, m33.z_axis.truncate(), m33.z_axis.w, m33.w_axis.truncate(), m33.w_axis.w);
            push += o2;
            max_pen = max_pen.max(o2.length());
            if m33.y_axis.w > 0.5 {
                let fn_v = m33.x_axis.truncate();
                let clearance = support_clearance(p_before_col.dot(fn_v) - m33.x_axis.w, rest_pose.w, 0.017);
                let fp = fn_v * soft_contact_ramp(m33.x_axis.w + clearance - p_skel.dot(fn_v), 0.006);
                push += fp;
                max_pen = max_pen.max(fp.length());
            }
            let sum_len = push.length();
            if sum_len <= 1e-5 {
                break;
            }
            let target_len = sum_len.min(max_pen * 1.15);
            p_skel += (push * ((target_len / sum_len) * 0.85)).clamp_length_max(0.16 * cap_scale);
            p_skel = hair_slide_ref(p_skel, push / sum_len, tether, hair_axis, long_w);
        }
        p_skel = p_before_col + (p_skel - p_before_col).clamp_length_max(0.24 * cap_scale);
        if let Some(surface) = front {
            let before_front = p_before_col.lerp(p_skel, rear_hold);
            let front_side = surface.side_with_rest(p_skel, before_front, front_rest, head_front);
            let layers = HairLayers(std::array::from_fn(|i| palette[h_base + 64][i][3] as u32));
            let pad = chest_fwd * (layers.padding(rel, hs, long_w) * head_front);
            let correction = surface.push(p_skel - pad, front_side, col_w);
            p_skel += correction;
            if correction.length_squared() > 1e-8 {
                let slid = hair_slide_ref(p_skel, chest_fwd, tether, hair_axis, long_w * 0.38);
                if slid.distance_squared(p_skel) > 1e-8 {
                    let residual = surface.push(slid - pad, front_side, col_w);
                    p_skel = slid + chest_fwd * (residual.dot(chest_fwd) - 0.0015).clamp(0.0, 1.30 * slid.distance(p_skel));
                }
            }
        }
    }

    (p_skel, release_w)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;

    fn default_base(rig: &Rig) -> SkeletonBase {
        SkeletonBase {
            local_pos: rig.local_pos.clone(),
            scale: rig.scale.clone(),
        }
    }

    fn make_ponytail_and_bangs_skin(rig: &Rig, base: &SkeletonBase) -> (SkinInfo, Vec<JointBounds>) {
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let head = *rig.names.get("mHead").unwrap();
        let head_p = neutral[head].w_axis.truncate();
        let specs: &[(&str, Vec3, Vec3)] = &[
            // Scalp + hair-tie + bangs on mHead
            (
                "mHead",
                head_p + Vec3::new(-0.14, -0.10, -0.14),
                head_p + Vec3::new(0.14, 0.10, 0.18),
            ),
            // Upper ponytail on mNeck
            (
                "mNeck",
                head_p + Vec3::new(-0.22, -0.08, -0.22),
                head_p + Vec3::new(-0.08, 0.08, 0.05),
            ),
            // Mid/lower ponytail weighted to mChest & mTorso!
            (
                "mChest",
                head_p + Vec3::new(-0.24, -0.10, -0.48),
                head_p + Vec3::new(-0.10, 0.10, -0.14),
            ),
            (
                "mTorso",
                head_p + Vec3::new(-0.24, -0.09, -0.60),
                head_p + Vec3::new(-0.12, 0.09, -0.35),
            ),
        ];
        let mut joint_names = Vec::new();
        let mut inverse_bind = Vec::new();
        let mut bounds = Vec::new();
        for (i, &(name, bmin, bmax)) in specs.iter().enumerate() {
            let j = *rig.names.get(name).unwrap();
            joint_names.push(name.to_string());
            inverse_bind.push(neutral[j].inverse());
            bounds.push(JointBounds {
                joint: i as u8,
                min: bmin,
                max: bmax,
            });
        }
        (
            SkinInfo {
                joint_names,
                inverse_bind,
                ..Default::default()
            },
            bounds,
        )
    }

    #[test]
    fn hair_classifier_requires_a_named_attachment_even_with_a_flowing_rig() {
        use crate::world::objects::is_hair_attachment_name;
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let (skin, bounds) = make_ponytail_and_bangs_skin(rig, &default_base(rig));
        for (name, enabled) in [
            ("", false),
            ("Angel Wings", false),
            ("Bento Wings", false),
            ("Durable Jacket", false),
            ("Monsoon Coat", false),
            ("Twig Crown", false),
            ("Wiggle Ears", false),
            ("Round Specs", false),
            ("Choker Collar", false),
            ("WINGS-ER0511", true),
            ("WINGS_TZ0912", true),
            ("Magika - Willow", true),
            ("Wasabi // Poppy", true),
            ("[kuni] Mia", true),
            ("[monso] Sora", true),
            ("Dura-U104", true),
            ("Sintiklia - Aria", true),
            ("Exile::Runaway", true),
            ("FAGA - Luna", true),
            ("Elikatira - Nova", true),
            ("Bangs", true),
            ("Side Bangs", true),
            ("High Ponytail", true),
            ("Long Wig", true),
            ("[tRuTh] Poet - fitted", true),
            ("STEALTHIC / Muse", true),
            ("dOuX - Fox", true),
            ("DOUX - HAIR", true),
            ("LongHairstyle", true),
        ] {
            let named = is_hair_attachment_name(name);
            assert_eq!(named, enabled, "name={name:?}");
            assert_eq!(
                classify_hair_attachment(named, false, Some(&skin), Some(&bounds), false),
                if enabled { HairKind::Rigged } else { HairKind::None }
            );
            assert_eq!(
                classify_hair_attachment(named, false, None, None, true),
                if enabled { HairKind::UnriggedSkull } else { HairKind::None }
            );
        }
        assert_eq!(
            classify_hair_attachment(true, true, Some(&skin), Some(&bounds), true),
            HairKind::None
        );
        assert_eq!(classify_hair_attachment(true, false, None, None, false), HairKind::None);
        let long = SkinInfo {
            joint_names: vec!["mHead".into(), "BUTT".into(), "mHipLeft".into()],
            ..Default::default()
        };
        assert_eq!(classify_hair_attachment(true, false, Some(&long), None, false), HairKind::Rigged);
        assert_eq!(classify_hair_attachment(false, false, Some(&long), None, false), HairKind::None);
        let ears = SkinInfo {
            joint_names: vec!["mHead".into(), "mFaceEar1Left".into()],
            inverse_bind: vec![Mat4::IDENTITY; 2],
            ..Default::default()
        };
        assert_eq!(classify_hair_attachment(true, false, Some(&ears), None, true), HairKind::None);
    }

    #[test]
    fn hair_physics_accepts_mixed_weighted_rigs_and_head_mounted_trunk_rigs() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let hrig = HairRig::new(rig).unwrap();
        let base = default_base(rig);
        let (mut skin, mut bounds) = make_ponytail_and_bangs_skin(rig, &base);
        bounds.push(JointBounds {
            joint: skin.joint_names.len() as u8,
            min: Vec3::splat(-10.0),
            max: Vec3::splat(10.0),
        });
        skin.joint_names.push("mFaceEar1Left".into());
        skin.inverse_bind.push(Mat4::IDENTITY);
        let kind = classify_hair_attachment(true, false, Some(&skin), Some(&bounds), false);
        assert_eq!(kind, HairKind::Rigged);
        let geom = HairGeometry::measure(
            &hrig,
            rig,
            &base,
            std::iter::once(HairMeshInput {
                kind,
                skin: Some(&skin),
                joint_bounds: Some(&bounds),
                pick_faces: None,
                hidden_faces: 0,
                unrigged_to_head: None,
            }),
        );
        assert!(geom.has_any(), "a long mixed-weight mesh must produce active strands");

        let trunk_bounds = bounds
            .iter()
            .copied()
            .filter(|b| is_hair_trunk_bone(&skin.joint_names[b.joint as usize]))
            .collect::<Vec<_>>();
        assert!(!trunk_bounds.is_empty());
        assert_eq!(
            classify_hair_attachment(true, false, Some(&skin), Some(&trunk_bounds), true),
            HairKind::Rigged
        );
        assert_eq!(
            classify_hair_attachment(true, false, Some(&skin), Some(&trunk_bounds), false),
            HairKind::None
        );
        assert_eq!(
            classify_hair_attachment(false, false, Some(&skin), Some(&bounds), true),
            HairKind::None
        );
    }

    #[test]
    fn cheek_length_fringe_releases_on_both_sides_while_the_temple_stays_pinned() {
        let center = Vec3::new(0.010, 0.0, 0.055);
        let radii = Vec3::new(0.118, 0.108, 0.148);
        for side in [-1.0f32, 1.0] {
            let away = |x: f32, y: f32, z: f32| scalp_away_distance(Vec3::new(x, side * y, z), center, radii);
            assert!(away(0.04, 0.098, 0.065) < HAIR_RELEASE_START_M * 0.6);
            let cheek = away(0.065, 0.123, 0.004);
            let tip = away(0.074, 0.129, -0.012);
            assert!(cheek > 0.10 && tip > cheek, "cheek {cheek}, tip {tip}");
            assert!(smootherstep(HAIR_RELEASE_START_M, HAIR_RELEASE_END_M, tip) > 0.85);
        }
    }

    #[test]
    fn hidden_style_does_not_lengthen_hair_or_activate_the_opposite_side() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let hrig = HairRig::new(rig).unwrap();
        let base = default_base(rig);
        let card = |x: f32, length: f32| {
            let points = (0..24).map(|i| [x, 0.04, -length * i as f32 / 23.0]).collect();
            Some(PickFace::new(points, vec![], vec![]))
        };
        let faces = [card(-0.16, 0.58), None, card(0.12, 0.19)];
        assert!(!all_hair_hidden(&[], u64::MAX));
        assert!(!all_hair_hidden(&faces, 1));
        assert!(all_hair_hidden(&faces, 5));
        let fit = |hidden_faces| {
            HairGeometry::measure(
                &hrig,
                rig,
                &base,
                std::iter::once(HairMeshInput {
                    kind: HairKind::UnriggedSkull,
                    skin: None,
                    joint_bounds: None,
                    pick_faces: Some(&faces),
                    hidden_faces,
                    unrigged_to_head: Some(Mat4::IDENTITY),
                }),
            )
        };
        let front = fit(1);
        let back = fit(4);
        assert!(front.has_any() && back.has_any());
        assert!(back.max_length > front.max_length + 0.2);
        assert_eq!(front.rear_layers.0, [0; 3]);
        assert_eq!(back.front_layers.0, [0; 3]);
        assert_ne!(back.rear_layers.0, [0; 3]);
    }

    #[test]
    fn a_pair_of_short_fringe_cards_gets_guides_without_a_ponytail() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let hrig = HairRig::new(rig).unwrap();
        let base = default_base(rig);
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let (center, radii) = skull_shell_in_head(&hrig, &neutral);
        let mut points = Vec::new();
        for side in [-1.0f32, 1.0] {
            for k in 0..12 {
                let t = k as f32 / 11.0;
                let rel = Vec3::new(0.030 + 0.025 * t, side * (0.098 + 0.025 * t), 0.045 - 0.096 * t);
                points.push((center + rel * (radii.x / 0.118)).to_array());
            }
        }
        let faces = [Some(PickFace::new(points, vec![], vec![]))];
        let geom = HairGeometry::measure(
            &hrig,
            rig,
            &base,
            std::iter::once(HairMeshInput {
                kind: HairKind::UnriggedSkull,
                skin: None,
                joint_bounds: None,
                pick_faces: Some(&faces),
                hidden_faces: 0,
                unrigged_to_head: Some(Mat4::IDENTITY),
            }),
        );
        assert_eq!(geom.active_mask, (1 << 3) | (1 << 4));
        assert!(geom.strands[3].root_h.z > center.z && geom.strands[4].root_h.z > center.z);
    }

    #[test]
    fn long_hair_keeps_the_authored_fit_without_the_butt_spring() {
        use crate::scene::{anim::PALETTE_JOINTS, body_physics, skin_binds};

        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let hrig = HairRig::new(rig).unwrap();
        let butt = rig.names["BUTT"];
        let mut base = default_base(rig);
        base.scale[butt] *= 1.25;
        let rest = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let (skin, bounds) = make_ponytail_and_bangs_skin(rig, &base);
        let geom = HairGeometry::measure(
            &hrig,
            rig,
            &base,
            std::iter::once(HairMeshInput {
                kind: HairKind::Rigged,
                skin: Some(&skin),
                joint_bounds: Some(&bounds),
                pick_faces: None,
                hidden_faces: 0,
                unrigged_to_head: None,
            }),
        );

        // The head and hips have different poses. The original BUTT inverse
        // bind still matters, especially on a tip with no other influences.
        let mut rot = rig.local_rot.clone();
        rot[hrig.pelvis] = Quat::from_rotation_z(0.34);
        rot[hrig.head] = Quat::from_rotation_y(-0.21);
        let posed = rig.world_with(&rot, Vec3::new(0.01, -0.03, 0.02), &base.local_pos, &base.scale);
        let mut original: Vec<_> = posed.iter().map(Mat4::to_cols_array_2d).collect();
        original.resize(PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());
        skin_binds::save_pelvic_pose(rig, &mut original);
        let world = Mat4::from_translation(Vec3::Z);
        let pose = HairPose::from_palette(&hrig, world, &original, Some(0.0));
        let mut hair = HairPhysics::default();
        hair.substep(&geom, &pose, &HairContacts::default(), 1.0 / 120.0);
        let joints = [butt, rig.names["PELVIS"], hrig.head, hrig.pelvis];
        let inv = joints.map(|j| rest[j].inverse());
        let tip = rest[hrig.head].transform_point3(Vec3::new(-0.24, 0.04, -0.84));
        let sample = |palette: &[_], w| eval_hair_rigged_vertex_ref(palette, joints, inv, w, tip).0;
        for strength in [0.0, 0.45, 1.0] {
            let mut still = original.clone();
            let mut moving = original.clone();
            body_physics::apply(rig, &[(butt, Vec3::new(0.02, -0.045, 0.065))], &mut moving);
            let live = moving[butt];
            for pal in [&mut still, &mut moving] {
                hair.write_hair_deform(&hrig, None, rig, &base, &geom, world, 1.0, strength, pal);
            }
            assert_eq!(moving[butt], live);
            assert_eq!(moving[AVATAR_HAIR_PHYSICS as usize][3][3] == AVATAR_HAIR_MARK, strength > 0.0);
            for weights in [[1.0, 0.0, 0.0, 0.0], [0.18, 0.67, 0.1, 0.05], [0.0, 0.5, 0.5, 0.0]] {
                let p = sample(&moving, weights);
                assert!(
                    p.distance(sample(&still, weights)) < 1e-5,
                    "strength {strength}, weights {weights:?}"
                );
                if strength == 0.0 {
                    assert!(p.distance(sample(&original, weights)) < 1e-5);
                }
            }
            // Clearing Enhanced mode restores the ordinary skinning path.
            HairPhysics::clear_palette(&mut moving);
            let only_butt = [1.0, 0.0, 0.0, 0.0];
            assert!(sample(&moving, only_butt).distance(sample(&original, only_butt)) > 0.04);
        }
    }

    #[test]
    fn distance_weight_transfer_locks_scalp_and_strips_body_weights_down_ponytail() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let hrig = HairRig::new(rig).expect("hair rig");
        let base = default_base(rig);
        let (hair_skin, hair_bounds) = make_ponytail_and_bangs_skin(rig, &base);
        let geom = HairGeometry::measure(
            &hrig,
            rig,
            &base,
            std::iter::once(HairMeshInput {
                kind: HairKind::Rigged,
                skin: Some(&hair_skin),
                joint_bounds: Some(&hair_bounds),
                pick_faces: None,
                hidden_faces: 0,
                unrigged_to_head: None,
            }),
        );
        assert!(geom.has_any(), "ponytail + bangs must activate hair geometry");
        assert!(geom.strands[0].active && geom.strands[0].total_length > 0.45);

        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let head = hrig.head;
        let chest = hrig.body_bones[1].unwrap();
        let torso = hrig.body_bones[2].unwrap();
        let head_rest = neutral[head];

        // Turn head 55 degrees left while chest/torso stay facing straight ahead!
        let mut rots = rig.local_rot.clone();
        rots[head] = Quat::from_rotation_z(55.0_f32.to_radians());
        let mut pal: Vec<[[f32; 4]; 4]> = rig
            .world_with(&rots, Vec3::ZERO, &base.local_pos, &base.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect();
        pal.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());

        let skel_to_world = Mat4::from_translation(Vec3::new(0.0, 0.0, 1.05));
        let pose = HairPose::from_palette(&hrig, skel_to_world, &pal, Some(0.0));
        let mut phys = HairPhysics::default();
        let contacts = HairContacts::default();
        // Run just 1 substep at rest to initialize with zero displacement so we test pure weight transfer!
        phys.substep(&geom, &pose, &contacts, 1.0 / 120.0);
        phys.write_hair_deform(&hrig, None, rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal);

        let inv_binds = [
            neutral[head].inverse(),
            neutral[chest].inverse(),
            neutral[torso].inverse(),
            Mat4::IDENTITY,
        ];
        let joints = [head, chest, torso, 0];

        // 1. Scalp vertex right on top of the cranium: 100% locked (`release_w == 0.0`).
        let scalp_vp = head_rest.transform_point3(geom.skull_center_h + Vec3::new(0.0, 0.0, geom.skull_radii.z * 0.95));
        let (p_scalp, rel_scalp) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [1.0, 0.0, 0.0, 0.0], scalp_vp);
        let expected_scalp = Mat4::from_cols_array_2d(&pal[head]).transform_point3(neutral[head].inverse().transform_point3(scalp_vp));
        assert!(rel_scalp < 1e-4, "scalp must have zero release weight: {rel_scalp}");
        assert!(p_scalp.distance(expected_scalp) < 1e-4, "scalp must stay locked to head");

        // 2. Lower ponytail vertex originally weighted 100% to `mChest + mTorso`:
        //    must have `release_w == 1.0` (ZERO body weights!) and follow the turned head!
        let tip_vp = head_rest.transform_point3(Vec3::new(-0.18, 0.0, -0.42));
        let (p_tip, rel_tip) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [0.0, 0.6, 0.4, 0.0], tip_vp);
        let p_chest_glued = (Mat4::from_cols_array_2d(&pal[chest]) * inv_binds[1]).transform_point3(tip_vp) * 0.6
            + (Mat4::from_cols_array_2d(&pal[torso]) * inv_binds[2]).transform_point3(tip_vp) * 0.4;
        let p_head_turned = (Mat4::from_cols_array_2d(&pal[head]) * inv_binds[0]).transform_point3(tip_vp);
        assert!(
            rel_tip > 0.99,
            "lower ponytail must transfer completely off body weights: {rel_tip}"
        );
        assert!(
            p_tip.distance(p_head_turned) < p_tip.distance(p_chest_glued) * 0.35,
            "lower ponytail must break free of chest/torso weights and follow head physics: p_tip={p_tip:?}, head={p_head_turned:?}, chest={p_chest_glued:?}"
        );
    }

    #[test]
    fn hair_physics_long_hair_trails_forward_travel_and_settles_on_stop() {
        let mut geometry = HairGeometry {
            active_mask: 1,
            max_length: 0.60,
            ..Default::default()
        };
        geometry.strands[0] = build_strand_geom(0, Vec3::new(-0.12, 0.0, 0.10), Vec3::new(-0.23, 0.0, -1.0), 0.60);
        let mut simulation = HairPhysics::default();
        let mut pose = HairPose {
            valid: true,
            ..Default::default()
        };
        let free = HairContacts::default();
        let h = 1.0 / 120.0;
        let tip_offset = |sim: &HairPhysics, p: &HairPose| sim.sim_probes().tips[0][HAIR_LINKS - 1].unwrap() - p.skel_pos;
        for _ in 0..180 {
            simulation.substep(&geometry, &pose, &free, h);
        }
        let rest = tip_offset(&simulation, &pose);
        for _ in 0..240 {
            pose.skel_pos.x += 1.7 * h;
            simulation.substep(&geometry, &pose, &free, h);
        }
        let trail = rest.x - tip_offset(&simulation, &pose).x;
        assert!(
            (0.025..0.17).contains(&trail),
            "steady backward trail {trail:.3} m at walking speed"
        );
        for _ in 0..140 {
            simulation.substep(&geometry, &pose, &free, h);
        }
        assert!(tip_offset(&simulation, &pose).distance(rest) < 0.006);
    }

    #[test]
    fn hair_physics_repeated_walking_reversals_remain_bounded_and_settle() {
        let mut geometry = HairGeometry {
            active_mask: 1,
            max_length: 0.55,
            ..Default::default()
        };
        let strand = build_strand_geom(0, Vec3::new(-0.11, 0.0, 0.12), Vec3::new(-0.20, 0.0, -1.0), 0.55);
        geometry.strands[0] = strand;
        let mut physics = HairPhysics::default();
        let base = HairPose {
            valid: true,
            skel_pos: Vec3::Z * 1.5,
            ..Default::default()
        };
        let contacts = HairContacts::default();
        let dt = 1.0 / 120.0;
        for _ in 0..120 {
            physics.substep(&geometry, &base, &contacts, dt);
        }
        let rest = physics.sim_probes().tips[0][HAIR_LINKS - 1].unwrap() - base.skel_pos;
        let mut peak = 0.0f32;
        for frame in 0..480 {
            let t = frame as f32 * dt;
            let gait = (TAU * 1.5 * t).sin();
            let turn = (TAU * 1.1 * t).sin();
            let pose = HairPose {
                skel_pos: base.skel_pos + Vec3::Y * (0.085 * turn),
                head_rot: Quat::from_rotation_z(0.63 * turn) * Quat::from_rotation_x(0.09 * gait),
                thigh_fwd: [0.45 * gait, -0.45 * gait],
                ..base
            };
            physics.substep(&geometry, &pose, &contacts, dt);
            let tip = physics.sim_probes().tips[0][HAIR_LINKS - 1].unwrap() - pose.skel_pos;
            peak = peak.max((tip.y - rest.y).abs());
        }
        assert!((0.012..=0.205).contains(&peak), "peak side excursion {peak:.3} m on a 55 cm lock");
        for _ in 0..160 {
            physics.substep(&geometry, &base, &contacts, dt);
        }
        let settled = physics.sim_probes().tips[0][HAIR_LINKS - 1].unwrap() - base.skel_pos;
        assert!(settled.distance(rest) < 0.008, "settling drift {:.3} m", settled.distance(rest));
    }

    #[test]
    fn hair_swings_with_inertia_collides_with_hand_and_world_and_stays_calm_under_pinch() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let hrig = HairRig::new(rig).expect("hair rig");
        let base = default_base(rig);
        let (hair_skin, hair_bounds) = make_ponytail_and_bangs_skin(rig, &base);
        let geom = HairGeometry::measure(
            &hrig,
            rig,
            &base,
            std::iter::once(HairMeshInput {
                kind: HairKind::Rigged,
                skin: Some(&hair_skin),
                joint_bounds: Some(&hair_bounds),
                pick_faces: None,
                hidden_faces: 0,
                unrigged_to_head: None,
            }),
        );
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let head = hrig.head;
        let h = 1.0 / 120.0;

        // 1. Head turn inertia: quick yaw turn swings the ponytail smoothly.
        let mut phys = HairPhysics::default();
        let contacts = HairContacts::default();
        let mut peak_swing_deg = 0.0f32;
        let mut peak_bend_difference = 0.0f32;
        for k in 0..120 {
            let t = k as f32 * h;
            let yaw = if t < 0.35 { 0.85 * smoothstep(0.0, 0.35, t) } else { 0.85 };
            let mut rots = rig.local_rot.clone();
            rots[head] = Quat::from_rotation_z(yaw);
            let pal: Vec<[[f32; 4]; 4]> = rig
                .world_with(&rots, Vec3::ZERO, &base.local_pos, &base.scale)
                .into_iter()
                .map(|m| m.to_cols_array_2d())
                .collect();
            let pose = HairPose::from_palette(&hrig, Mat4::from_translation(Vec3::new(0.0, 0.0, 1.05)), &pal, Some(0.0));
            phys.substep(&geom, &pose, &contacts, h);
            let d = phys.strands[0].interpolated_deltas(1.0, 1.0);
            peak_bend_difference = peak_bend_difference.max(d[3].angle_between(Quat::from_scaled_axis(phys.card_bends[0][3].angle)));
            peak_swing_deg = peak_swing_deg.max(d[2].to_axis_angle().1.to_degrees() + d[3].to_axis_angle().1.to_degrees());
        }
        assert!(
            peak_swing_deg > 6.0,
            "ponytail must visibly swing on head turn: {peak_swing_deg:.1} deg"
        );

        assert!(
            peak_bend_difference > 0.04,
            "card tips should follow a turn at different rates: {peak_bend_difference} radians"
        );

        // 2. Extreme opposing vice-grip pinch on the ponytail must stay completely calm!
        let pal_base: Vec<[[f32; 4]; 4]> = neutral.iter().map(|m| m.to_cols_array_2d()).collect();
        let skel_to_world = Mat4::from_translation(Vec3::new(0.0, 0.0, 1.05));
        let pose = HairPose::from_palette(&hrig, skel_to_world, &pal_base, Some(0.0));
        let pony_mid_w = skel_to_world.transform_point3(
            neutral[head].transform_point3(geom.strands[0].root_h + geom.strands[0].hang_h * (geom.strands[0].total_length * 0.55)),
        );
        let mut pinch_contacts = HairContacts::default();
        pinch_contacts.surfaces[0] = AppendageSurface {
            point: pony_mid_w + Vec3::new(-0.01, 0.0, 0.0),
            normal: Vec3::X,
            velocity: Vec3::ZERO,
            shape_radius: 0.0,
            patch_extent: 1.0,
            active: true,
        };
        pinch_contacts.surfaces[1] = AppendageSurface {
            point: pony_mid_w + Vec3::new(0.01, 0.0, 0.0),
            normal: Vec3::NEG_X,
            velocity: Vec3::ZERO,
            shape_radius: 0.0,
            patch_extent: 1.0,
            active: true,
        };
        let mut pinch_phys = HairPhysics::default();
        let mut prev_d = [Quat::IDENTITY; HAIR_LINKS];
        let mut late_max = 0.0f32;
        for k in 0..240 {
            pinch_phys.substep(&geom, &pose, &pinch_contacts, h);
            let d = pinch_phys.strands[0].interpolated_deltas(1.0, 1.0);
            if k > 150 {
                for i in 0..HAIR_LINKS {
                    late_max = late_max.max(prev_d[i].angle_between(d[i]).to_degrees());
                }
            }
            prev_d = d;
        }
        assert!(
            late_max < 0.25,
            "hair under extreme opposing pinch must stay calm via velvet brake: {late_max:.3} deg/step"
        );
    }

    #[test]
    fn hand_near_face_and_world_wall_push_hair_vertices_cleanly_while_leaning_drapes_with_gravity() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let hrig = HairRig::new(rig).expect("hair rig");
        let base = default_base(rig);
        let (hair_skin, hair_bounds) = make_ponytail_and_bangs_skin(rig, &base);
        let geom = HairGeometry::measure(
            &hrig,
            rig,
            &base,
            std::iter::once(HairMeshInput {
                kind: HairKind::Rigged,
                skin: Some(&hair_skin),
                joint_bounds: Some(&hair_bounds),
                pick_faces: None,
                hidden_faces: 0,
                unrigged_to_head: None,
            }),
        );
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let head = hrig.head;
        let chest = hrig.body_bones[1].unwrap();
        let skel_to_world = Mat4::from_translation(Vec3::new(0.0, 0.0, 1.05));
        let h = 1.0 / 120.0;

        // 1. Hand raised next to the front-left strand + solid wall behind the ponytail.
        let mut pal: Vec<[[f32; 4]; 4]> = neutral.iter().map(|m| m.to_cols_array_2d()).collect();
        pal.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());
        let bang_vp = neutral[head].transform_point3(Vec3::new(0.09, 0.09, -0.14));
        let tip_vp = neutral[head].transform_point3(Vec3::new(-0.18, 0.0, -0.42));

        // Position left elbow/wrist so the left hand capsule passes right through `bang_vp`.
        if let (Some(el), Some(wr)) = (hrig.elbow_l, hrig.wrist_l) {
            pal[el] = Mat4::from_translation(bang_vp + Vec3::new(0.0, 0.14, -0.10)).to_cols_array_2d();
            pal[wr] = Mat4::from_translation(bang_vp + Vec3::new(-0.02, -0.01, -0.01)).to_cols_array_2d();
        }
        let pose = HairPose::from_palette(&hrig, skel_to_world, &pal, Some(0.0));
        let mut contacts = HairContacts::default();
        // Solid wall pressing forward (+X) against the hanging ponytail.
        contacts.surfaces[0] = AppendageSurface {
            point: skel_to_world.transform_point3(tip_vp + Vec3::new(0.06, 0.0, 0.0)),
            normal: Vec3::X,
            velocity: Vec3::ZERO,
            shape_radius: 0.0,
            patch_extent: 1.5,
            active: true,
        };
        let mut phys = HairPhysics::default();
        for _ in 0..90 {
            phys.substep(&geom, &pose, &contacts, h);
        }
        phys.write_hair_deform(&hrig, None, rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal);

        let inv_binds = [neutral[head].inverse(), neutral[chest].inverse(), Mat4::IDENTITY, Mat4::IDENTITY];
        let joints = [head, chest, 0, 0];
        let (bang_after, _) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [1.0, 0.0, 0.0, 0.0], bang_vp);
        let (tip_after, _) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [0.2, 0.8, 0.0, 0.0], tip_vp);
        assert!(
            bang_after.distance(bang_vp) > 0.015,
            "raised hand next to face must push front hair strand aside: moved {:.3} m",
            bang_after.distance(bang_vp)
        );
        assert!(
            tip_after.x > tip_vp.x + 0.04,
            "solid wall behind back must push ponytail forward: before={:.3}, after={:.3}",
            tip_vp.x,
            tip_after.x
        );

        // 2. Pitching the head forward 50 degrees makes gravity drape the ponytail downward!
        let mut rots = rig.local_rot.clone();
        rots[head] = Quat::from_rotation_y(50.0_f32.to_radians());
        let mut pal_lean: Vec<[[f32; 4]; 4]> = rig
            .world_with(&rots, Vec3::ZERO, &base.local_pos, &base.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect();
        pal_lean.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());
        let pose_lean = HairPose::from_palette(&hrig, skel_to_world, &pal_lean, Some(0.0));
        let mut grav_phys = HairPhysics::default();
        let empty = HairContacts::default();
        for _ in 0..160 {
            grav_phys.substep(&geom, &pose_lean, &empty, h);
        }
        grav_phys.write_hair_deform(&hrig, None, rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal_lean);
        let tip_rigid_lean = (Mat4::from_cols_array_2d(&pal_lean[head]) * inv_binds[0]).transform_point3(tip_vp);
        let (tip_grav_lean, _) = eval_hair_rigged_vertex_ref(&pal_lean, joints, inv_binds, [0.1, 0.9, 0.0, 0.0], tip_vp);
        assert!(
            tip_grav_lean.z < tip_rigid_lean.z - 0.02,
            "leaning head forward must let gravity drape the ponytail lower than rigid head pose: rigid_z={:.3}, grav_z={:.3}",
            tip_rigid_lean.z,
            tip_grav_lean.z
        );
    }

    #[test]
    fn scalp_crown_hairline_and_hairtie_stay_strictly_locked_during_wild_ponytail_swing() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let hrig = HairRig::new(rig).expect("hair rig");
        let base = default_base(rig);
        let (hair_skin, hair_bounds) = make_ponytail_and_bangs_skin(rig, &base);
        let geom = HairGeometry::measure(
            &hrig,
            rig,
            &base,
            std::iter::once(HairMeshInput {
                kind: HairKind::Rigged,
                skin: Some(&hair_skin),
                joint_bounds: Some(&hair_bounds),
                pick_faces: None,
                hidden_faces: 0,
                unrigged_to_head: None,
            }),
        );
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let head = hrig.head;
        let chest = hrig.body_bones[1].unwrap();
        let skel_to_world = Mat4::from_translation(Vec3::new(0.0, 0.0, 1.05));
        let h = 1.0 / 120.0;

        // Whip the head quickly in yaw + pitch so the ponytail swings vigorously!
        let mut phys = HairPhysics::default();
        let contacts = HairContacts::default();
        let mut pal = Vec::new();
        for k in 0..42 {
            let t = k as f32 * h;
            let yaw = 0.95 * smoothstep(0.0, 0.30, t);
            let pitch = 0.35 * (t * 14.0).sin();
            let mut rots = rig.local_rot.clone();
            rots[head] = Quat::from_rotation_z(yaw) * Quat::from_rotation_y(pitch);
            pal = rig
                .world_with(&rots, Vec3::ZERO, &base.local_pos, &base.scale)
                .into_iter()
                .map(|m| m.to_cols_array_2d())
                .collect();
            pal.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());
            let pose = HairPose::from_palette(&hrig, skel_to_world, &pal, Some(0.0));
            phys.substep(&geom, &pose, &contacts, h);
        }
        phys.write_hair_deform(&hrig, None, rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal);

        let inv_binds = [neutral[head].inverse(), neutral[chest].inverse(), Mat4::IDENTITY, Mat4::IDENTITY];
        let joints = [head, chest, 0, 0];
        let head_pal = Mat4::from_cols_array_2d(&pal[head]);

        // Crown, front hairline, and temples (right beside ears!) stay strictly locked (`< 1e-4 m`),
        // while the close-skull high hair-tie peels smoothly off the skull with `< 2 mm` quintic feathering!
        let locked_points_h: &[(&str, Vec3, f32)] = &[
            ("top crown", Vec3::new(0.00, 0.00, 0.19), 1e-4),
            ("front hairline", Vec3::new(0.10, 0.00, 0.11), 1e-4),
            ("left temple/ear-base", Vec3::new(0.00, 0.105, 0.06), 1e-4),
            ("right temple/ear-base", Vec3::new(0.00, -0.105, 0.06), 1e-4),
            ("high ponytail hair-tie", Vec3::new(-0.12, 0.00, 0.13), 0.002),
        ];
        for &(label, p_h, max_drift) in locked_points_h {
            let vp = neutral[head].transform_point3(p_h);
            let expected = head_pal.transform_point3(p_h);
            let (actual, rel_w) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [1.0, 0.0, 0.0, 0.0], vp);
            assert!(
                actual.distance(expected) < max_drift,
                "{label} must remain locked/feather-soft with zero jelly wobble: rel_w={rel_w:.5}, drift={:.5} m",
                actual.distance(expected)
            );
        }

        // Verify C2 smoothness of the deformation delta along a dense 20-sample curve down the
        // entire ponytail (crossing `rel.z = 0`, scalp-exit falloff, and spline knots `d0..d3`):
        // zero jagged kinks!
        let mut delta_pts = Vec::with_capacity(20);
        for k in 0..20 {
            let t = k as f32 / 19.0;
            let arch = smootherstep(0.0, 0.35, t);
            let p_h = Vec3::new(-0.14 - 0.08 * arch, 0.0, 0.12 - 0.62 * t);
            let vp = neutral[head].transform_point3(p_h);
            let rigid_p = head_pal.transform_point3(p_h);
            let (out_p, _) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [1.0 - t, t, 0.0, 0.0], vp);
            delta_pts.push(out_p - rigid_p);
        }
        let mut max_second_diff = (0usize, 0.0f32);
        for (idx, w) in delta_pts.windows(3).enumerate() {
            let d2 = (w[2] - 2.0 * w[1] + w[0]).length();
            if d2 > max_second_diff.1 {
                max_second_diff = (idx + 1, d2);
            }
        }
        assert!(
            max_second_diff.1 < 0.008,
            "ponytail transition from scalp to tips must be C2 smooth with zero jagged kinks: max_d2={:.4} m at k={}, deltas={:?}",
            max_second_diff.1,
            max_second_diff.0,
            &delta_pts[max_second_diff.0.saturating_sub(2)..(max_second_diff.0 + 3).min(delta_pts.len())]
        );

        // Meanwhile, the free lower ponytail tip MUST swing freely with 100% body-weight release!
        let tip_h = Vec3::new(-0.20, 0.0, -0.44);
        let tip_vp = neutral[head].transform_point3(tip_h);
        let tip_rigid = head_pal.transform_point3(tip_h);
        let (tip_actual, tip_rel) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [0.1, 0.9, 0.0, 0.0], tip_vp);
        assert!(tip_rel > 0.99, "lower ponytail tip must have zero body weights: {tip_rel:.3}");
        assert!(
            tip_actual.distance(tip_rigid) > 0.025,
            "lower ponytail tip must swing freely while scalp stays locked: moved {:.3} m",
            tip_actual.distance(tip_rigid)
        );
    }

    #[test]
    fn cards_touching_at_one_root_have_independent_tips() {
        let shared = [0.0, 0.0, 0.0];
        let face = |x| {
            Some(PickFace::new(
                vec![shared, [x, 0.0, -0.3], [x + 0.01, 0.0, -0.3]],
                vec![],
                vec![0, 1, 2],
            ))
        };
        let responses = hair_card_responses(&[face(0.1), face(-0.1)]);
        assert_eq!(responses[0][0], responses[1][0]);
        assert_ne!(responses[0][2], responses[1][2]);
    }

    #[test]
    fn softer_bends_trail_a_turn_flex_further_under_load_and_settle() {
        let mut soft = CardBend::default();
        let bend = Quat::from_rotation_y(0.5);
        let dt = 1.0 / 120.0;
        for _ in 0..4 {
            soft.step(bend, 1.0, 0.55, dt);
        }
        assert!(soft.angle.y > 0.0 && soft.angle.y < 0.25);
        for _ in 0..180 {
            soft.step(bend, 1.0, 0.55, dt);
        }
        assert!((soft.angle.y - 0.66).abs() < 0.001);
        soft.step(Quat::IDENTITY, 1.0, 0.55, dt);
        assert!(soft.angle.y > 0.5);
        for _ in 0..240 {
            soft.step(Quat::IDENTITY, 1.0, 0.55, dt);
        }
        assert!(soft.angle.length() < 0.0001);
    }

    #[test]
    fn hair_physics_cards_share_response_across_material_seams() {
        use crate::scene::picking::PickFace;
        let a = [0.10, 0.0, 0.0];
        let b = [0.12, 0.0, 0.0];
        let c = [0.10, 0.0, -0.30];
        let d = [0.12, 0.0, -0.30];
        let other = [[0.15, 0.0, 0.0], [0.17, 0.0, 0.0], [0.15, 0.0, -0.30]];
        let faces = [
            Some(PickFace::new(
                [a, b, c].into_iter().chain(other).collect(),
                vec![],
                vec![0, 1, 2, 3, 4, 5],
            )),
            Some(PickFace::new(vec![c, b, d], vec![], vec![0, 1, 2])),
        ];
        let r = hair_card_responses(&faces);
        assert_eq!(r[0][..3], r[1]);
        assert_eq!(r[0][..3], [r[0][0]; 3]);
        assert_eq!(r[0][3..], [r[0][3]; 3]);
        assert_ne!(r[0][0], r[0][3]);
    }

    #[test]
    fn hair_physics_one_contact_lane_can_catch_without_dragging_its_neighbor() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let hrig = HairRig::new(rig).unwrap();
        let base = default_base(rig);
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let mut pal: Vec<_> = neutral.iter().map(Mat4::to_cols_array_2d).collect();
        pal.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());
        let mut geom = HairGeometry {
            active_mask: 1,
            max_length: 0.43,
            ..Default::default()
        };
        geom.strands[0] = build_strand_geom(0, Vec3::new(-0.11, 0.0, 0.09), Vec3::NEG_Z, 0.43);
        geom.strands[0].contact_span = 0.075;
        let pose = HairPose::from_palette(&hrig, Mat4::IDENTITY, &pal, None);
        let dt = 1.0 / 120.0;
        let free = HairContacts::default();
        let mut a = HairPhysics::default();
        for _ in 0..120 {
            a.substep(&geom, &pose, &free, dt);
        }
        let tip = a.sim_probes().contact_tips[0][0][1].unwrap();
        let outward = Vec3::Y;
        let mut touches = free;
        touches.surfaces[0] = AppendageSurface {
            point: tip + outward * 0.014,
            normal: outward,
            shape_radius: 0.022,
            patch_extent: 0.06,
            active: true,
            ..Default::default()
        };
        let mut b = a.clone();
        for _ in 0..90 {
            a.substep(&geom, &pose, &free, dt);
            b.substep(&geom, &pose, &touches, dt);
        }
        let free_tips = a.sim_probes();
        let touched_tips = b.sim_probes();
        let tip_delta = |side: usize| {
            touched_tips.contact_tips[0][side][1]
                .unwrap()
                .distance(free_tips.contact_tips[0][side][1].unwrap())
        };
        assert!(tip_delta(0) > 0.005, "near lock deflection was {} m", tip_delta(0));
        assert!(tip_delta(1) < 1e-5, "free lock deflection was {} m", tip_delta(1));
        let endpoints = b.contact_lanes[0][0].sim_tips();
        for k in 1..HAIR_LINKS {
            assert!((endpoints[k].unwrap().distance(endpoints[k - 1].unwrap()) - geom.strands[0].chain.link_lens[k]).abs() < 1e-4);
        }
        b.write_hair_deform(&hrig, None, rig, &base, &geom, Mat4::IDENTITY, 1.0, 1.0, &mut pal);
        let offset = AVATAR_HAIR_PHYSICS as usize;
        assert_eq!(pal[offset + 61][0][3], geom.strands[0].contact_span);
        assert!(pal[offset + 43].iter().all(|node| node[3] == 0.0));
    }

    #[test]
    fn hair_physics_guide_closes_to_body_in_millimeters() {
        let tuning = hair_strand_tuning(0.45, 0);
        let radius = tuning[2].link_radius;
        let surface = AppendageSurface {
            point: Vec3::ZERO,
            normal: Vec3::Z,
            patch_extent: 1.0,
            active: true,
            ..Default::default()
        };
        let solve = |z| {
            let pivot = Vec3::new(0.0, 0.0, z);
            let tip = pivot + Vec3::X * 0.08;
            resolve_chain_collisions(
                2,
                pivot,
                tip,
                tip,
                Vec3::ZERO,
                radius,
                0.08,
                Vec3::X,
                Vec3::Y,
                Vec3::Y,
                &[surface],
                &[],
                None,
                0.0,
                None,
                None,
                None,
                None,
                HAIR_CONTACT_MARGIN,
            )
        };
        assert!(radius + HAIR_CONTACT_MARGIN < 0.012);
        assert_eq!(solve(0.012).pos.z, 0.012);
        assert!(solve(-0.002).pos.z > -0.002);
    }

    // Isolate the rendered mesh from the chain solver. A rigid head and one
    // vertical guide let us measure both the final reach and local card strain.
    fn straight_hair_palette(x: f32) -> Vec<[[f32; 4]; 4]> {
        let h = AVATAR_HAIR_PHYSICS as usize;
        let mut pal = vec![[[0.0; 4]; 4]; crate::scene::anim::PALETTE_JOINTS];
        for idx in [0, h + 1, h + 2] {
            pal[idx] = Mat4::IDENTITY.to_cols_array_2d();
        }
        pal[h][0] = [0.0, 0.0, 0.0, 0.118];
        pal[h][1] = [0.108, 0.148, HAIR_RELEASE_START_M, HAIR_RELEASE_END_M];
        pal[h][2][0] = 1.0;
        pal[h][3][3] = AVATAR_HAIR_MARK;
        for (i, knot) in pal[h + 13].iter_mut().enumerate() {
            knot[3] = 0.15 * (i + 1) as f32;
        }
        pal[h + 14][0] = [0.0, 0.0, -1.0, 2.5];
        pal[h + 14][1] = [x, 0.0, 0.0, 0.60];
        pal[h + 14][3][3] = 1.0;
        pal[h + 62][3][0] = 1.0;
        pal
    }

    fn hair_point(pal: &[[[f32; 4]; 4]], map: Option<&BodySurfaceMap>, point: Vec3) -> Vec3 {
        eval_hair_rigged_vertex_with_body_map_ref(pal, map, [0; 4], [Mat4::IDENTITY; 4], [1.0, 0.0, 0.0, 0.0], point).0
    }

    // A rigid swing preserves guide length. Rows offset from that guide
    // should not pile up where short fringe transitions to long hair.
    fn back_swing_palette(degrees: f32) -> Vec<[[f32; 4]; 4]> {
        let h = AVATAR_HAIR_PHYSICS as usize;
        let mut pal = straight_hair_palette(-0.104);
        pal[h][0] = [0.01, 0.0, 0.0553, 0.118];
        pal[h + 14][0] = [-0.955, 0.0, -0.296, 2.8];
        pal[h + 14][1] = [-0.104, 0.0, 0.04, 0.66];
        let angle = degrees.to_radians();
        pal[h + 14][2][1] = angle;
        pal[h + 14][3][1] = angle;
        for (knot, t) in pal[h + 13].iter_mut().zip([0.21, 0.45, 0.72, 1.0]) {
            let d = 0.66 * t;
            *knot = [-d * angle.sin(), 0.0, d * (1.0 - angle.cos()), d];
        }
        pal
    }

    #[test]
    fn hair_strain_swinging_back_rows_keep_their_spacing_through_the_fringe_transition() {
        let root = Vec3::new(-0.104, 0.0, 0.04);
        for degrees in [9.0, 18.0, 32.0] {
            let pal = back_swing_palette(degrees);
            for x in [-0.135, -0.16, -0.19] {
                for y in [-0.04, 0.0, 0.04] {
                    let point = |row: i32| hair_point(&pal, None, Vec3::new(x, y, -0.001 * row as f32));
                    let mut prev = point(150);
                    for row in 151..=400 {
                        let p = point(row);
                        let gap = p.distance(prev);
                        assert!(
                            (0.00090..0.00110).contains(&gap) && prev.z - p.z > 0.00075,
                            "swing {degrees}, row {row}: {prev:?} -> {p:?}, gap {gap}"
                        );
                        prev = p;
                    }
                    assert!(point(550).distance(root) <= 1.036 * Vec3::new(x, y, -0.55).distance(root));
                }
            }
        }
    }

    #[test]
    fn front_rows_stay_ordered_when_a_long_lock_swings_forward() {
        let h = AVATAR_HAIR_PHYSICS as usize;
        for angle in [9.0, 18.0, 32.0] {
            let mut pal = back_swing_palette(-angle);
            pal[h + 14][0] = [0.94, 0.0, -0.341, 2.8];
            pal[h + 14][1] = [0.095, 0.0, 0.055, 0.66];
            for x in [0.135, 0.16, 0.19] {
                for y in [-0.08, 0.0, 0.08] {
                    let at = |i: i32| hair_point(&pal, None, Vec3::new(x, y, -0.001 * i as f32));
                    let mut before = at(150);
                    for row in 151..=400 {
                        let p = at(row);
                        assert!(
                            (0.0009..0.0011).contains(&p.distance(before)) && before.z - p.z > 0.0007,
                            "swing {angle}, row {row}: {before:?} -> {p:?}"
                        );
                        before = p;
                    }
                    // Retain a real swing even when the lock is well clear of the body.
                    assert!(at(400).x > x + 0.045);
                }
            }
        }
    }

    #[test]
    fn separate_front_sheets_share_contact_but_retain_depth() {
        let h = AVATAR_HAIR_PHYSICS as usize;
        let mut samples = LayerSamples([[[0; 64]; 2]; 6]);
        for row in 0..6 {
            let z = -0.15 - 0.10 * row as f32;
            for (x, y) in [(0.10, -0.08), (0.12, 0.08)] {
                for dx in [0.0, 0.012, 0.020, 0.032] {
                    samples.add(Vec3::new(x + dx, y, z));
                }
                samples.add(Vec3::new(-0.11, y, z));
            }
        }
        let layers = samples.finish();
        let mut pal = straight_hair_palette(0.11);
        let chest = ChestSurface {
            center: [
                Vec3::new(0.0, 0.0, -0.31),
                Vec3::new(0.08, 0.08, -0.36),
                Vec3::new(0.08, -0.08, -0.36),
            ],
            radii: [
                Vec3::new(0.095, 0.15, 0.19),
                Vec3::new(0.10, 0.074, 0.081),
                Vec3::new(0.10, 0.074, 0.081),
            ],
            origin: Vec3::new(0.0, 0.0, -0.31),
            rotation: Quat::IDENTITY,
        };
        pal[h + 63..h + 65].copy_from_slice(&chest.palette());
        for (i, word) in layers.0.into_iter().enumerate() {
            pal[h + 64][i][3] = word as f32;
        }
        for (x, y) in [(0.10, -0.08), (0.12, 0.08)] {
            let guide = Vec3::new(x - 0.025, y, -0.36);
            assert!((layers.guide_offset(guide, 1.0) - 0.025).abs() < 1e-5);
            let at = |dx| hair_point(&pal, None, Vec3::new(x + dx, y, -0.36));
            let inner = at(0.0);
            assert!((0.180..0.184).contains(&inner.x), "inner layer {inner:?}");
            assert!(at(0.012).x > inner.x + 0.003 && at(0.020).x > at(0.012).x);
            assert!((0.012..0.023).contains(&(at(0.032).x - inner.x)));
            let free = Vec3::new(0.24, y, -0.36);
            assert!(hair_point(&pal, None, free).distance(free) < 1e-5);
        }
    }

    #[test]
    fn hair_contact_keeps_inner_sheets_ordered_and_releases_below_the_collar() {
        let mut samples = LayerSamples([[[0; 64]; 2]; 6]);
        for row in 0..6 {
            for x in [0.10, 0.11, 0.12, 0.13] {
                samples.add(Vec3::new(x, 0.07, -0.15 - 0.10 * row as f32));
            }
        }
        let layers = samples.finish();
        for scale in [0.75, 1.0, 1.4] {
            let pad = |x: f32, z, w| layers.padding(Vec3::new(x, 0.07, z) * scale, scale, w) / scale;
            let back = |x: f32| layers.back_padding(Vec3::new(-x, 0.07, -0.30) * scale, scale, 1.0) / scale;
            let behind = [0.090, 0.095, 0.100, 0.105, 0.110].map(back);
            assert!(behind.windows(2).all(|pair| pair[1] > pair[0] + 0.0004), "{behind:?}");
            assert!(behind[2] < 0.004);
            let collar = [0.10, 0.11, 0.12, 0.13].map(|x| pad(x, -0.19, 0.5));
            assert!(
                collar.windows(2).all(|pair| (0.004..0.009).contains(&(pair[1] - pair[0]))),
                "{collar:?}"
            );
            assert!(collar[0] < 0.004);
            assert_eq!(pad(0.12, -0.19, 0.0), 0.0);
            assert_eq!(pad(0.10, -0.36, 1.0), 0.0);
            let tip = 0.56 * 0.018 / (1.0 + (0.018f32 / 0.048).powi(2)).sqrt();
            assert!((pad(0.12, -0.36, 1.0) - tip).abs() < 1e-6);
            let mut previous = 0.0;
            for mm in 60..=370 {
                let drop = mm as f32 * 0.001;
                let current = pad(0.13, -drop, smootherstep(0.065, 0.28, drop));
                assert!((current - previous).abs() < 0.001, "step at {mm} mm");
                previous = current;
            }
        }
    }

    #[test]
    fn rear_cards_keep_their_swing_and_side_lag_without_crossing_through_the_lock() {
        let mut center = Mat4::from_cols_array_2d(&[[0.056, 0.113, 0.006, 0.40]; 4]);
        let mut spread = Mat4::from_cols_array_2d(&[[0.033, -0.031, 0.012, 0.0]; 4]);
        let axes = [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::Z];
        let mean = center + spread * 0.5;
        let before = spread;
        limit_rear_lag(&mut center, &mut spread, axes, 1.0);
        for (i, normal) in axes.into_iter().enumerate() {
            let lag = spread.col(i).truncate();
            assert!(lag.dot(normal).abs() < 0.0041);
            assert!((lag - before.col(i).truncate()).cross(normal).length() < 1e-6);
            assert!((center.col(i) + 0.5 * spread.col(i)).abs_diff_eq(mean.col(i), 1e-6));
            assert_eq!(center.col(i).w, 0.40);
            assert_eq!(spread.col(i).w, 0.0);
        }
        let original = center;
        let mut slight = before * 0.03;
        limit_rear_lag(&mut center, &mut slight, axes, 1.0);
        assert_eq!(slight, before * 0.03);
        assert_eq!(center, original);
    }

    #[test]
    fn rear_layers_share_the_back_contact_without_losing_their_order() {
        use super::super::hair_chest::{BODY_MAP_ANGLES, BODY_MAP_SLICES};
        let h = AVATAR_HAIR_PHYSICS as usize;
        let mut layers = LayerSamples([[[0; 64]; 2]; 6]);
        // Separate flat cards, with no within-card width, on both sides.
        for row in 0..6 {
            for y in [-0.06, 0.06] {
                for depth in [0.08, 0.09, 0.10, 0.11] {
                    layers.add(Vec3::new(depth, y, -0.15 - 0.10 * row as f32));
                }
            }
        }
        let layers = layers.finish();
        let spine = LiveSpine {
            pts: std::array::from_fn(|i| Vec3::Z * (i as f32 * 0.20 - 0.80)),
            fwd: [Vec3::X; 4],
            left: [Vec3::Y; 4],
            knots: [0.25, 0.50, 0.75],
            spine_len: 0.80,
            max_r: 0.135,
        };
        let map = BodySurfaceMap {
            collar: Box::default(),
            radii: [[0.135; BODY_MAP_ANGLES]; BODY_MAP_SLICES],
            centers: [[0.0; 2]; BODY_MAP_SLICES],
            slice_max_r: [0.135; BODY_MAP_SLICES],
            knots: spine.knots,
            spine_len: spine.spine_len,
            max_r: spine.max_r,
        };

        for surface in [None, Some(&map)] {
            let mut pal = straight_hair_palette(-0.08);
            if surface.is_some() {
                pal[h + 25..h + 28].copy_from_slice(&spine.palette());
                pal[h + 62][3][3] = 1.0;
            } else {
                pal[h + 25][0] = [0.0, 0.0, -0.10, 0.135];
                pal[h + 25][1] = [0.0, 0.0, -0.70, 0.135];
            }
            for (row, word) in layers.0.into_iter().enumerate() {
                pal[h + 63][row][3] = word as f32;
            }
            for z in [-0.25, -0.36, -0.48, -0.58] {
                let at = |depth: f32| -hair_point(&pal, surface, Vec3::new(-depth, 0.0, z)).x;
                let depths = [0.08, 0.09, 0.10, 0.11].map(at);
                assert!((0.133..0.142).contains(&depths[0]), "inside gap {depths:?}");
                assert!(
                    depths.windows(2).all(|pair| (0.003..0.011).contains(&(pair[1] - pair[0]))),
                    "layers {depths:?}"
                );
                assert!(depths[3] - depths[0] > 0.014, "compressed stack {depths:?}");
                assert!((at(0.23) - 0.23).abs() < 1e-5, "free hair should not be inflated");
            }
        }
    }

    #[test]
    fn rear_layer_profile_fades_at_sparse_rows_and_does_not_pin_free_swing() {
        let h = AVATAR_HAIR_PHYSICS as usize;
        let mut samples = LayerSamples([[[0; 64]; 2]; 6]);
        for depth in [0.104, 0.115, 0.145, 0.160] {
            samples.add(Vec3::new(depth, 0.06, -0.35));
        }
        let layers = samples.finish();
        let pad = |z| layers.back_padding(Vec3::new(-0.15, 0.06, z), 1.0, 1.0);
        assert_eq!(pad(-0.1), 0.0);
        assert!(pad(-0.35) > 0.02 && pad(-0.35) < 0.04);
        assert!((pad(-0.30) - 0.5 * pad(-0.35)).abs() < 1e-6);
        let mut pal = back_swing_palette(32.0);
        let p = Vec3::new(-0.15, 0.06, -0.35);
        let free = hair_point(&pal, None, p);
        for (row, word) in layers.0.into_iter().enumerate() {
            pal[h + 63][row][3] = word as f32;
        }
        assert!(p.distance(free) > 0.12);
        assert_eq!(hair_point(&pal, None, p), free);
    }

    #[test]
    fn hair_strain_resting_rows_keep_their_spacing_over_a_curved_back() {
        use super::super::hair_chest::{BODY_MAP_ANGLES, BODY_MAP_SLICES};
        let spine = LiveSpine {
            pts: std::array::from_fn(|i| Vec3::Z * (i as f32 * 0.20 - 0.80)),
            fwd: [Vec3::X; 4],
            left: [Vec3::Y; 4],
            knots: [0.25, 0.50, 0.75],
            spine_len: 0.80,
            max_r: 0.145,
        };
        let profile: [f32; BODY_MAP_SLICES] = std::array::from_fn(|i| {
            let bell = |center: f32, width: f32| (-((i as f32 - center) / width).powi(2)).exp();
            0.107 + 0.037 * bell(18.0, 1.35) - 0.021 * bell(15.0, 1.1)
        });
        let map = BodySurfaceMap {
            collar: Box::default(),
            radii: profile.map(|radius| [radius; BODY_MAP_ANGLES]),
            centers: [[0.0; 2]; BODY_MAP_SLICES],
            slice_max_r: profile,
            knots: spine.knots,
            spine_len: spine.spine_len,
            max_r: spine.max_r,
        };
        let h = AVATAR_HAIR_PHYSICS as usize;
        for x in [-0.05, -0.07, -0.09, -0.11] {
            let mut pal = straight_hair_palette(x);
            pal[h + 25..h + 28].copy_from_slice(&spine.palette());
            pal[h + 62][3][3] = 1.0;
            for y in [-0.04, 0.0, 0.04] {
                let point = |i: i32| hair_point(&pal, Some(&map), Vec3::new(x, y, -0.001 * i as f32));
                let mut prev = point(200);
                for i in 201..=520 {
                    let p = point(i);
                    assert!(prev.z - p.z > 0.00078 && prev.distance(p) < 0.0017, "row {i}: {prev:?} -> {p:?}");
                    prev = p;
                }
                let r = point(510).truncate().length();
                if x >= -0.09 {
                    assert!((0.107..0.111).contains(&r), "gap on the flat section: {r}");
                }
            }
        }
    }

    fn straight_torso() -> (LiveSpine, BodySurfaceMap, ChestSurface) {
        use super::super::hair_chest::{BODY_MAP_ANGLES, BODY_MAP_SLICES};
        let spine = LiveSpine {
            pts: std::array::from_fn(|i| Vec3::Z * (i as f32 * 0.20 - 0.80)),
            fwd: [Vec3::X; 4],
            left: [Vec3::Y; 4],
            knots: [0.25, 0.50, 0.75],
            spine_len: 0.80,
            max_r: 0.10,
        };
        let map = BodySurfaceMap {
            collar: Box::default(),
            radii: [[0.10; BODY_MAP_ANGLES]; BODY_MAP_SLICES],
            centers: [[0.0; 2]; BODY_MAP_SLICES],
            slice_max_r: [0.10; BODY_MAP_SLICES],
            knots: spine.knots,
            spine_len: spine.spine_len,
            max_r: spine.max_r,
        };
        let chest = ChestSurface {
            center: [
                Vec3::new(0.0, 0.0, -0.31),
                Vec3::new(0.08, 0.08, -0.36),
                Vec3::new(0.08, -0.08, -0.36),
            ],
            radii: [
                Vec3::new(0.095, 0.15, 0.19),
                Vec3::new(0.10, 0.074, 0.081),
                Vec3::new(0.10, 0.074, 0.081),
            ],
            origin: Vec3::new(0.0, 0.0, -0.31),
            rotation: Quat::IDENTITY,
        };
        (spine, map, chest)
    }

    #[test]
    fn crouch_keeps_rear_rows_on_the_back_when_the_head_pose_itself_crosses_the_spine() {
        let (spine, map, chest) = straight_torso();
        let h = AVATAR_HAIR_PHYSICS as usize;
        let x = -0.11;
        let mut pal = straight_hair_palette(x);
        pal[h + 25..h + 28].copy_from_slice(&spine.palette());
        pal[h + 62][3][3] = 1.0;
        pal[h + 63..h + 65].copy_from_slice(&chest.palette());

        // The torso frame stays fixed. Looking ahead during the crouch rotates
        // the hanging hair forward relative to that frame, even at zero swing.
        for degrees in [0.0_f32, 15.0, 30.0, 45.0, 55.0] {
            let head = Mat4::from_rotation_y(-degrees.to_radians());
            pal[0] = head.to_cols_array_2d();
            pal[h + 1] = pal[0];
            pal[h + 2] = head.inverse().to_cols_array_2d();
            for y in [-0.035, 0.0, 0.035] {
                let row = |mm: i32| hair_point(&pal, Some(&map), Vec3::new(x, y, -0.001 * mm as f32));
                let mut prev = row(220);
                for mm in 221..=540 {
                    let p = row(mm);
                    assert!(p.x < -0.08 && p.truncate().length() > 0.097, "{degrees} deg, {mm} mm: {p:?}");
                    assert!(
                        prev.z > p.z && p.distance(prev) < 0.002,
                        "{degrees} deg, {mm} mm: {prev:?} -> {p:?}"
                    );
                    prev = p;
                }
            }

            // Both edges of a strip over the shoulder should take the same
            // route, even when the uncorrected tips are far past the spine.
            let inner = hair_point(&pal, Some(&map), Vec3::new(x, 0.11, -0.45));
            let outer = hair_point(&pal, Some(&map), Vec3::new(x, 0.15, -0.45));
            assert!(
                inner.x < 0.0 && outer.x < 0.0 && inner.distance(outer) < 0.055,
                "{degrees} deg: {inner:?} -> {outer:?}"
            );

            // Beyond the shoulder there is a free path to the front.
            let outside = Vec3::new(x, 0.32, -0.45);
            let free = hair_point(&pal, Some(&map), outside);
            assert!(free.distance(head.transform_point3(outside)) < 0.0001, "{degrees} deg: {free:?}");
        }
    }

    #[test]
    fn a_rear_tip_clear_of_the_bent_spine_is_not_lifted_to_chest_height() {
        let (_, _, chest) = straight_torso();
        let h = AVATAR_HAIR_PHYSICS as usize;
        let mut pal = back_swing_palette(-12.0);
        let point = Vec3::new(-0.104, 0.0, -0.62);
        let free = hair_point(&pal, None, point);
        // In the chest frame gravity points along +X. The lower torso
        // bends away, leaving this lock clear of the skin even after it
        // drops past the tangent plane of the upper chest.
        pal[h + 25][0] = [0.0, 0.0, -0.18, 0.0];
        pal[h + 31][1] = [0.33, 0.0, -0.80, 0.0];
        pal[h + 63..h + 65].copy_from_slice(&chest.palette());
        let tip = hair_point(&pal, None, point);
        assert!(free.x > 0.020 && free.z < -0.59);
        assert!(tip.distance(free) < 0.003, "{free:?} lifted to {tip:?}");
    }

    #[test]
    fn long_hair_slides_past_the_waist_without_switching_contact_sides() {
        let (spine, map, chest) = straight_torso();
        let h = AVATAR_HAIR_PHYSICS as usize;
        // With the head aligned to the spine the rest points are well
        // behind the neck. Swing the actual tips across the centre, below
        // the upper chest guard, then return through the same angles.
        let mut last = None::<Vec3>;
        for step in (0..=64).chain((0..64).rev()) {
            let mut pal = back_swing_palette(-0.5 * step as f32);
            pal[h + 25..h + 28].copy_from_slice(&spine.palette());
            pal[h + 62][3][3] = 1.0;
            pal[h + 63..h + 65].copy_from_slice(&chest.palette());
            let at = |y| hair_point(&pal, Some(&map), Vec3::new(-0.104, y, -0.62));
            let tip = at(0.0);
            assert!(tip.x < -0.095 && tip.z < -0.54, "step {step}: {tip:?}");
            let (a, b) = (at(-0.012), at(0.012));
            assert!(a.distance(b) < 0.032, "step {step}: {a:?} to {b:?}");
            if let Some(prev) = last {
                assert!(tip.distance(prev) < 0.010, "step {step}: {prev:?} -> {tip:?}");
            }
            last = Some(tip);
        }
    }

    #[test]
    fn hair_strain_deep_body_crossing_keeps_neighbors_on_the_same_side() {
        let (spine, map, chest) = straight_torso();
        let h = AVATAR_HAIR_PHYSICS as usize;
        for sign in [-1.0, 1.0] {
            let x = 0.11 * sign;
            let mut pal = straight_hair_palette(x);
            pal[h + 25..h + 28].copy_from_slice(&spine.palette());
            pal[h + 62][3][3] = 1.0;
            for i in -8..=8 {
                for knot in &mut pal[h + 13] {
                    knot[0] = -x + i as f32 * 0.002;
                }
                let edge = |y| hair_point(&pal, Some(&map), Vec3::new(x, y, -0.45));
                let (a, b) = (edge(-0.002), edge(0.002));
                assert!(
                    a.distance(b) <= 0.006 && sign * a.x >= 0.10 && sign * b.x >= 0.10,
                    "side {sign}, offset {i}, {a:?} -> {b:?}"
                );
            }
        }

        // A front lock crossing the curved upper and lower rims after
        // a long sweep must also clear the separate fitted chest surface.
        let mut pal = straight_hair_palette(0.11);
        pal[h + 25..h + 28].copy_from_slice(&spine.palette());
        pal[h + 62][3][3] = 1.0;
        pal[h + 63..h + 65].copy_from_slice(&chest.palette());
        // An inward swing can carry the uncorrected tip beyond the
        // spine. Every corrected row should still lie on the back.
        let mut rear = back_swing_palette(-20.0);
        rear[h + 25..h + 28].copy_from_slice(&spine.palette());
        rear[h + 62][3][3] = 1.0;
        rear[h + 63..h + 65].copy_from_slice(&chest.palette());
        for y in [-0.04, 0.0, 0.04] {
            let point = |row: i32| hair_point(&rear, Some(&map), Vec3::new(-0.065, y, -0.001 * row as f32));
            let mut prev = point(310);
            for row in 311..=526 {
                let p = point(row);
                assert!(
                    p.x < -0.08 && p.truncate().length() >= 0.099 && p.distance(prev) < 0.0015 && prev.z - p.z > 0.0007,
                    "inward swing, row {row}: {prev:?} -> {p:?}"
                );
                prev = p;
            }
        }

        for offset in [0.06, 0.11, 0.13, 0.15] {
            for (knot, fraction) in pal[h + 13].iter_mut().zip([0.25, 0.60, 1.0, 1.0]) {
                knot[0] = -offset * fraction;
            }
            // Do not fan consecutive columns apart on the inner chest.
            for z in [-0.31, -0.36, -0.39] {
                let column = |y: i32| hair_point(&pal, Some(&map), Vec3::new(0.11, y as f32 * 0.002, z));
                let mut left = column(-45);
                for y in -44..=45 {
                    let right = column(y);
                    assert!(right.distance(left) < 0.0045, "chest spread {left:?} -> {right:?}");
                    left = right;
                }
            }
            // Keep rows ordered through the lower rim even after a deep
            // front crossing. Clearing a dome alone can hide a folded card.
            for y in [-0.10, -0.08, 0.08, 0.10] {
                let point = |z: i32| hair_point(&pal, Some(&map), Vec3::new(0.11, y, -0.002 * z as f32));
                let mut prev = point(190);
                for row in 191..=240 {
                    let p = point(row);
                    assert!(prev.z - p.z > 0.0012 && prev.distance(p) < 0.0038, "lower rim {prev:?} -> {p:?}");
                    prev = p;
                }
            }
            for j in [1, 2] {
                for z in -41..=41 {
                    for y in [-0.018, 0.0, 0.006, 0.016] {
                        let rest = Vec3::new(0.11, chest.center[j].y + y, -0.36 + z as f32 * 0.002);
                        let point = hair_point(&pal, Some(&map), rest);
                        let normalized = (point - chest.center[j]) / chest.radii[j];
                        assert!(normalized.length() >= 1.0, "rim crossing at {rest:?} -> {point:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn hair_strain_fallback_keeps_thin_cards_outside_while_the_mesh_streams() {
        let h = AVATAR_HAIR_PHYSICS as usize;
        for sign in [-1.0, 1.0] {
            let x = 0.11 * sign;
            let mut pal = straight_hair_palette(x);
            pal[h + 25][2] = [0.0, 0.0, -0.10, 0.10];
            pal[h + 25][3] = [0.0, 0.0, -0.65, 0.10];
            let chest = ChestSurface {
                center: [Vec3::new(0.0, 0.0, -0.31), Vec3::ZERO, Vec3::ZERO],
                radii: [Vec3::new(0.095, 0.15, 0.19), Vec3::ZERO, Vec3::ZERO],
                origin: Vec3::new(0.0, 0.0, -0.31),
                rotation: Quat::IDENTITY,
            };
            pal[h + 63..h + 65].copy_from_slice(&chest.palette());
            for offset in [0.06, 0.09, 0.11, 0.13, 0.15] {
                for knot in &mut pal[h + 13] {
                    knot[0] = -sign * offset;
                }
                let edge = |y| hair_point(&pal, None, Vec3::new(x, y, -0.45));
                let mut prev = edge(-0.10);
                for j in -49..=50 {
                    let point = edge(j as f32 * 0.002);
                    assert!(point.truncate().length() > 0.099, "clipped at {point:?}");
                    assert!(prev.distance(point) < 0.004, "stretched at {prev:?} -> {point:?}");
                    prev = point;
                }
            }
        }
    }

    #[test]
    fn hair_strain_caught_lane_preserves_width_while_its_neighbor_moves() {
        let mut pal = straight_hair_palette(-0.12);
        let h = AVATAR_HAIR_PHYSICS as usize;
        pal[h + 61][0] = [0.0, 1.0, 0.0, 0.035];
        for (i, knot) in pal[h + 44].iter_mut().enumerate() {
            knot[0] = -0.025 * (i + 1) as f32;
        }
        let edge_curve = Mat4::from_cols_array_2d(&pal[h + 44]);
        pal[h + 44] = (edge_curve * contact_lane_gain(edge_curve, Vec3::Y, 0.035)).to_cols_array_2d();
        for z in [-0.30, -0.45, -0.60] {
            let edge = |y| hair_point(&pal, None, Vec3::new(-0.12, y, z));
            let mut worst = 0.0_f32;
            for i in 0..35 {
                let y = i as f32 * 0.001;
                worst = worst.max(edge(y).distance(edge(y + 0.001)) / 0.001);
            }
            assert!(worst < 1.55, "local stretch at {z} m = {worst}x");
            assert!(edge(0.035).x < -0.126 && (edge(-0.035).x + 0.12).abs() < 1e-5);
        }
    }

    #[test]
    fn hair_mid_link_contact_uses_the_pivot_and_blends_with_the_tip() {
        let push = Vec3::X * 0.010;
        let correction = hair_link_contact(Vec3::ZERO, push, 0.095);
        assert!((correction * HAIR_MID_SAMPLE).abs_diff_eq(push, 1e-6));
        let a = hair_link_contact(Vec3::Y * 0.00999, push * HAIR_MID_SAMPLE, 0.095);
        let b = hair_link_contact(Vec3::Y * 0.01001, push * HAIR_MID_SAMPLE, 0.095);
        assert!(a.x > 0.004 && a.y > 0.004 && a.distance(b) < 0.0001);
    }

    #[test]
    fn hair_strain_contact_spends_length_along_the_surface() {
        let mut pal = straight_hair_palette(0.07);
        let h = AVATAR_HAIR_PHYSICS as usize;
        pal[h + 28][0] = [0.0, 0.0, -0.30, 0.09];
        pal[h + 28][1] = [0.12, 0.0, -0.30, 0.095];
        let root = Vec3::X * 0.07;
        let tip = hair_point(&pal, None, root - Vec3::Z * 0.30);
        let gap = tip.distance(Vec3::new(0.12, 0.0, -0.30)) - 0.095;
        assert!(
            gap > -0.001 && tip.x > 0.20 && tip.distance(root) < 0.319,
            "contact {tip:?}, reach {}, gap {gap}",
            tip.distance(root)
        );
        pal[h + 28] = [[0.0; 4]; 4];
        for (i, knot) in pal[h + 13].iter_mut().enumerate() {
            knot[1] = 0.12 * (i + 1) as f32;
        }
        let swung = hair_point(&pal, None, root - Vec3::Z * 0.60);
        assert!(swung.distance(root) < 0.634 && swung.y > 0.35, "swing {swung:?}");
    }

    #[test]
    fn hair_physics_near_a_folded_guide_or_chest_keeps_card_edges_together() {
        let start = AVATAR_HAIR_PHYSICS as usize;
        let mut palette = vec![[[0.0; 4]; 4]; crate::scene::anim::PALETTE_JOINTS];
        for idx in [0, start + 1, start + 2] {
            palette[idx] = Mat4::IDENTITY.to_cols_array_2d();
        }
        palette[start][0] = [0.0, 0.0, 0.0, 0.118];
        palette[start][1] = [0.108, 0.148, 0.008, 0.170];
        palette[start][2][0] = 1.0;
        palette[start][3][3] = AVATAR_HAIR_MARK;
        palette[start + 14][0] = [0.0, 0.0, -1.0, 2.5];
        palette[start + 14][1][3] = 0.40;
        palette[start + 14][3][3] = 1.0;
        let evaluate = |palette: &[[[f32; 4]; 4]], point: Vec3| {
            eval_hair_rigged_vertex_ref(palette, [0; 4], [Mat4::IDENTITY; 4], [1.0, 0.0, 0.0, 0.0], point).0
        };

        for (i, control) in palette[start + 13].iter_mut().enumerate() {
            *control = [0.0, 0.0, 0.40, 0.10 * (i + 1) as f32];
        }
        let near_root_left = evaluate(&palette, Vec3::new(-0.001, 0.0, -0.40));
        let near_root_right = evaluate(&palette, Vec3::new(0.001, 0.0, -0.40));
        assert!(near_root_left.distance(near_root_right) < 0.004);

        for control in &mut palette[start + 13] {
            control[2] = 0.0;
        }
        palette[start + 28][0] = [0.020, 0.0, -0.300, 0.088];
        palette[start + 28][1] = [0.120, 0.0, -0.300, 0.085];
        palette[start + 62][3] = [1.0, 0.0, 0.0, 0.0];
        let front_left = evaluate(&palette, Vec3::new(0.105, -0.004, -0.300));
        let front_right = evaluate(&palette, Vec3::new(0.105, 0.004, -0.300));
        assert!(front_left.x.min(front_right.x) > 0.195);
        assert!((front_left.distance(front_right) - 0.008).abs() < 0.001);

        palette[start + 28] = [[0.0; 4]; 4];
        palette[start + 25][2] = [0.020, 0.0, -0.280, 0.090];
        palette[start + 25][3] = [0.020, 0.0, -0.355, 0.090];
        palette[start + 33][1] = [1.0, 0.0, 0.0, 0.0];
        let leaning_front = evaluate(&palette, Vec3::new(0.075, 0.0, -0.300));
        assert!(leaning_front.x > 0.100, "leaning chest contact must stay outward: {leaning_front}");
    }

    #[test]
    fn precision_body_capsules_block_hair_from_clipping_shoulders_back_and_shaped_breasts() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let hrig = HairRig::new(rig).expect("hair rig");
        let erig = EnhancedRig::new(rig).expect("enhanced rig");
        let mut base = default_base(rig);
        // Simulate a full-bust shaped avatar (`LEFT_PEC` / `RIGHT_PEC` scaled up).
        if let Some(s) = base.scale.get_mut(erig.pec_l) {
            *s = Vec3::splat(0.085);
        }
        if let Some(s) = base.scale.get_mut(erig.pec_r) {
            *s = Vec3::splat(0.085);
        }
        let (hair_skin, hair_bounds) = make_ponytail_and_bangs_skin(rig, &base);
        let geom = HairGeometry::measure(
            &hrig,
            rig,
            &base,
            std::iter::once(HairMeshInput {
                kind: HairKind::Rigged,
                skin: Some(&hair_skin),
                joint_bounds: Some(&hair_bounds),
                pick_faces: None,
                hidden_faces: 0,
                unrigged_to_head: None,
            }),
        );
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let head = hrig.head;
        let chest = hrig.body_bones[1].unwrap();
        let skel_to_world = Mat4::from_translation(Vec3::new(0.0, 0.0, 1.05));

        let mut pal: Vec<[[f32; 4]; 4]> = neutral.iter().map(|m| m.to_cols_array_2d()).collect();
        pal.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());
        let pose = HairPose::from_palette(&hrig, skel_to_world, &pal, Some(0.0));
        let mut phys = HairPhysics::default();
        phys.substep(&geom, &pose, &HairContacts::default(), 1.0 / 120.0);
        phys.write_hair_deform(&hrig, Some(&erig), rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal);

        let caps = build_hair_body_capsules(&hrig, Some(&erig), rig, &base, &geom, &pal);
        let inv_binds = [neutral[head].inverse(), neutral[chest].inverse(), Mat4::IDENTITY, Mat4::IDENTITY];
        let joints = [head, chest, 0, 0];

        // 1. Hair penetrating left trapezius/shoulder ridge (`caps[2]`) -> pushed cleanly outside!
        let (sa, sra, sb, srb) = caps[2].expect("left trapezius capsule");
        let shoulder_mid = sa.lerp(sb, 0.5) + Vec3::new(-0.015, 0.0, 0.015);
        let (shoulder_out, _) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [1.0, 0.0, 0.0, 0.0], shoulder_mid);
        let shoulder_r = 0.5 * (sra + srb);
        let dist_to_seg = |p: Vec3, a: Vec3, b: Vec3| -> f32 {
            let ab = b - a;
            let t = ((p - a).dot(ab) / ab.length_squared().max(1e-8)).clamp(0.0, 1.0);
            p.distance(a + ab * t)
        };
        assert!(
            dist_to_seg(shoulder_out, sa, sb) >= shoulder_r - 0.008,
            "hair must not clip inside left shoulder/trapezius: dist={:.3} m < r={:.3} m",
            dist_to_seg(shoulder_out, sa, sb),
            shoulder_r
        );

        // 2. Hair penetrating wide left upper-back/scapula lobe (`caps[4]`) -> pushed outside!
        let (ba, bra, bb, brb) = caps[4].expect("left scapula/ribcage capsule");
        let back_probe = ba.lerp(bb, 0.35) + Vec3::new(-0.030, 0.015, 0.0);
        let (back_out, _) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [0.2, 0.8, 0.0, 0.0], back_probe);
        let back_r = bra + (brb - bra) * 0.35;
        assert!(
            dist_to_seg(back_out, ba, bb) >= back_r - 0.008,
            "hair must not clip inside wide upper-back/ribcage: dist={:.3} m < r={:.3} m",
            dist_to_seg(back_out, ba, bb),
            back_r
        );

        // 3. Front hair lock penetrating full-bust shaped left breast (`caps[6]`) -> pushed cleanly outside!
        let (pa, pra, pb, prb) = caps[6].expect("left shaped breast capsule");
        let breast_probe = pb + Vec3::new(0.065, 0.0, 0.0); // inside anterior breast dome!
        let (breast_out, _) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [1.0, 0.0, 0.0, 0.0], breast_probe);
        assert!(
            dist_to_seg(breast_out, pa, pb) >= prb.min(pra) - 0.010 && breast_out.x > pb.x + 0.05,
            "front hair lock must drape outside full-bust shaped breast: probe_x={:.3}, after_x={:.3}, dist={:.3} m, r={:.3} m",
            breast_probe.x,
            breast_out.x,
            dist_to_seg(breast_out, pa, pb),
            prb
        );
    }

    #[test]
    fn side_bangs_upper_ponytail_and_always_on_gravity_drape_work_without_floating() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let hrig = HairRig::new(rig).expect("hair rig");
        let base = default_base(rig);
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let head = hrig.head;
        let chest = hrig.body_bones[1].unwrap();
        let (hair_skin, hair_bounds) = make_ponytail_and_bangs_skin(rig, &base);

        // Build a realistic rigged vertex cloud (`pick_faces`):
        // - Scalp cap + high ponytail hair-tie + 60 cm long back ponytail
        // - Two 18 cm long face-framing side bangs on left/right cheeks (`z = +0.02..-0.16`)
        let mut verts = Vec::new();
        for z in [0.20f32, 0.14, 0.08] {
            verts.push(neutral[head].transform_point3(Vec3::new(0.0, 0.0, z)).to_array());
            verts.push(neutral[head].transform_point3(Vec3::new(0.10, 0.0, z * 0.6)).to_array());
            verts.push(neutral[head].transform_point3(Vec3::new(-0.12, 0.0, z * 0.65)).to_array());
        }
        // Long high ponytail from hair tie down to mid-back (`z = +0.12..-0.52`)
        for k in 0..16 {
            let t = k as f32 / 15.0;
            let p_h = Vec3::new(-0.15 - 0.07 * t.min(0.25) * 4.0, 0.0, 0.12 - 0.64 * t);
            verts.push(neutral[head].transform_point3(p_h).to_array());
        }
        // Left & right long side bangs hanging past cheeks down to collar (`z = +0.02..-0.16`)
        for side in [1.0f32, -1.0f32] {
            for k in 0..10 {
                let t = k as f32 / 9.0;
                let p_h = Vec3::new(0.085, side * 0.085, 0.02 - 0.18 * t);
                verts.push(neutral[head].transform_point3(p_h).to_array());
            }
        }
        let n = verts.len();
        let face = PickFace::new(verts, vec![[0.0; 2]; n], vec![0, 1, 2]);
        let faces = [Some(face)];

        let geom = HairGeometry::measure(
            &hrig,
            rig,
            &base,
            std::iter::once(HairMeshInput {
                kind: HairKind::Rigged,
                skin: Some(&hair_skin),
                joint_bounds: Some(&hair_bounds),
                pick_faces: Some(&faces),
                hidden_faces: 0,
                unrigged_to_head: None,
            }),
        );
        // 1. Both long ponytail AND left/right side bangs MUST activate with accurate separate lengths!
        assert!(geom.strands[0].active && geom.strands[0].total_length > 0.50);
        assert!(
            geom.strands[3].active && geom.strands[4].active,
            "long side bangs must activate their own strands: mask={:#08b}",
            geom.active_mask
        );
        assert!(
            geom.strands[3].total_length < 0.30 && geom.strands[4].total_length < 0.30,
            "side-bang length must come from real vertices, not inflated by ponytail AABB: L={:.2}, R={:.2}",
            geom.strands[3].total_length,
            geom.strands[4].total_length
        );

        let skel_to_world = Mat4::from_translation(Vec3::new(0.0, 0.0, 1.05));
        let inv_binds = [neutral[head].inverse(), neutral[chest].inverse(), Mat4::IDENTITY, Mat4::IDENTITY];
        let joints = [head, chest, 0, 0];
        let h = 1.0 / 120.0;

        // 2. Quick yaw head turn MUST visibly swing BOTH the long side bangs AND the upper half of the ponytail!
        let mut phys = HairPhysics::default();
        let contacts = HairContacts::default();
        let mut pal = Vec::new();
        for k in 0..38 {
            let t = k as f32 * h;
            let yaw = 0.90 * smoothstep(0.0, 0.28, t);
            let mut rots = rig.local_rot.clone();
            rots[head] = Quat::from_rotation_z(yaw);
            pal = rig
                .world_with(&rots, Vec3::ZERO, &base.local_pos, &base.scale)
                .into_iter()
                .map(|m| m.to_cols_array_2d())
                .collect();
            pal.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());
            let pose = HairPose::from_palette(&hrig, skel_to_world, &pal, Some(0.0));
            phys.substep(&geom, &pose, &contacts, h);
        }
        phys.write_hair_deform(&hrig, None, rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal);
        let head_pal = Mat4::from_cols_array_2d(&pal[head]);

        let bang_h = Vec3::new(0.085, 0.085, -0.14);
        let bang_vp = neutral[head].transform_point3(bang_h);
        let bang_rigid = head_pal.transform_point3(bang_h);
        let (bang_after, bang_rel) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [1.0, 0.0, 0.0, 0.0], bang_vp);
        assert!(
            bang_rel > 0.85 && bang_after.distance(bang_rigid) > 0.012,
            "long side bangs must be smoothly affected by physics: rel={bang_rel:.2}, swing={:.3} m",
            bang_after.distance(bang_rigid)
        );

        let upper_pony_h = Vec3::new(-0.22, 0.0, -0.10);
        let upper_pony_vp = neutral[head].transform_point3(upper_pony_h);
        let upper_pony_rigid = head_pal.transform_point3(upper_pony_h);
        let (upper_pony_after, upper_pony_rel) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [0.2, 0.8, 0.0, 0.0], upper_pony_vp);
        assert!(
            upper_pony_rel > 0.88 && upper_pony_after.distance(upper_pony_rigid) > 0.018,
            "upper half of long ponytail must swing freely: rel={upper_pony_rel:.2}, swing={:.3} m",
            upper_pony_after.distance(upper_pony_rigid)
        );

        // 3. Always-on downward gravity drape: tilting head 60 deg sideways OR lying 85 deg horizontally
        //    pulls BOTH the long side bangs AND the ponytail decisively downward toward world `-Z`
        //    (never floating sideways in midair!), while crown scalp stays strictly locked!
        for &(label, head_rot_q) in &[
            ("60 deg side tilt", Quat::from_rotation_x(60.0_f32.to_radians())),
            ("85 deg horizontal lean", Quat::from_rotation_y(85.0_f32.to_radians())),
        ] {
            let mut rots = rig.local_rot.clone();
            rots[head] = head_rot_q;
            let mut pal_t: Vec<[[f32; 4]; 4]> = rig
                .world_with(&rots, Vec3::ZERO, &base.local_pos, &base.scale)
                .into_iter()
                .map(|m| m.to_cols_array_2d())
                .collect();
            pal_t.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());
            let pose_t = HairPose::from_palette(&hrig, skel_to_world, &pal_t, Some(0.0));
            let mut grav_phys = HairPhysics::default();
            for _ in 0..150 {
                grav_phys.substep(&geom, &pose_t, &contacts, h);
            }
            grav_phys.write_hair_deform(&hrig, None, rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal_t);
            let hp = Mat4::from_cols_array_2d(&pal_t[head]);

            // Scalp crown stays strictly locked!
            let crown_h = Vec3::new(0.0, 0.0, 0.20);
            let (crown_out, _) = eval_hair_rigged_vertex_ref(
                &pal_t,
                joints,
                inv_binds,
                [1.0, 0.0, 0.0, 0.0],
                neutral[head].transform_point3(crown_h),
            );
            assert!(
                crown_out.distance(hp.transform_point3(crown_h)) < 1e-4,
                "{label}: crown scalp must stay locked"
            );

            // Side bangs drape decisively downward (never float sideways!).
            let (bang_g, _) = eval_hair_rigged_vertex_ref(&pal_t, joints, inv_binds, [1.0, 0.0, 0.0, 0.0], bang_vp);
            let bang_rigid_z = hp.transform_point3(bang_h).z;
            assert!(
                bang_g.z < bang_rigid_z - 0.025,
                "{label}: side bangs must drape downward with gravity (no floating): rigid_z={bang_rigid_z:.3}, grav_z={:.3}",
                bang_g.z
            );

            // Long ponytail drapes decisively downward (no sideways floating!).
            let mid_pony_h = Vec3::new(-0.22, 0.0, -0.32);
            let mid_pony_vp = neutral[head].transform_point3(mid_pony_h);
            let (pony_g, _) = eval_hair_rigged_vertex_ref(&pal_t, joints, inv_binds, [0.1, 0.9, 0.0, 0.0], mid_pony_vp);
            let pony_rigid_z = hp.transform_point3(mid_pony_h).z;
            assert!(
                pony_g.z < pony_rigid_z - 0.08,
                "{label}: ponytail must drape strongly downward with gravity (no floating): rigid_z={pony_rigid_z:.3}, grav_z={:.3}",
                pony_g.z
            );
        }
    }

    #[test]
    fn a_lock_can_rest_on_the_shoulders_while_its_ends_are_free() {
        let strand = build_strand_geom(0, Vec3::ZERO, Vec3::NEG_Z, 1.05);
        let back = BackProfile {
            spine: [-0.24, -0.40, -0.57].map(|x| Vec3::X * x),
            bounds: [Vec3::new(0.10, 0.15, 0.0); 3],
            scale: 1.0,
        };
        let root = Vec3::Z * 0.10;
        let hover = Some(root + Vec3::Z * 0.20 + Vec3::Y * 0.27);
        let side = Some(root + Vec3::Y * 0.32);
        let [resting, lifted, off_side, end] = back_contacts(
            &strand,
            root,
            [Some(root - Vec3::X * 0.22), hover, side, None],
            &back,
            Vec3::NEG_Z,
            Vec3::Y,
            orientation_release(&strand),
        );
        assert!(resting.reaction().z > 0.75);
        for link in [lifted, off_side, end] {
            assert_eq!(link.reaction(), Vec3::ZERO);
        }
    }

    #[test]
    fn unknown_terrain_does_not_create_a_floor_at_the_seat() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let hrig = HairRig::new(rig).unwrap();
        let base = default_base(rig);
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let pal: Vec<_> = neutral.iter().map(|m| m.to_cols_array_2d()).collect();
        let seat = Mat4::from_translation(Vec3::Z * 8.0);
        let pose = |ground| HairPose::from_palette(&hrig, seat, &pal, ground);
        let known = pose(Some(1.0));
        assert_eq!(known.floor_z_world, Some(1.0));
        assert_eq!(pose(None).floor_z_world, None);
        assert_eq!(known.lerp(&pose(None), 0.5).floor_z_world, None);
    }

    #[test]
    fn a_head_turn_reaches_the_roots_before_the_loose_ends() {
        let mut geom = HairGeometry {
            active_mask: 0b001001,
            max_length: 1.05,
            ..Default::default()
        };
        for s in [0, 3] {
            // Put both roots at the axis to isolate rotation from translation.
            geom.strands[s] = build_strand_geom(s, Vec3::ZERO, Vec3::NEG_Z, geom.max_length);
        }
        let contacts = HairContacts::default();
        let mut hair = HairPhysics::default();
        let mut pose = HairPose {
            valid: true,
            skel_pos: Vec3::Z * 1.8,
            ..Default::default()
        };
        let dt = 1.0 / 120.0;
        for _ in 0..72 {
            hair.substep(&geom, &pose, &contacts, dt);
        }
        let mut quick_turn = hair.clone();
        let mut tilted = pose;
        tilted.head_rot = Quat::from_rotation_x(8.0_f32.to_radians());
        hair.substep(&geom, &tilted, &contacts, dt);
        for s in [0, 3] {
            let mut pivot = pose.skel_pos;
            let angles = hair.sim_probes().tips[s].map(|tip| {
                let end = tip.unwrap();
                let angle = (end - pivot).angle_between(Vec3::NEG_Z).to_degrees();
                pivot = end;
                angle
            });
            assert!(angles[0] > 6.0 && angles[1] < angles[0] && angles[2] < angles[1], "{angles:?}");
            assert!(angles[3] < 1.0, "tip rotated with the head: {angles:?}");
        }

        // A rapid continuous turn still gets some follow-through, but
        // changing the rest direction must not launch the loose tip.
        let mut peak = 0.0_f32;
        let mut last = 0.0;
        for tick in 0..360 {
            let degrees = 32.0 * smoothstep(0.0, 0.18, tick as f32 * dt);
            pose.skel_rot = Quat::from_rotation_y(degrees.to_radians());
            quick_turn.substep(&geom, &pose, &contacts, dt);
            let tips = quick_turn.sim_probes().tips[0];
            let segment = tips[3].unwrap() - tips[2].unwrap();
            last = segment.angle_between(Vec3::NEG_Z).to_degrees();
            peak = peak.max(last);
        }
        assert!((2.0..19.0).contains(&peak), "peak tip swing: {peak}");
        assert!(last < 1.0, "tip didn't settle: {last}");
    }

    #[test]
    fn a_bent_chest_is_not_itself_a_surface_under_long_hair() {
        let mut geom = HairGeometry {
            active_mask: 1,
            max_length: 1.05,
            ..Default::default()
        };
        geom.strands[0] = build_strand_geom(0, Vec3::new(-0.10, 0.0, 0.06), Vec3::NEG_Z, 1.05);
        let contacts = HairContacts::default();
        let mut hair = HairPhysics::default();
        let mut pose = HairPose {
            valid: true,
            skel_pos: Vec3::Z * 1.60,
            ..Default::default()
        };
        for i in 0..480 {
            let pitch = smoothstep(0.0, 180.0, i as f32) * std::f32::consts::FRAC_PI_2;
            pose.skel_rot = Quat::from_rotation_y(pitch);
            hair.substep(&geom, &pose, &contacts, 1.0 / 120.0);
        }
        let tips = hair.sim_probes().tips[0].map(Option::unwrap);
        let last = tips[3] - tips[2];
        assert!(-last.z > 0.85 * last.length(), "free tip tilted out of gravity: {last:?}");
        assert!(tips[3].z < pose.skel_pos.z - 0.65, "hair stayed level in empty air: {tips:?}");
    }

    #[test]
    fn loose_hair_follows_the_back_in_a_ground_sit_and_a_flat_lean() {
        let strand = build_strand_geom(0, Vec3::ZERO, Vec3::NEG_Z, 0.47);
        for (pitch, head_pitch) in [
            (22_f32, 22_f32),
            (34.0, 34.0),
            (39.0, 20.0),
            (42.0, 42.0),
            (51.0, 31.0),
            (90.0, 90.0),
        ] {
            let chest = Quat::from_rotation_y(pitch.to_radians());
            let head = Quat::from_rotation_y(head_pitch.to_radians());
            let forward = chest * Vec3::X;
            let slope = chest * Vec3::NEG_Z;
            let drape = rear_support(false, forward, 1.0);
            assert!(drape > 0.99);
            if pitch >= 51.0 {
                assert_eq!(rear_support(true, forward, 1.0), 0.0);
            }
            // A change in the preferred shoulder must not yank the centre
            // of a loose curtain to the other side while it rests on the back.
            for side in [Vec3::Y, Vec3::NEG_Y] {
                let rotations = compute_gravity_drape_rots(
                    &strand,
                    0,
                    head,
                    forward,
                    Vec3::Y,
                    side,
                    0.9,
                    drape,
                    &[BackContact {
                        inward: forward,
                        load: back_load(forward, Vec3::Y),
                    }; HAIR_LINKS],
                    orientation_release(&strand),
                    side,
                    Vec3::ZERO,
                    1.0,
                    0.0,
                    0.0,
                );
                let mut frame = head;
                let mut tip = Vec3::ZERO;
                for (rotation, link) in rotations.into_iter().zip(strand.chain.link_vecs) {
                    frame *= rotation;
                    let delta = frame * link;
                    assert!(delta.dot(slope) > 0.0 && delta.z < 0.0, "{pitch}: {delta:?}");
                    tip += delta;
                }
                assert!(
                    tip.dot(slope) > 0.70 * strand.total_length && tip.y.abs() < 0.01,
                    "{pitch}: {tip:?}"
                );
            }
        }
        // A ponytail can cross the back between shoulder preferences.
        assert_eq!(rear_support(true, Vec3::X, 1.0), 1.0);
        let crouch = Quat::from_rotation_y(61_f32.to_radians()) * Vec3::X;
        assert_eq!(rear_support(true, crouch, 1.0), 0.0);
        assert_eq!(rear_support(true, crouch, 0.0), 1.0);
    }

    #[test]
    fn prone_and_leaning_forward_ponytail_glides_over_shoulder_without_clipping_through_back() {
        use crate::scene::picking::PickFace;
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let base = default_base(rig);
        let hrig = HairRig::new(rig).unwrap();
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let head = hrig.head;
        let chest = hrig.body_bones[1].unwrap();
        let neck = hrig.body_bones[0].unwrap();
        let (skin, bounds) = make_ponytail_and_bangs_skin(rig, &base);

        // Build a gathered high ponytail (narrow hair-tie at back of head, long hanging tail).
        let mut verts: Vec<[f32; 3]> = Vec::new();
        for i in 0..=16 {
            let t = i as f32 / 16.0;
            let width = 0.025 + 0.035 * t;
            for &sy in &[-1.0f32, 0.0, 1.0] {
                let ph = Vec3::new(-0.14 - 0.10 * t.min(0.35), sy * width, 0.12 - 0.58 * t);
                verts.push(neutral[head].transform_point3(ph).to_array());
            }
        }
        let face = PickFace::new(verts.clone(), vec![[0.0; 2]; verts.len()], vec![0, 1, 2]);
        let faces = [Some(face)];
        let geom = HairGeometry::measure(
            &hrig,
            rig,
            &base,
            std::iter::once(HairMeshInput {
                kind: HairKind::Rigged,
                skin: Some(&skin),
                joint_bounds: Some(&bounds),
                pick_faces: Some(&faces),
                hidden_faces: 0,
                unrigged_to_head: None,
            }),
        );
        assert!(geom.ponytail_gathered, "gathered ponytail should be detected as coherent");

        let joints = [head, chest, neck, head];
        let inv_binds = [
            neutral[head].inverse(),
            neutral[chest].inverse(),
            neutral[neck].inverse(),
            neutral[head].inverse(),
        ];

        // Test both leaning forward (55 deg) and lying prone (85 deg) with slight left/right roll.
        let h = 1.0 / 120.0;
        for &(label, pitch_deg, roll_deg, expected_side) in &[
            ("leaning forward 55 deg (roll right)", 55.0f32, 12.0f32, -1.0f32),
            ("lying prone 85 deg (roll left)", 85.0f32, -12.0f32, 1.0f32),
            ("lying flat prone 85 deg (level)", 85.0f32, 0.0f32, 1.0f32),
        ] {
            let skel_rot = Quat::from_rotation_x(roll_deg.to_radians()) * Quat::from_rotation_y(pitch_deg.to_radians());
            let skel_to_world = Mat4::from_rotation_translation(skel_rot, Vec3::new(0.0, 0.0, 1.0));
            let mut pal: Vec<[[f32; 4]; 4]> = neutral.iter().map(|m| m.to_cols_array_2d()).collect();
            pal.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());

            // Populate CPU body capsules just like `gather_hair_contacts`.
            let shaped = build_hair_body_capsules(&hrig, None, rig, &base, &geom, &pal);
            let mut contacts = HairContacts::default();
            for (slot, &idx) in [0usize, 1, 2, 3, 4, 5, 6, 7, 12].iter().enumerate() {
                if let Some((a_s, ra, b_s, rb)) = shaped[idx] {
                    contacts.capsules[slot] = AppendageCapsule {
                        a: skel_to_world.transform_point3(a_s),
                        b: skel_to_world.transform_point3(b_s),
                        vel_a: Vec3::ZERO,
                        vel_b: Vec3::ZERO,
                        radius: 0.5 * (ra + rb),
                        flags: 0,
                        active: true,
                    };
                }
            }

            let pose = HairPose::from_palette(&hrig, skel_to_world, &pal, Some(0.0));
            let mut phys = HairPhysics::default();
            for _ in 0..180 {
                phys.substep(&geom, &pose, &contacts, h);
            }
            phys.write_hair_deform(&hrig, None, rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal);

            let chest_m = Mat4::from_cols_array_2d(&pal[chest]);
            let chest_p = chest_m.w_axis.truncate();
            let chest_rot = chest_m.to_scale_rotation_translation().1.normalize();
            let chest_fwd = chest_rot * Vec3::X;
            let chest_left = chest_rot * Vec3::Y;

            // Check points down the full length of the ponytail (upper shoulder, mid, and lower tail):
            // 1. None may clip inside the upper-chest / trapezius / back capsules!
            // 2. None may cross straight through the chest centerline (`|y| < 0.07` on front `+X` side)!
            // 3. Lower ponytail must swing cleanly over the expected shoulder side (`expected_side`)!
            let cap_dist = |p: Vec3, a: Vec3, ra: f32, b: Vec3, rb: f32| -> f32 {
                let ab = b - a;
                let t = if ab.length_squared() > 1e-8 {
                    ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let q = a + ab * t;
                let r = ra + (rb - ra) * t;
                p.distance(q) - r
            };

            let mut max_lat_toward_side = 0.0f32;
            for &(frac, w_chest) in &[(0.30f32, 0.4f32), (0.55f32, 0.8f32), (0.80f32, 1.0f32), (1.0f32, 1.0f32)] {
                let ph = Vec3::new(-0.18, 0.0, 0.05 - 0.52 * frac);
                let vp = neutral[head].transform_point3(ph);
                let (p_out, _) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [1.0 - w_chest, w_chest, 0.0, 0.0], vp);

                for &ci in &[0usize, 1, 2, 3, 4, 5] {
                    if let Some((a, ra, b, rb)) = shaped[ci] {
                        let sd = cap_dist(p_out, a, ra, b, rb);
                        assert!(
                            sd > -0.012,
                            "{label} frac={frac:.2}: ponytail clipped into neck/torso/shoulder cap {ci} (sd={sd:.3} m, p_out={p_out:?})"
                        );
                    }
                }
                let rel_c = p_out - chest_p;
                let fwd = rel_c.dot(chest_fwd);
                let lat = rel_c.dot(chest_left);
                assert!(
                    !(fwd > 0.05 && lat.abs() < 0.08),
                    "{label} frac={frac:.2}: ponytail passed straight through back into center chest! fwd={fwd:.3}, lat={lat:.3}"
                );
                max_lat_toward_side = max_lat_toward_side.max(lat * expected_side);

                // Verify local spatial Lipschitz continuity (no exploded/stretched fuzzy triangles
                // across adjacent vertices along the hair card or across `rel.y = 0`!).
                let vp_r = neutral[head].transform_point3(ph + Vec3::new(0.0, 0.02, 0.0));
                let vp_l = neutral[head].transform_point3(ph + Vec3::new(0.0, -0.02, 0.0));
                let (p_r, _) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [1.0 - w_chest, w_chest, 0.0, 0.0], vp_r);
                let (p_l, _) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [1.0 - w_chest, w_chest, 0.0, 0.0], vp_l);
                let span = p_r.distance(p_l);
                assert!(
                    span < 0.075,
                    "{label} frac={frac:.2}: 4 cm hair card stretched excessively (span={span:.3} m)!"
                );
            }
            assert!(
                max_lat_toward_side > 0.14,
                "{label}: ponytail must glide cleanly off the expected shoulder side ({expected_side:+.0}): max_lat={max_lat_toward_side:.3} m"
            );
        }

        // Also test looking sharply down (head pitched 60 deg forward while chest leans 25 deg):
        // ponytail must stay clear of `neck_cap` (zero back-of-neck pass-through!) with zero card stretch.
        {
            let skel_rot = Quat::from_rotation_y(25.0_f32.to_radians());
            let skel_to_world = Mat4::from_rotation_translation(skel_rot, Vec3::new(0.0, 0.0, 1.0));
            let mut rots = rig.local_rot.clone();
            rots[head] = Quat::from_rotation_y(40.0_f32.to_radians());
            let mut pal: Vec<[[f32; 4]; 4]> = rig
                .world_with(&rots, Vec3::ZERO, &base.local_pos, &base.scale)
                .into_iter()
                .map(|m| m.to_cols_array_2d())
                .collect();
            pal.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());
            let shaped = build_hair_body_capsules(&hrig, None, rig, &base, &geom, &pal);
            let mut contacts = HairContacts::default();
            for (slot, &idx) in [0usize, 1, 2, 3, 4, 5, 6, 7, 12].iter().enumerate() {
                if let Some((a_s, ra, b_s, rb)) = shaped[idx] {
                    contacts.capsules[slot] = AppendageCapsule {
                        a: skel_to_world.transform_point3(a_s),
                        b: skel_to_world.transform_point3(b_s),
                        vel_a: Vec3::ZERO,
                        vel_b: Vec3::ZERO,
                        radius: 0.5 * (ra + rb),
                        flags: 0,
                        active: true,
                    };
                }
            }
            let pose = HairPose::from_palette(&hrig, skel_to_world, &pal, Some(0.0));
            let mut phys = HairPhysics::default();
            for _ in 0..180 {
                phys.substep(&geom, &pose, &contacts, h);
            }
            phys.write_hair_deform(&hrig, None, rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal);
            let (na, nra, nb, nrb) = shaped[0].expect("neck_cap");
            for frac in [0.20f32, 0.35, 0.55, 0.80] {
                let ph = Vec3::new(-0.18, 0.0, 0.05 - 0.52 * frac);
                let vp = neutral[head].transform_point3(ph);
                let (p_out, _) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [0.5, 0.5, 0.0, 0.0], vp);
                let ab = nb - na;
                let t = ((p_out - na).dot(ab) / ab.length_squared().max(1e-8)).clamp(0.0, 1.0);
                let sd = p_out.distance(na + ab * t) - (nra + (nrb - nra) * t);
                assert!(sd > -0.012, "head-down frac={frac:.2}: ponytail clipped neck_cap (sd={sd:.3} m)");
            }
        }
    }

    #[test]
    fn double_sided_hair_cards_stay_unified_instead_of_shattering() {
        use crate::scene::picking::PickFace;
        let a = [0.10, 0.0, 0.0];
        let b = [0.12, 0.0, 0.0];
        let c = [0.10, 0.0, -0.30];
        let d = [0.12, 0.0, -0.30];
        let other = [[0.20, 0.0, 0.0], [0.22, 0.0, 0.0], [0.20, 0.0, -0.30]];
        // Front + opposite-wound coincident back triangles on one quad card, plus a second card.
        let positions: Vec<[f32; 3]> = [a, b, c, d].into_iter().chain(other).collect();
        let indices = vec![
            0, 1, 2, 2, 1, 3, // front side of card 1
            0, 2, 1, 2, 3, 1, // coincident back side of card 1
            4, 5, 6, // card 2
        ];
        let r = hair_card_responses(&[Some(PickFace::new(positions, vec![], indices))]);
        assert_eq!(r[0][..4], [r[0][0]; 4], "double-sided hair card must share one uniform response");
        assert_ne!(r[0][0], r[0][4], "separate cards still get independent responses");
    }

    #[test]
    fn outdoor_wind_axial_twist_and_arc_length_transport_work_cleanly_while_rest_stays_calm() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let base = default_base(rig);
        let hrig = HairRig::new(rig).unwrap();
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let head = hrig.head;
        let chest = hrig.body_bones[1].unwrap();
        let (skin, bounds) = make_ponytail_and_bangs_skin(rig, &base);
        let geom = HairGeometry::measure(
            &hrig,
            rig,
            &base,
            std::iter::once(HairMeshInput {
                kind: HairKind::Rigged,
                skin: Some(&skin),
                joint_bounds: Some(&bounds),
                pick_faces: None,
                hidden_faces: 0,
                unrigged_to_head: None,
            }),
        );
        let skel_to_world = Mat4::from_translation(Vec3::new(0.0, 0.0, 1.05));
        let mut pal: Vec<[[f32; 4]; 4]> = neutral.iter().map(|m| m.to_cols_array_2d()).collect();
        pal.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());
        let contacts = HairContacts::default();
        let h = 1.0 / 120.0;

        // 1. Live outdoor wind blows the ponytail smoothly downwind (`+Y` cross-breeze) while
        //    indoor zero wind stays calm at rest!
        let pose_calm = HairPose::from_palette(&hrig, skel_to_world, &pal, Some(0.0));
        let pose_wind = pose_calm.with_wind(Vec3::new(0.0, 6.0, 0.0));
        let mut phys_calm = HairPhysics::default();
        let mut phys_wind = HairPhysics::default();
        for _ in 0..180 {
            phys_calm.substep(&geom, &pose_calm, &contacts, h);
            phys_wind.substep(&geom, &pose_wind, &contacts, h);
        }
        let mut pal_calm = pal.clone();
        let mut pal_wind = pal.clone();
        phys_calm.write_hair_deform(&hrig, None, rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal_calm);
        phys_wind.write_hair_deform(&hrig, None, rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal_wind);

        let inv_binds = [neutral[head].inverse(), neutral[chest].inverse(), Mat4::IDENTITY, Mat4::IDENTITY];
        let joints = [head, chest, 0, 0];
        let tip_h = Vec3::new(-0.20, 0.0, -0.44);
        let tip_vp = neutral[head].transform_point3(tip_h);
        let (p_calm, _) = eval_hair_rigged_vertex_ref(&pal_calm, joints, inv_binds, [0.1, 0.9, 0.0, 0.0], tip_vp);
        let (p_wind, _) = eval_hair_rigged_vertex_ref(&pal_wind, joints, inv_binds, [0.1, 0.9, 0.0, 0.0], tip_vp);
        assert!(
            p_wind.y - p_calm.y > 0.05,
            "live +Y outdoor breeze must visibly blow hair downwind: calm_y={:.3}, wind_y={:.3}",
            p_calm.y,
            p_wind.y
        );

        // 2. Fast head yaw spin generates smooth damped axial ribbon twist in `s_meta[2].w`
        //    and preserves arc length (no chord squashing!) without stretching the card!
        let mut phys_turn = HairPhysics::default();
        let mut pal_turn = pal.clone();
        for k in 0..36 {
            let yaw = 1.15 * smoothstep(0.0, 0.25, k as f32 * h);
            let mut rots = rig.local_rot.clone();
            rots[head] = Quat::from_rotation_z(yaw);
            pal_turn = rig
                .world_with(&rots, Vec3::ZERO, &base.local_pos, &base.scale)
                .into_iter()
                .map(|m| m.to_cols_array_2d())
                .collect();
            pal_turn.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());
            let pose_turn = HairPose::from_palette(&hrig, skel_to_world, &pal_turn, Some(0.0));
            phys_turn.substep(&geom, &pose_turn, &contacts, h);
        }
        phys_turn.write_hair_deform(&hrig, None, rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal_turn);
        let s0_meta = Mat4::from_cols_array_2d(&pal_turn[AVATAR_HAIR_PHYSICS as usize + 14]);
        let twist_rad = s0_meta.z_axis.w;
        assert!(
            twist_rad.abs() > 0.03 && twist_rad.abs() < 0.42,
            "fast head turn must drive bounded 3D Cosserat ribbon twist: twist={twist_rad:.4} rad"
        );
        let head_pal = Mat4::from_cols_array_2d(&pal_turn[head]);
        let root_posed = head_pal.transform_point3(geom.strands[0].root_h);
        let rest_len = tip_h.distance(geom.strands[0].root_h);
        let (p_turn, _) = eval_hair_rigged_vertex_ref(&pal_turn, joints, inv_binds, [0.1, 0.9, 0.0, 0.0], tip_vp);
        let cur_len = p_turn.distance(root_posed);
        assert!(
            cur_len > rest_len * 0.88 && cur_len < rest_len * 1.15,
            "arc-length transport must prevent chord squashing during fast turn: rest={rest_len:.3}, cur={cur_len:.3}"
        );
    }

    #[test]
    fn resting_against_pillow_and_looped_animation_seam_never_kick_hair_wildly() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let base = default_base(rig);
        let hrig = HairRig::new(rig).unwrap();
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let head = hrig.head;
        let chest = hrig.body_bones[1].unwrap();
        let (skin, bounds) = make_ponytail_and_bangs_skin(rig, &base);
        let geom = HairGeometry::measure(
            &hrig,
            rig,
            &base,
            std::iter::once(HairMeshInput {
                kind: HairKind::Rigged,
                skin: Some(&skin),
                joint_bounds: Some(&bounds),
                pick_faces: None,
                hidden_faces: 0,
                unrigged_to_head: None,
            }),
        );
        let skel_to_world = Mat4::from_translation(Vec3::new(0.0, 0.0, 1.05));
        let mut pal: Vec<[[f32; 4]; 4]> = neutral.iter().map(|m| m.to_cols_array_2d()).collect();
        pal.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());
        let inv_binds = [neutral[head].inverse(), neutral[chest].inverse(), Mat4::IDENTITY, Mat4::IDENTITY];
        let joints = [head, chest, 0, 0];
        let tip_h = Vec3::new(-0.20, 0.0, -0.44);
        let tip_vp = neutral[head].transform_point3(tip_h);
        let h = 1.0 / 120.0;

        // 1. Place a pillow/backrest right behind the ponytail (`16 cm` behind skull center, facing `+X`).
        //    Over 5 full seconds (`600` substeps), once settled (`1.2 s`), the ponytail must sit
        //    completely still with ZERO periodic upward/forward pump-and-kick self-oscillation!
        let head_center_w = (skel_to_world * neutral[head]).transform_point3(geom.skull_center_h);
        let mut contacts = HairContacts::default();
        contacts.surfaces[0] = AppendageSurface {
            point: head_center_w + Vec3::new(-0.15, 0.0, -0.18),
            normal: Vec3::X,
            velocity: Vec3::ZERO,
            shape_radius: 0.0,
            patch_extent: 0.11,
            active: true,
        };
        let pose = HairPose::from_palette(&hrig, skel_to_world, &pal, Some(0.0));
        let mut phys = HairPhysics::default();
        for _ in 0..144 {
            phys.substep(&geom, &pose, &contacts, h);
        }
        let mut pal_ref = pal.clone();
        phys.write_hair_deform(&hrig, None, rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal_ref);
        let (settled_tip, _) = eval_hair_rigged_vertex_ref(&pal_ref, joints, inv_binds, [0.1, 0.9, 0.0, 0.0], tip_vp);
        let mut prev_tip = settled_tip;
        let mut max_step_jump = 0.0f32;
        let mut max_drift = 0.0f32;
        for _ in 0..456 {
            phys.substep(&geom, &pose, &contacts, h);
            let mut pal_cur = pal.clone();
            phys.write_hair_deform(&hrig, None, rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal_cur);
            let (cur_tip, _) = eval_hair_rigged_vertex_ref(&pal_cur, joints, inv_binds, [0.1, 0.9, 0.0, 0.0], tip_vp);
            max_step_jump = max_step_jump.max(cur_tip.distance(prev_tip));
            max_drift = max_drift.max(cur_tip.distance(settled_tip));
            prev_tip = cur_tip;
        }
        assert!(
            max_step_jump < 0.001 && max_drift < 0.005,
            "ponytail resting against pillow must stay completely calm without periodic kicks: step_jump={max_step_jump:.4} m, drift={max_drift:.4} m"
        );

        // 2. Inject a 1-frame SL looped-animation wrap seam (`6.5 cm` jump + `22 deg` head snap)
        //    and verify hair does NOT whip wildly across space!
        let mut seam_rots = rig.local_rot.clone();
        seam_rots[head] = Quat::from_rotation_z(22.0_f32.to_radians());
        let mut pal_seam: Vec<[[f32; 4]; 4]> = rig
            .world_with(&seam_rots, Vec3::ZERO, &base.local_pos, &base.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect();
        pal_seam.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());
        let skel_seam = Mat4::from_translation(Vec3::new(0.065, 0.0, 1.05));
        let pose_seam = HairPose::from_palette(&hrig, skel_seam, &pal_seam, Some(0.0));
        phys.substep(&geom, &pose_seam, &contacts, h);
        // Return to resting pose for 30 substeps and ensure no 20+ cm whiplash explosion occurred.
        let mut max_seam_kick = 0.0f32;
        for _ in 0..30 {
            phys.substep(&geom, &pose, &contacts, h);
            let mut pal_cur = pal.clone();
            phys.write_hair_deform(&hrig, None, rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal_cur);
            let (cur_tip, _) = eval_hair_rigged_vertex_ref(&pal_cur, joints, inv_binds, [0.1, 0.9, 0.0, 0.0], tip_vp);
            max_seam_kick = max_seam_kick.max(cur_tip.distance(settled_tip));
        }
        assert!(
            max_seam_kick < 0.045,
            "single-frame SL animation loop seam must not launch ponytail wildly: max_seam_kick={max_seam_kick:.3} m"
        );

        // 3. A thin backrest/pillow plane `14 cm` IN FRONT of the hanging ponytail (`sd = -0.14 m`,
        //    i.e. hair hanging behind a thin headboard) must NOT catapult hair forward!
        let mut behind_contacts = HairContacts::default();
        behind_contacts.surfaces[0] = AppendageSurface {
            point: head_center_w + Vec3::new(-0.04, 0.0, -0.25),
            normal: Vec3::X,
            velocity: Vec3::ZERO,
            shape_radius: 0.0,
            patch_extent: 0.11,
            active: true,
        };
        let mut phys_behind = HairPhysics::default();
        let mut phys_free = HairPhysics::default();
        let free_contacts = HairContacts::default();
        for _ in 0..60 {
            phys_behind.substep(&geom, &pose, &behind_contacts, h);
            phys_free.substep(&geom, &pose, &free_contacts, h);
        }
        let mut pal_behind = pal.clone();
        let mut pal_free = pal.clone();
        phys_behind.write_hair_deform(&hrig, None, rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal_behind);
        phys_free.write_hair_deform(&hrig, None, rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal_free);
        let (p_behind, _) = eval_hair_rigged_vertex_ref(&pal_behind, joints, inv_binds, [0.1, 0.9, 0.0, 0.0], tip_vp);
        let (p_free, _) = eval_hair_rigged_vertex_ref(&pal_free, joints, inv_binds, [0.1, 0.9, 0.0, 0.0], tip_vp);
        assert!(
            p_behind.distance(p_free) < 0.015,
            "surface 14 cm ahead of hanging hair must not grab from behind and catapult it: diff={:.3} m",
            p_behind.distance(p_free)
        );
    }

    #[test]
    fn front_draping_hair_glides_over_chest_and_breasts_across_turns_nods_and_partial_strength() {
        use super::super::hair_chest::{ChestMeshInput, fit_chest_surfaces};
        use crate::scene::picking::PickFace;
        use aurora_assets::MeshFace;

        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let hrig = HairRig::new(rig).expect("hair rig");
        let erig = EnhancedRig::new(rig).expect("enhanced rig");
        let mut base = default_base(rig);
        // Full-bust shape (`LEFT_PEC` / `RIGHT_PEC` scaled 1.55x).
        base.scale[erig.pec_l] *= 1.55;
        base.scale[erig.pec_r] *= 1.55;
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let default_neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
        let head = hrig.head;
        let chest = hrig.body_bones[1].unwrap();
        let pec_l = hrig.pec_l.unwrap();
        let pec_r = hrig.pec_r.unwrap();
        let (hair_skin, hair_bounds) = make_ponytail_and_bangs_skin(rig, &base);

        // Long front-draping locks resting over left & right breasts + back hair.
        let mut hair_verts = Vec::new();
        for side in [-1.0f32, 1.0f32] {
            for k in 0..=14 {
                let t = k as f32 / 14.0;
                let ph = Vec3::new(0.04 + 0.14 * t, side * (0.085 + 0.015 * t), 0.06 - 0.44 * t);
                hair_verts.push(neutral[head].transform_point3(ph).to_array());
            }
        }
        let hair_face = PickFace::new(hair_verts.clone(), vec![[0.0; 2]; hair_verts.len()], vec![0, 1, 2]);
        let hair_faces = [Some(hair_face)];
        let mut geom = HairGeometry::measure(
            &hrig,
            rig,
            &base,
            std::iter::once(HairMeshInput {
                kind: HairKind::Rigged,
                skin: Some(&hair_skin),
                joint_bounds: Some(&hair_bounds),
                pick_faces: Some(&hair_faces),
                hidden_faces: 0,
                unrigged_to_head: None,
            }),
        );

        // Build a synthetic fitted mesh body (chest wall + full left & right breasts).
        let body_names = ["mChest", "LEFT_PEC", "RIGHT_PEC"];
        let body_indices = body_names.map(|n| rig.names[n]);
        let body_skin = SkinInfo {
            joint_names: body_names.map(String::from).to_vec(),
            inverse_bind: body_indices.map(|i| default_neutral[i].inverse()).to_vec(),
            ..Default::default()
        };
        let mut positions = Vec::new();
        let mut b_joints = Vec::new();
        let mut b_weights = Vec::new();
        let chest_p0 = default_neutral[chest].w_axis.truncate();
        for iy in -5..=5 {
            for iz in -5..=5 {
                let ny = iy as f32 / 5.5;
                let nz = iz as f32 / 5.5;
                let r2 = ny * ny + nz * nz;
                if r2 < 0.94 {
                    let p = chest_p0 + Vec3::new(0.01 + 0.105 * (1.0 - r2).sqrt(), ny * 0.15, 0.03 + nz * 0.19);
                    positions.push(p.to_array());
                    b_joints.push([0, 0, 0, 0]);
                    b_weights.push([1.0, 0.0, 0.0, 0.0]);
                }
            }
        }
        for (side, pec_j) in [pec_l, pec_r].into_iter().enumerate() {
            let sign_y = if side == 0 { 1.0f32 } else { -1.0f32 };
            let c = default_neutral[pec_j].w_axis.truncate() + Vec3::new(0.015, 0.0, -0.008);
            for iy in -5..=5 {
                for iz in -5..=5 {
                    let ny = iy as f32 / 5.2;
                    let nz = iz as f32 / 5.2;
                    let r2 = ny * ny + nz * nz;
                    if r2 < 0.96 {
                        let p = c + Vec3::new(0.068 * (1.0 - r2).sqrt(), ny * 0.056, nz * 0.060);
                        if (p.y - chest_p0.y) * sign_y > 0.008 {
                            positions.push(p.to_array());
                            b_joints.push([(side + 1) as u8, 0, 0, 0]);
                            b_weights.push([1.0, 0.0, 0.0, 0.0]);
                        }
                    }
                }
            }
        }
        let body_faces = [MeshFace {
            positions,
            normals: Vec::new(),
            uvs: Vec::new(),
            indices: Vec::new(),
            joints: b_joints,
            weights: b_weights,
            normalized_scale: None,
        }];
        let fit = fit_chest_surfaces(
            &hrig,
            rig,
            &neutral,
            std::iter::once(ChestMeshInput {
                skin: &body_skin,
                bounds: &[],
                faces: Some(&body_faces),
                sampled: None,
                hidden_faces: 0,
            }),
            None,
        );
        geom.wall_fit = fit.wall;
        geom.pec_fit = fit.pecs;
        assert!(geom.wall_fit.is_some() && geom.pec_fit[0].is_some() && geom.pec_fit[1].is_some());

        let skel_to_world = Mat4::from_translation(Vec3::new(0.0, 0.0, 1.05));
        let inv_binds = [neutral[head].inverse(), neutral[chest].inverse(), Mat4::IDENTITY, Mat4::IDENTITY];
        let joints = [head, chest, 0, 0];
        let h = 1.0 / 120.0;

        // Test upright, 60 deg head turn, 30 deg downward head nod, and 40% Hair strength slider!
        for &(label, head_rot_q, strength) in &[
            ("upright 100%", Quat::IDENTITY, 1.0f32),
            ("upright 40% slider", Quat::IDENTITY, 0.40f32),
            ("head yaw 60 deg", Quat::from_rotation_z(60.0_f32.to_radians()), 1.0f32),
            ("head nod down 30 deg", Quat::from_rotation_y(30.0_f32.to_radians()), 1.0f32),
        ] {
            let mut rots = rig.local_rot.clone();
            rots[head] = head_rot_q;
            let mut pal: Vec<[[f32; 4]; 4]> = rig
                .world_with(&rots, Vec3::ZERO, &base.local_pos, &base.scale)
                .into_iter()
                .map(|m| m.to_cols_array_2d())
                .collect();
            pal.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());

            let shaped = build_hair_body_capsules(&hrig, Some(&erig), rig, &base, &geom, &pal);
            let front = chest_surface(&hrig, rig, &geom, &shaped, &pal).expect("chest surface");
            let mut contacts = HairContacts {
                front: Some(front),
                ..Default::default()
            };
            let mut slot = 0;
            for &idx in &[0usize, 1, 2, 3, 4, 5, 12] {
                if let Some((a_s, ra, b_s, rb)) = shaped[idx] {
                    contacts.capsules[slot] = AppendageCapsule {
                        a: skel_to_world.transform_point3(a_s),
                        b: skel_to_world.transform_point3(b_s),
                        vel_a: Vec3::ZERO,
                        vel_b: Vec3::ZERO,
                        radius: 0.5 * (ra + rb),
                        flags: 0,
                        active: true,
                    };
                    slot += 1;
                }
            }

            let pose = HairPose::from_palette(&hrig, skel_to_world, &pal, Some(0.0));
            let mut phys = HairPhysics::default();
            for _ in 0..160 {
                phys.substep(&geom, &pose, &contacts, h);
            }
            phys.write_hair_deform(&hrig, Some(&erig), rig, &base, &geom, skel_to_world, 1.0, strength, &mut pal);

            // Evaluate front-draping vertices across the left breast peak, upper slope, and outer rim:
            // EVERY vertex must stay cleanly outside the fitted breast surface!
            let breast_c = front.center[1];
            let breast_r = front.radii[1];
            for &(tag, dy_frac, dz_frac) in &[
                ("peak", 0.0f32, 0.0f32),
                ("upper slope", 0.0f32, 0.65f32),
                ("outer rim", 0.88f32, 0.0f32),
                ("inner cleavage slope", -0.60f32, 0.0f32),
            ] {
                let probe_world = Vec3::new(
                    breast_c.x + breast_r.x * 0.45,
                    breast_c.y + dy_frac * breast_r.y,
                    breast_c.z + dz_frac * breast_r.z,
                );
                let (out, _) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [0.35, 0.65, 0.0, 0.0], probe_world);
                let dy = (out.y - breast_c.y) / breast_r.y;
                let dz = (out.z - breast_c.z) / breast_r.z;
                let r2 = dy * dy + dz * dz;
                if r2 < 1.0 {
                    let skin_x = breast_c.x + breast_r.x * (1.0 - r2).sqrt();
                    assert!(
                        out.x >= skin_x - 0.002,
                        "{label} ({tag}): hair clipped inside fitted breast! out.x={:.4} < skin_x={skin_x:.4} (out={out:?})",
                        out.x
                    );
                }
            }

            // Card coherence across the left breast peak (`4 cm` card must stay crisp & unstretched!).
            let p_a = Vec3::new(breast_c.x + 0.03, breast_c.y - 0.02, breast_c.z);
            let p_b = Vec3::new(breast_c.x + 0.03, breast_c.y + 0.02, breast_c.z);
            let (out_a, _) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [0.35, 0.65, 0.0, 0.0], p_a);
            let (out_b, _) = eval_hair_rigged_vertex_ref(&pal, joints, inv_binds, [0.35, 0.65, 0.0, 0.0], p_b);
            let span = out_a.distance(out_b);
            assert!(
                span < 0.072,
                "{label}: 4 cm hair card stretched across breast peak: span={span:.4} m ({out_a:?} to {out_b:?})"
            );
        }
    }

    #[test]
    fn head_twist_and_head_tilt_settle_ponytail_naturally_downward_without_sticking() {
        use crate::scene::picking::PickFace;

        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let hrig = HairRig::new(rig).unwrap();
        let base = default_base(rig);
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let head = hrig.head;
        let chest = hrig.body_bones[1].unwrap();
        let (skin, bounds) = make_ponytail_and_bangs_skin(rig, &base);

        // Long gathered back ponytail angling naturally backward from hair tie (`-0.13 -> -0.24`).
        let mut verts: Vec<[f32; 3]> = Vec::new();
        for i in 0..=16 {
            let t = i as f32 / 16.0;
            for &sy in &[-0.03f32, 0.0, 0.03] {
                let ph = Vec3::new(-0.13 - 0.11 * t, sy, 0.06 - 0.56 * t);
                verts.push(neutral[head].transform_point3(ph).to_array());
            }
        }
        let face = PickFace::new(verts.clone(), vec![[0.0; 2]; verts.len()], vec![0, 1, 2]);
        let faces = [Some(face)];
        let geom = HairGeometry::measure(
            &hrig,
            rig,
            &base,
            std::iter::once(HairMeshInput {
                kind: HairKind::Rigged,
                skin: Some(&skin),
                joint_bounds: Some(&bounds),
                pick_faces: Some(&faces),
                hidden_faces: 0,
                unrigged_to_head: None,
            }),
        );
        let skel_to_world = Mat4::from_translation(Vec3::new(0.0, 0.0, 1.05));
        let inv_binds = [neutral[head].inverse(), neutral[chest].inverse(), Mat4::IDENTITY, Mat4::IDENTITY];
        let joints = [head, chest, 0, 0];
        let h = 1.0 / 120.0;

        // 1. Head TWIST (60 deg yaw left, held for 1.5 s): ponytail must untwist & settle back
        //    toward the center of the back flowing straight down instead of staying pulled sideways!
        let mut rots_yaw = rig.local_rot.clone();
        rots_yaw[head] = Quat::from_rotation_z(60.0_f32.to_radians());
        let mut pal_yaw: Vec<[[f32; 4]; 4]> = rig
            .world_with(&rots_yaw, Vec3::ZERO, &base.local_pos, &base.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect();
        pal_yaw.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());
        let shaped_yaw = build_hair_body_capsules(&hrig, None, rig, &base, &geom, &pal_yaw);
        let mut contacts_yaw = HairContacts::default();
        for (slot, &idx) in [0usize, 1, 2, 3, 4, 5, 12].iter().enumerate() {
            if let Some((a_s, ra, b_s, rb)) = shaped_yaw[idx] {
                contacts_yaw.capsules[slot] = AppendageCapsule {
                    a: skel_to_world.transform_point3(a_s),
                    b: skel_to_world.transform_point3(b_s),
                    vel_a: Vec3::ZERO,
                    vel_b: Vec3::ZERO,
                    radius: 0.5 * (ra + rb),
                    flags: 0,
                    active: true,
                };
            }
        }
        let pose_yaw = HairPose::from_palette(&hrig, skel_to_world, &pal_yaw, Some(0.0));
        let mut phys_yaw = HairPhysics::default();
        for _ in 0..180 {
            phys_yaw.substep(&geom, &pose_yaw, &contacts_yaw, h);
        }
        phys_yaw.write_hair_deform(&hrig, None, rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal_yaw);
        let head_pal_yaw = Mat4::from_cols_array_2d(&pal_yaw[head]);
        let tie_yaw = head_pal_yaw.transform_point3(geom.strands[0].root_h);
        let tip_h = Vec3::new(-0.24, 0.0, -0.48);
        let tip_rigid_yaw = head_pal_yaw.transform_point3(tip_h);
        let (tip_out_yaw, _) = eval_hair_rigged_vertex_ref(
            &pal_yaw,
            joints,
            inv_binds,
            [0.1, 0.9, 0.0, 0.0],
            neutral[head].transform_point3(tip_h),
        );
        // Rigidly twisted tip swings out to `y â‰ˆ -0.21 m`; settled ponytail must come well back
        // toward center-of-back (closer to spine `y = 0` than even the rotated hair tie!).
        assert!(
            tip_out_yaw.y.abs() < tie_yaw.y.abs() + 0.01 && tip_out_yaw.y.abs() < tip_rigid_yaw.y.abs() - 0.08,
            "held head twist must settle ponytail downward toward center-of-back instead of staying pulled sideways: rigid_y={:.3}, tie_y={:.3}, out_y={:.3}",
            tip_rigid_yaw.y,
            tie_yaw.y,
            tip_out_yaw.y
        );
        // Sustained head-vs-chest twist must also hold static counter-twist in `s_meta[2].w`!
        let twist_held = Mat4::from_cols_array_2d(&pal_yaw[AVATAR_HAIR_PHYSICS as usize + 14]).z_axis.w;
        assert!(
            twist_held > 0.20,
            "held +60 deg yaw must keep counter-twist active so ribbon does not stay twisted with head: twist={twist_held:.3}"
        );

        // 2. Head TILT (45 deg sideways roll, held for 1.5 s): both upper-mid and lower ponytail
        //    must hang cleanly vertical under gravity instead of sticking out at the tilted angle!
        let mut rots_tilt = rig.local_rot.clone();
        rots_tilt[head] = Quat::from_rotation_x(45.0_f32.to_radians());
        let mut pal_tilt: Vec<[[f32; 4]; 4]> = rig
            .world_with(&rots_tilt, Vec3::ZERO, &base.local_pos, &base.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect();
        pal_tilt.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());
        let pose_tilt = HairPose::from_palette(&hrig, skel_to_world, &pal_tilt, Some(0.0));
        let mut phys_tilt = HairPhysics::default();
        for _ in 0..180 {
            phys_tilt.substep(&geom, &pose_tilt, &HairContacts::default(), h);
        }
        phys_tilt.write_hair_deform(&hrig, None, rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal_tilt);
        let head_pal_tilt = Mat4::from_cols_array_2d(&pal_tilt[head]);
        let tie_tilt = head_pal_tilt.transform_point3(geom.strands[0].root_h);
        let mid_h = Vec3::new(-0.18, 0.0, -0.22);
        let (mid_out, _) = eval_hair_rigged_vertex_ref(
            &pal_tilt,
            joints,
            inv_binds,
            [0.2, 0.8, 0.0, 0.0],
            neutral[head].transform_point3(mid_h),
        );
        let (tip_out, _) = eval_hair_rigged_vertex_ref(
            &pal_tilt,
            joints,
            inv_binds,
            [0.1, 0.9, 0.0, 0.0],
            neutral[head].transform_point3(tip_h),
        );
        // Lower half vector `(tip_out - mid_out)` must hang nearly straight down (`< 12 deg` off -Z)!
        let lower_dir = (tip_out - mid_out).normalize();
        assert!(
            lower_dir.z < -0.975 && (tip_out.y - tie_tilt.y).abs() < 0.085,
            "tilted head ponytail must hang naturally straight downward instead of sticking out at an angle: lower_dir={lower_dir:?}, lateral_offset={:.3} m",
            (tip_out.y - tie_tilt.y).abs()
        );
        // Cross-section edges (`Â±3 cm` left/right of ponytail) must stay nearly level (`|dz| < 1.5 cm`,
        // vs `4.2 cm` if left sheared at the 45 deg head tilt!) and unstretched!
        let (edge_l, _) = eval_hair_rigged_vertex_ref(
            &pal_tilt,
            joints,
            inv_binds,
            [0.1, 0.9, 0.0, 0.0],
            neutral[head].transform_point3(tip_h + Vec3::new(0.0, 0.03, 0.0)),
        );
        let (edge_r, _) = eval_hair_rigged_vertex_ref(
            &pal_tilt,
            joints,
            inv_binds,
            [0.1, 0.9, 0.0, 0.0],
            neutral[head].transform_point3(tip_h + Vec3::new(0.0, -0.03, 0.0)),
        );
        assert!(
            (edge_l.z - edge_r.z).abs() < 0.016 && (edge_l.distance(edge_r) - 0.06).abs() < 0.015,
            "tilted ponytail ribbon cross-section must level out smoothly without card stretch: dz={:.4}, width={:.4}",
            (edge_l.z - edge_r.z).abs(),
            edge_l.distance(edge_r)
        );
    }

    #[test]
    fn back_hair_never_warps_through_body_to_front_while_front_hair_hugs_breasts() {
        use super::super::hair_chest::{ChestMeshInput, fit_chest_surfaces};
        use aurora_assets::MeshFace;

        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let hrig = HairRig::new(rig).expect("hair rig");
        let erig = EnhancedRig::new(rig).expect("enhanced rig");
        let base = default_base(rig);
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let head = hrig.head;
        let chest = hrig.body_bones[1].unwrap();
        let pec_l = hrig.pec_l.unwrap();
        let pec_r = hrig.pec_r.unwrap();
        let chest_p0 = neutral[chest].w_axis.truncate();

        let (hair_skin, hair_bounds) = make_ponytail_and_bangs_skin(rig, &base);
        let mut geom = HairGeometry::measure(
            &hrig,
            rig,
            &base,
            std::iter::once(HairMeshInput {
                kind: HairKind::Rigged,
                skin: Some(&hair_skin),
                joint_bounds: Some(&hair_bounds),
                pick_faces: None,
                hidden_faces: 0,
                unrigged_to_head: None,
            }),
        );

        // Fit a realistic chest wall + teardrop breast body.
        let body_names = ["mChest", "LEFT_PEC", "RIGHT_PEC"];
        let body_indices = body_names.map(|n| rig.names[n]);
        let body_skin = SkinInfo {
            joint_names: body_names.map(String::from).to_vec(),
            inverse_bind: body_indices.map(|i| neutral[i].inverse()).to_vec(),
            ..Default::default()
        };
        let mut positions = Vec::new();
        let mut b_joints = Vec::new();
        let mut b_weights = Vec::new();
        for iy in -5..=5 {
            for iz in -5..=5 {
                let ny = iy as f32 / 5.5;
                let nz = iz as f32 / 5.5;
                let r2 = ny * ny + nz * nz;
                if r2 < 0.94 {
                    let p = chest_p0 + Vec3::new(0.012 + 0.088 * (1.0 - r2).sqrt(), ny * 0.145, 0.03 + nz * 0.18);
                    positions.push(p.to_array());
                    b_joints.push([0, 0, 0, 0]);
                    b_weights.push([1.0, 0.0, 0.0, 0.0]);
                }
            }
        }
        for (side, pec_j) in [pec_l, pec_r].into_iter().enumerate() {
            let sign_y = if side == 0 { 1.0f32 } else { -1.0f32 };
            let c = neutral[pec_j].w_axis.truncate() + Vec3::new(0.010, 0.0, -0.008);
            for iy in -5..=5 {
                for iz in -5..=5 {
                    let ny = iy as f32 / 5.2;
                    let nz = iz as f32 / 5.2;
                    let r2 = ny * ny + nz * nz;
                    if r2 < 0.96 {
                        let p = c + Vec3::new(0.070 * (1.0 - r2).sqrt(), ny * 0.055, nz * 0.054);
                        if (p.y - chest_p0.y) * sign_y > 0.008 {
                            positions.push(p.to_array());
                            b_joints.push([(side + 1) as u8, 0, 0, 0]);
                            b_weights.push([1.0, 0.0, 0.0, 0.0]);
                        }
                    }
                }
            }
        }
        let body_faces = [MeshFace {
            positions,
            normals: Vec::new(),
            uvs: Vec::new(),
            indices: Vec::new(),
            joints: b_joints,
            weights: b_weights,
            normalized_scale: None,
        }];
        let fit = fit_chest_surfaces(
            &hrig,
            rig,
            &neutral,
            std::iter::once(ChestMeshInput {
                skin: &body_skin,
                bounds: &[],
                faces: Some(&body_faces),
                sampled: None,
                hidden_faces: 0,
            }),
            None,
        );
        geom.wall_fit = fit.wall;
        geom.pec_fit = fit.pecs;

        let skel_to_world = Mat4::from_translation(Vec3::new(0.0, 0.0, 1.05));
        let inv_binds = [neutral[head].inverse(), neutral[chest].inverse(), Mat4::IDENTITY, Mat4::IDENTITY];
        let joints = [head, chest, 0, 0];
        let h = 1.0 / 120.0;

        // Test extreme poses that previously warped back hair through the body into the front:
        // 75 deg left/right head twists, 22 deg forward torso lean, and 30 deg downward head nod!
        for &(label, head_q, chest_q) in &[
            ("head yaw +75 deg", Quat::from_rotation_z(75.0_f32.to_radians()), Quat::IDENTITY),
            ("head yaw -75 deg", Quat::from_rotation_z(-75.0_f32.to_radians()), Quat::IDENTITY),
            ("chest lean +22 deg", Quat::IDENTITY, Quat::from_rotation_y(22.0_f32.to_radians())),
            ("head nod +30 deg", Quat::from_rotation_y(30.0_f32.to_radians()), Quat::IDENTITY),
        ] {
            let mut rots = rig.local_rot.clone();
            rots[head] = head_q;
            rots[chest] = chest_q;
            let mut pal: Vec<[[f32; 4]; 4]> = rig
                .world_with(&rots, Vec3::ZERO, &base.local_pos, &base.scale)
                .into_iter()
                .map(|m| m.to_cols_array_2d())
                .collect();
            pal.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());

            let shaped = build_hair_body_capsules(&hrig, Some(&erig), rig, &base, &geom, &pal);
            let front = chest_surface(&hrig, rig, &geom, &shaped, &pal).expect("chest surface");
            let mut contacts = HairContacts {
                front: Some(front),
                ..Default::default()
            };
            let mut slot = 0;
            for &idx in &[0usize, 1, 2, 3, 4, 5, 12] {
                if let Some((a_s, ra, b_s, rb)) = shaped[idx] {
                    contacts.capsules[slot] = AppendageCapsule {
                        a: skel_to_world.transform_point3(a_s),
                        b: skel_to_world.transform_point3(b_s),
                        vel_a: Vec3::ZERO,
                        vel_b: Vec3::ZERO,
                        radius: 0.5 * (ra + rb),
                        flags: 0,
                        active: true,
                    };
                    slot += 1;
                }
            }
            let pose = HairPose::from_palette(&hrig, skel_to_world, &pal, Some(0.0));
            let mut phys = HairPhysics::default();
            for _ in 0..160 {
                phys.substep(&geom, &pose, &contacts, h);
            }
            phys.write_hair_deform(&hrig, Some(&erig), rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal);

            let chest_fwd = front.rotation * Vec3::X;
            // Back-center, back-left, back-right, and waist-length back hair vertices MUST stay
            // behind the back/torso â€” NEVER warped forward through the body into the front!
            for &back_h in &[
                Vec3::new(-0.18, 0.0, -0.32),
                Vec3::new(-0.08, 0.09, -0.32),
                Vec3::new(-0.08, -0.09, -0.32),
                Vec3::new(-0.14, 0.06, -0.52),
                Vec3::new(-0.14, -0.06, -0.52),
            ] {
                let (out, _) = eval_hair_rigged_vertex_ref(
                    &pal,
                    joints,
                    inv_binds,
                    [0.2, 0.8, 0.0, 0.0],
                    neutral[head].transform_point3(back_h),
                );
                let depth_fwd = (out - front.origin).dot(chest_fwd);
                assert!(
                    depth_fwd < 0.05,
                    "[{label}] back hair {back_h:?} warped forward through body to front! depth_fwd={depth_fwd:.3} m, out={out:?}"
                );
            }
        }
    }

    #[test]
    fn hair_body_surface_map_eliminates_waist_and_back_ballooning_in_full_pipeline() {
        let lib = crate::scene::avatar::AvatarLibrary::load();
        let rig = &lib.rig;
        let erig = EnhancedRig::new(rig).expect("enhanced rig");
        let hrig = HairRig::new(rig).expect("hair rig");
        let base = SkeletonBase {
            local_pos: rig.local_pos.clone(),
            scale: rig.scale.clone(),
        };
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let head = hrig.head;
        let chest = hrig.body_bones[1].unwrap();
        let torso = hrig.body_bones[2].unwrap();
        let spine_neutral = LiveSpine::from_neutral(&hrig, &neutral).expect("neutral spine");

        // Bake a slender fitted BodySurfaceMap (`waist rx = 0.062 m`, `upper back rx = 0.072 m`, `neck rx = 0.044 m`).
        let mut radii = [[0.0f32; super::super::hair_chest::BODY_MAP_ANGLES]; super::super::hair_chest::BODY_MAP_SLICES];
        let mut slice_max_r = [0.0f32; super::super::hair_chest::BODY_MAP_SLICES];
        for iz in 0..super::super::hair_chest::BODY_MAP_SLICES {
            let u = iz as f32 / (super::super::hair_chest::BODY_MAP_SLICES - 1) as f32;
            let (rx, ry) = if u >= spine_neutral.knots[2] {
                (0.044f32, 0.044f32)
            } else if u >= spine_neutral.knots[1] {
                (0.072f32, 0.125f32)
            } else if u >= spine_neutral.knots[0] {
                (0.062f32, 0.095f32)
            } else {
                (0.088f32, 0.135f32)
            };
            for (it, radius) in radii[iz].iter_mut().enumerate() {
                let theta = -std::f32::consts::PI + (it as f32 + 0.5) * (TAU / super::super::hair_chest::BODY_MAP_ANGLES as f32);
                let r = (rx * theta.cos()).hypot(ry * theta.sin());
                *radius = r;
                slice_max_r[iz] = slice_max_r[iz].max(r);
            }
        }
        let body_map = Arc::new(BodySurfaceMap {
            collar: Box::default(),
            radii,
            centers: [[0.0, 0.0]; super::super::hair_chest::BODY_MAP_SLICES],
            slice_max_r,
            knots: spine_neutral.knots,
            spine_len: spine_neutral.spine_len,
            max_r: 0.140,
        });

        let mut geom = HairGeometry {
            skull_center_h: Vec3::new(0.01, 0.0, 0.055),
            skull_radii: Vec3::new(0.118, 0.108, 0.148),
            max_length: 0.60,
            active_mask: 0b0011_1111,
            wall_fit: Some(WallFit {
                offset: Vec3::new(0.012, 0.0, 0.025),
                radii: Vec3::new(0.072, 0.130, 0.185),
            }),
            body_map: Some(body_map.clone()),
            body_map_base: Some(42),
            ..Default::default()
        };
        for s in 0..HAIR_STRANDS {
            let root_h = geom.skull_center_h + ZONE_DEFAULT_ROOT_OFF[s];
            let hang_h = ZONE_DEFAULT_HANG[s].normalize();
            let seg = 0.60 / HAIR_LINKS as f32;
            geom.strands[s] = HairStrandGeom {
                active: true,
                zone_dir_h: ZONE_DIRS_H[s].normalize(),
                sharpness: ZONE_SHARPNESS[s],
                root_h,
                hang_h,
                total_length: 0.60,
                chain: ChainGeometry {
                    link_vecs: [hang_h * seg; HAIR_LINKS],
                    link_lens: [seg; HAIR_LINKS],
                    total_length: 0.60,
                    active_links: HAIR_LINKS,
                    from_mesh_bounds: true,
                },
                contact_span: 0.0,
            };
        }

        let skel_to_world = Mat4::from_translation(Vec3::new(0.0, 0.0, 1.0));
        let mut pal: Vec<[[f32; 4]; 4]> = neutral.iter().map(|m| m.to_cols_array_2d()).collect();
        pal.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());

        let shaped = build_hair_body_capsules(&hrig, Some(&erig), rig, &base, &geom, &pal);
        let front = chest_surface(&hrig, rig, &geom, &shaped, &pal);
        let live_spine = LiveSpine::from_palette(&hrig, &body_map, &pal).expect("live spine");
        let contacts = HairContacts {
            front,
            body_spine: Some(live_spine),
            ..Default::default()
        };
        let pose = HairPose::from_palette(&hrig, skel_to_world, &pal, Some(0.0));
        let mut phys = HairPhysics::default();
        for _ in 0..160 {
            phys.substep(&geom, &pose, &contacts, 1.0 / 120.0);
        }
        phys.write_hair_deform(&hrig, Some(&erig), rig, &base, &geom, skel_to_world, 1.0, 1.0, &mut pal);
        assert_eq!(pal[AVATAR_HAIR_PHYSICS as usize + 62][3][3], 43.0);

        // Long hair vertex sitting just 1.2 cm behind the slender 6.2 cm waist (`x = torso.x - 0.074 m`)
        // must hug closely without being shoved backward to `torso.x - 0.115 m` like the old capsules!
        let waist_pos = neutral[torso].w_axis.truncate();
        let hair_p = Vec3::new(waist_pos.x - 0.074, 0.0, waist_pos.z);
        let (out, _) = eval_hair_rigged_vertex_with_body_map_ref(
            &pal,
            Some(&body_map),
            [head, chest, 0, 0],
            [neutral[head].inverse(), neutral[chest].inverse(), Mat4::IDENTITY, Mat4::IDENTITY],
            [0.2, 0.8, 0.0, 0.0],
            hair_p,
        );
        let dist_behind_waist = waist_pos.x - out.x;
        assert!(
            (0.062..=0.095).contains(&dist_behind_waist),
            "back hair at waist must hug the fitted 6.2 cm waist (neither clipping inside nor ballooning past 9.5 cm): dist={dist_behind_waist:.4} m, out={out:?}"
        );
    }
}
