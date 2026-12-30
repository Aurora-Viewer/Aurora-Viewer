//! Enhanced avatar body physics (#1786): 3D non-inertial viscoelastic soft-tissue
//! dynamics with anatomical & world collisions for breasts (`LEFT_PEC`, `RIGHT_PEC`),
//! belly (`BELLY` on `mTorso`) and butt (`BUTT` on `mPelvis`).
//!
//! Client-side only; no simulator or protocol changes. Reads the same 33
//! wearable parameters as [`super::body_physics`] (`LLPhysicsMotion`,
//! `avatar_lad.xml` 10000–10032) and writes into the collision-volume
//! subspace and system-body `*_Driven` morphs.
//!
//! Physical model per fixed [`STEP`] (`1/120 s`):
//! - **Non-inertial bone kinematics (`SO(3)` + `R^3`)**: tracks `mChest`,
//!   `mTorso` and `mPelvis` linear acceleration `a_B`, body-frame angular
//!   velocity `ω_B` (exact quaternion logarithm) and angular acceleration `α_B`,
//!   driving each soft-tissue centre of mass `r = r_0 + u` with the exact
//!   classical inertial acceleration:
//!   `a_inertial = -a_B - α_B × r - ω_B × (ω_B × r) - 2 ω_B × v`,
//!   plus bilateral femoral (`mHipLeft` / `mHipRight`) inverted-pendulum gait
//!   and contralateral hip-sway coupling into `BUTT` so walking, running and
//!   dancing excite realistic 2×-step bounce and 1×-stride figure-8 sway even
//!   when the simulator translates the root at constant velocity.
//! - **3D pose-reoriented gravity**: standing upright matches the wearable's
//!   explicit `Gravity` sag (`Δg_pose = 0`, preserving sculpted standing shape);
//!   leaning, lying supine/prone/sideways or hanging inverted applies the exact
//!   reoriented gravity delta `Δg_pose = R_B^T g_world - R_{B,bind}^T g_world`.
//! - **Fung hyperelastic J-curve + critical-ratio Kelvin-Voigt viscoelasticity**:
//!   damping scales relative to critical damping `2 m ω_0` so soft tissue
//!   rebounds naturally without tuning-fork ringing, while progressive collagen
//!   recruitment (`1 + β s^2 + γ s^4`) and a `C^2` hyperbolic-tangent soft
//!   limiter decelerate smoothly before the `Max Effect` boundary. Integrated
//!   with unconditionally A-stable linearly-implicit symplectic Euler.
//! - **Full-body anatomical & solid world collisions**: Hunt-Crossley / Hertzian
//!   viscoelastic contact (`k δ^{3/2} + c(δ) v_impact`) with Poisson lateral &
//!   upward tissue bulge handles medial breast-breast cleavage contact, posed
//!   head/chin, upper arms, forearms, hands, thighs/knees, calves and feet
//!   (both self-pose and nearby avatars), plus solid non-phantom world objects
//!   and terrain.

use super::anim::{Rig, SkeletonBase};
use super::appendage_physics::{
    AppendageContacts, AppendageGeometry, AppendagePhysics, AppendagePose, AppendageRig, AppendageSimProbes, smoothstep,
};
use super::body_physics::TissueStrength;
use super::body_physics::{Behavior, Params, PhysicsRig, STEP};
use super::hair_physics::{HairContacts, HairGeometry, HairPhysics, HairPose, HairRig, HairSimProbes};
use glam::{Mat4, Quat, Vec3};
use std::time::Instant;

/// Continuous-time velocity smoothing time constant (s) at 120 Hz substepping:
/// passes footsteps, hops and spins cleanly while rejecting packet jitter.
const VELOCITY_TAU: f32 = 0.018;

/// Legacy driving conversion `2 * WORLD_TO_MODEL / JOINT_LOCAL_FACTOR^2 = 2/9`,
/// mapping m/s^2 acceleration × wearable `Gain` into symmetric `[-1, 1]` travel.
const ACCEL_TO_MODE: f32 = 2.0 * 100.0 / (30.0 * 30.0);

/// Amplify rotation and gait signals that a stationary pelvis would miss.
const BUTT_DRIVE_BOOST: f32 = 7.8;

/// Effective femoral inverted-pendulum arc lever (m) coupling hip swing into `BUTT`.
const BUTT_GAIT_LEVER: f32 = 1.30;

/// Heavier gluteal soft-tissue frequency factor (`~1.8–2.6 Hz` vs pectoral `~3–4 Hz`),
/// nearly doubling `1 / ω_0^2` dynamic travel with a natural gluteal bounce period.
const BUTT_FREQ_FACTOR: f32 = 0.72;

/// A common translation already drives both solvers. Scale its acceleration
/// by the change in spring stiffness (frequency squared), cancelling the
/// separate gait boost applied downstream. This includes the translational
/// part of the lumbar response so a shoulder bob cannot reverse the force.
const BUTT_TRANSLATION: f32 = BUTT_FREQ_FACTOR * BUTT_FREQ_FACTOR / BUTT_DRIVE_BOOST;

/// Pose-reorientation gravity scale in symmetric mode acceleration units (`s^-2`),
/// corresponding to 1g (`9.81 m/s^2`) across typical wearable natural frequencies.
const POSE_GRAVITY_SCALE: f32 = 28.0;

/// Aerodynamic velocity-drag scale (`m^-1`) and saturation in normalized travel,
/// so running or flying adds a gentle breeze lag without pinning against limits.
const AERO_DRAG_SCALE: f32 = 0.018;
const AERO_DRAG_CAP: f32 = 0.22;

/// Minimum effective spring parameter so `Spring = 0` wearables still have a
/// well-defined soft biological restoring compliance instead of drifting.
const MIN_SPRING: f32 = 1.5;
const FREQUENCY_SCALE: f32 = 1.12;

/// Subtle natural anatomical frequency asymmetry between left and right chest
/// (`±2.5%`), while static equilibrium sag stays mirror-symmetric at rest.
const LEFT_FREQ_FACTOR: f32 = 0.975;
const RIGHT_FREQ_FACTOR: f32 = 1.025;

/// Linear core fraction of the `C^2` asymptotic soft limiter (`[0, 1)`).
const SOFT_KNEE: f32 = 0.65;

/// Fung hyperelastic collagen stiffening coefficients (`k(s) = k_0 (1 + β s^2 + γ s^4)`).
const FUNG_BETA: f32 = 0.85;
const FUNG_GAMMA: f32 = 1.40;

/// Safety clamps on raw bone & collider kinematics against teleport / deformer spikes.
const MAX_LIN_ACCEL: f32 = 60.0;
const MAX_ANG_VEL: f32 = 25.0;
const MAX_ANG_ACCEL: f32 = 250.0;
const MAX_HIP_ACCEL: f32 = 85.0;
const MAX_COLLIDER_VEL: f32 = 12.0;
const MAX_MODE_VEL: f32 = 40.0;
const MAX_GAP: f64 = 1.0;
const MAX_JUMP: f32 = 10.0;

/// Shifts from collision-volume origin to soft-tissue centre of mass (m).
pub const PEC_COM_ANTERIOR: f32 = 0.035;
pub const BELLY_COM_ANTERIOR: f32 = 0.055;
pub const BUTT_COM_POSTERIOR: f32 = -0.060;

/// Driven morph unit displacements in bone-local metres (`avatar_lad.xml`).
const BREAST_IO_M_PER_WEIGHT: f32 = 0.026; // id 1201: range [-1.25, 1.25]
const BREAST_UD_M_PER_WEIGHT: f32 = 0.010; // id 1200: range [-3.0, 3.0]
const BREAST_LR_M_PER_WEIGHT: f32 = 0.030; // id 1207: range [-2.0, 2.0]
const BREAST_IO_MAX_WEIGHT: f32 = 1.25;
const BREAST_UD_MAX_WEIGHT: f32 = 3.0;
const BREAST_LR_MAX_WEIGHT: f32 = 2.0;
const BUTT_M_PER_WEIGHT: f32 = 0.050; // ids 1205, 1206: pos 0.05 m

/// Bounded viscoelastic contact-compression / lateral-yield travel caps (m).
const PEC_SQUISH_MAX_M: f32 = 0.022;
const BELLY_SQUISH_X_MAX_M: f32 = 0.026;
const BELLY_SWAY_Y_MAX_M: f32 = 0.030;
const BUTT_SQUISH_X_MAX_M: f32 = 0.030;

/// Clean settling thresholds around static equilibrium when bone forcing stops.
const SETTLE_POS_EPS: f32 = 1.5e-4;
const SETTLE_VEL_EPS: f32 = 8.0e-4;
const SETTLE_DRIVE_EPS: f32 = 2.0e-2;

/// Maximum simultaneous external colliders tracked per soft-tissue target.
pub const MAX_TARGET_CONTACTS: usize = 4;
/// Maximum simultaneous GPU soft-contact mesh indenters packed per skeleton (after the four header matrices).
pub const MAX_SOFT_INDENTERS: usize = 6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ContactSource {
    #[default]
    Terrain,
    Object(uuid::Uuid),
    Limb(uuid::Uuid, u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum IndenterKey {
    Surface(ContactSource, usize),
    Limb(ContactSource),
    OwnLimb(u8),
    Cleavage(usize),
}

#[derive(Clone, Copy, Debug)]
struct SoftIndenter {
    key: IndenterKey,
    score: f32,
    a: Vec3,
    r_or_patch: f32,
    b_or_n: Vec3,
    kind: f32,
    mask: [f32; 4],
    bulge: f32,
    // Compression of the unyielded tissue proxy in metres.
    compression: f32,
    inv_rim: f32,
}

impl SoftIndenter {
    /// Blend the broad breast response in only after a world surface takes load.
    /// Use the filtered depth so a held or releasing contact has the same timing
    /// as its ordinary indentation. Fingers and medial contacts keep their shape.
    fn breast_press(&self) -> f32 {
        if !matches!(self.key, IndenterKey::Surface(_, 0 | 1)) {
            return 0.0;
        }
        let ease = |x: f32| {
            let t = x.clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        // A high-curvature support has a smaller load-bearing patch. Keep the
        // full shelf response on flat surfaces and on sufficiently large spheres.
        let curvature = if self.kind == 3.0 {
            0.30 + 0.70 * ease((self.r_or_patch - 0.065) / 0.10)
        } else {
            1.0
        };
        curvature * ease((self.compression - 0.014) / 0.022) * ease((self.r_or_patch - 0.040) / 0.045)
    }
}

#[derive(Clone, Debug, Default)]
struct SoftContacts {
    visible: Vec<SoftIndenter>,
    last_t: Option<f64>,
}

impl SoftContacts {
    fn update(&mut self, candidates: &mut Vec<SoftIndenter>, t: f64) {
        // Bound catch-up after a skipped pose. Every new slot starts with zero pressure.
        let dt = self.last_t.replace(t).map_or(STEP, |last| (t - last).clamp(0.0, 0.05) as f32);
        let attack = 1.0 - (-dt / 0.055).exp();
        let release = 1.0 - (-dt / 0.065).exp();
        let follow = 1.0 - (-dt / 0.028).exp();
        if candidates.len() > MAX_SOFT_INDENTERS {
            // A few millimetres of hysteresis keep nearly tied contacts from
            // repeatedly stealing the last slot as their scores cross.
            for new in candidates.iter_mut() {
                if self.visible.iter().any(|old| old.key == new.key) {
                    new.score += 0.003;
                }
            }
            candidates.sort_by(|a, b| b.score.total_cmp(&a.score));
        }
        candidates.truncate(MAX_SOFT_INDENTERS);
        self.visible.retain_mut(|old| {
            // A different plane on the same prim (e.g. across a corner) crossfades
            // independently instead of rotating a live indentation through the skin.
            let matched = candidates.iter().position(|new| {
                old.key == new.key
                    && old.kind == new.kind
                    && old.a.distance_squared(new.a) < 0.20 * 0.20
                    && (old.kind == 2.0 || old.b_or_n.dot(new.b_or_n) > 0.5)
            });
            if let Some(i) = matched {
                let new = candidates.remove(i);
                old.a = old.a.lerp(new.a, follow);
                old.b_or_n = old.b_or_n.lerp(new.b_or_n, follow);
                if old.kind != 2.0 {
                    old.b_or_n = old.b_or_n.normalize_or(new.b_or_n);
                }
                old.r_or_patch += (new.r_or_patch - old.r_or_patch) * follow;
                old.bulge += (new.bulge - old.bulge) * follow;
                old.compression += (new.compression - old.compression) * follow;
                old.inv_rim += (new.inv_rim - old.inv_rim) * follow;
                for (w, target) in old.mask.iter_mut().zip(new.mask) {
                    *w += (target - *w) * if target > *w { attack } else { release };
                }
                true
            } else {
                for w in &mut old.mask {
                    *w *= 1.0 - release;
                }
                old.mask.iter().any(|&w| w > 0.005)
            }
        });
        for mut new in candidates.drain(..).take(MAX_SOFT_INDENTERS - self.visible.len()) {
            for w in &mut new.mask {
                *w *= attack;
            }
            self.visible.push(new);
        }
    }
}

// Fade over the last 12 mm of the broad-phase contact band.
fn contact_weight(depth: f32) -> f32 {
    let x = (depth / 0.012).clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// One external collider (solid world surface, terrain, or nearby avatar limb)
/// expressed in the target soft-tissue's parent-bone orthonormal local frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalContact {
    pub source: ContactSource,
    /// Actual limb axis in parent-bone metres, for the GPU contact footprint.
    pub segment: Option<[Vec3; 2]>,
    /// Sample offset from the tissue center in parent-bone metres.
    pub tissue_offset: Vec3,
    /// Closest surface point (if `planar`) or capsule-axis point (if `!planar`) in parent-bone metres.
    pub point: Vec3,
    /// Outward unit normal in parent-bone space pointing from collider toward soft tissue.
    pub normal: Vec3,
    /// Collider linear velocity at the contact point in parent-bone space (`m/s`).
    pub velocity: Vec3,
    /// Contact threshold distance (`r_tissue` for planar surfaces, `r_tissue + r_capsule` for limbs).
    pub radius: f32,
    /// Collider surface curvature / capsule radius in metres (`> 0` for spheres, round prims, and capsules; `0` for flat planes).
    pub shape_radius: f32,
    /// Tangential flat-patch half-extent in metres for planar surfaces (`> 0` for boxes/walls/terrain).
    pub patch_extent: f32,
    /// `true` for world/terrain surfaces; `false` for radial limb capsules/spheres.
    pub planar: bool,
    pub active: bool,
}

/// Up to [`MAX_TARGET_CONTACTS`] external contacts for each of `[pec_l, pec_r, belly, butt]`.
pub type ExternalContacts = [[LocalContact; MAX_TARGET_CONTACTS]; 4];

/// Skeleton indices and bind-pose reference data resolved once for Enhanced mode.
#[derive(Clone, Debug)]
pub struct EnhancedRig {
    /// `[mChest, mTorso, mPelvis]`
    pub bones: [usize; 3],
    pub pec_l: usize,
    pub pec_r: usize,
    pub belly: usize,
    pub butt: usize,
    pub pelvis_vol: Option<usize>,
    /// Bind-pose upright world-down (`(0, 0, -1)`) in each reference bone's local frame.
    pub bind_down: [Vec3; 3],
    pub head: Option<HeadChain>,
    pub arm_l: Option<ArmChain>,
    pub arm_r: Option<ArmChain>,
    pub leg_l: Option<LegChain>,
    pub leg_r: Option<LegChain>,
    pub collar_l: Option<usize>,
    pub collar_r: Option<usize>,
    /// 24-bit-per-float bitmask of trunk/soft-tissue skeleton joints (`mPelvis`,
    /// `mTorso`, `mChest`, `mSpine*`, `LEFT_PEC`, `RIGHT_PEC`, `BELLY`, `BUTT`,
    /// etc.), excluding arms, hands, collars, head/neck and legs so limb meshes
    /// never squish when entering a torso soft-tissue zone.
    pub trunk_joint_mask: [[f32; 4]; 4],
    /// Resolved Bento ear (`mFaceEar1..2`) and tail (`mTail1..6`) chain joints.
    pub appendages: Option<AppendageRig>,
    /// Resolved head & body un-skinning rig for GPU weight-transfer hair physics.
    pub hair: Option<HairRig>,
}

#[derive(Clone, Copy, Debug)]
pub struct HeadChain {
    pub neck: Option<usize>,
    pub head: usize,
    pub skull: Option<usize>,
    pub head_vol: Option<usize>,
    pub face_chin: Option<usize>,
    pub face_nose: Option<usize>,
    pub face_forehead: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
pub struct FingerBones {
    pub joints: [usize; 3],
    pub tip_offset: Vec3,
    pub base_radius: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct ArmChain {
    pub shoulder: usize,
    pub elbow: usize,
    pub wrist: Option<usize>,
    pub hand_tip: Option<usize>,
    pub upper_vol: Option<usize>,
    pub lower_vol: Option<usize>,
    pub hand_vol: Option<usize>,
    pub fingers: Option<[FingerBones; 5]>,
}

#[derive(Clone, Copy, Debug)]
pub struct LegChain {
    pub hip: usize,
    pub knee: usize,
    pub ankle: Option<usize>,
    pub foot: Option<usize>,
    pub toe: Option<usize>,
    pub thigh_vol: Option<usize>,
    pub calf_vol: Option<usize>,
    pub foot_vol: Option<usize>,
}

impl EnhancedRig {
    pub fn new(rig: &Rig) -> Option<Self> {
        let joint = |n: &str| rig.names.get(n).copied();
        let chest = joint("mChest")?;
        let pelvis = joint("mPelvis")?;
        let torso = joint("mTorso").unwrap_or(pelvis);
        let bones = [chest, torso, pelvis];

        let pec_l = joint("LEFT_PEC")?;
        let pec_r = joint("RIGHT_PEC")?;
        let belly = joint("BELLY")?;
        let butt = joint("BUTT")?;

        let bind_world = rig.world_with(&rig.local_rot, Vec3::ZERO, &rig.local_pos, &rig.scale);
        let bind_down = bones.map(|b| {
            let (_, rot, _) = bind_world[b].to_scale_rotation_translation();
            rot.inverse() * Vec3::NEG_Z
        });

        let head = joint("mHead").map(|h| HeadChain {
            neck: joint("mNeck"),
            head: h,
            skull: joint("mSkull"),
            head_vol: joint("HEAD"),
            face_chin: joint("mFaceChin"),
            face_nose: joint("mFaceNoseCenter"),
            face_forehead: joint("mFaceForeheadCenter"),
        });

        let resolve_fingers = |side: &str, sign_y: f32| -> Option<[FingerBones; 5]> {
            let f = |prefix: &str, tip_offset: Vec3, base_radius: f32| -> Option<FingerBones> {
                Some(FingerBones {
                    joints: [
                        joint(&format!("{prefix}1{side}"))?,
                        joint(&format!("{prefix}2{side}"))?,
                        joint(&format!("{prefix}3{side}"))?,
                    ],
                    tip_offset,
                    base_radius,
                })
            };
            Some([
                f("mHandThumb", Vec3::new(0.015, sign_y * 0.025, 0.0), 0.0088)?,
                f("mHandIndex", Vec3::new(0.011, sign_y * 0.025, -0.004), 0.0076)?,
                f("mHandMiddle", Vec3::new(-0.002, sign_y * 0.033, -0.006), 0.0080)?,
                f("mHandRing", Vec3::new(-0.010, sign_y * 0.028, -0.006), 0.0074)?,
                f("mHandPinky", Vec3::new(-0.013, sign_y * 0.016, -0.004), 0.0064)?,
            ])
        };

        let arm_l = match (joint("mShoulderLeft"), joint("mElbowLeft")) {
            (Some(shoulder), Some(elbow)) => Some(ArmChain {
                shoulder,
                elbow,
                wrist: joint("mWristLeft"),
                hand_tip: joint("mHandMiddle3Left").or_else(|| joint("mHandMiddle1Left")),
                upper_vol: joint("L_UPPER_ARM"),
                lower_vol: joint("L_LOWER_ARM"),
                hand_vol: joint("L_HAND"),
                fingers: resolve_fingers("Left", 1.0),
            }),
            _ => None,
        };
        let arm_r = match (joint("mShoulderRight"), joint("mElbowRight")) {
            (Some(shoulder), Some(elbow)) => Some(ArmChain {
                shoulder,
                elbow,
                wrist: joint("mWristRight"),
                hand_tip: joint("mHandMiddle3Right").or_else(|| joint("mHandMiddle1Right")),
                upper_vol: joint("R_UPPER_ARM"),
                lower_vol: joint("R_LOWER_ARM"),
                hand_vol: joint("R_HAND"),
                fingers: resolve_fingers("Right", -1.0),
            }),
            _ => None,
        };

        let leg_l = match (joint("mHipLeft"), joint("mKneeLeft")) {
            (Some(hip), Some(knee)) => Some(LegChain {
                hip,
                knee,
                ankle: joint("mAnkleLeft"),
                foot: joint("mFootLeft"),
                toe: joint("mToeLeft"),
                thigh_vol: joint("L_UPPER_LEG"),
                calf_vol: joint("L_LOWER_LEG"),
                foot_vol: joint("L_FOOT"),
            }),
            _ => None,
        };
        let leg_r = match (joint("mHipRight"), joint("mKneeRight")) {
            (Some(hip), Some(knee)) => Some(LegChain {
                hip,
                knee,
                ankle: joint("mAnkleRight"),
                foot: joint("mFootRight"),
                toe: joint("mToeRight"),
                thigh_vol: joint("R_UPPER_LEG"),
                calf_vol: joint("R_LOWER_LEG"),
                foot_vol: joint("R_FOOT"),
            }),
            _ => None,
        };

        const TRUNK_JOINTS: &[&str] = &[
            "mPelvis",
            "PELVIS",
            "BUTT",
            "mGroin",
            "mSpine1",
            "mSpine2",
            "mTorso",
            "BELLY",
            "LEFT_HANDLE",
            "RIGHT_HANDLE",
            "LOWER_BACK",
            "mSpine3",
            "mSpine4",
            "mChest",
            "CHEST",
            "LEFT_PEC",
            "RIGHT_PEC",
            "UPPER_BACK",
        ];
        let mut mask_words = [0u32; 16];
        for &name in TRUNK_JOINTS {
            if let Some(j) = joint(name).filter(|&j| j < 208) {
                mask_words[j / 24] |= 1u32 << (j % 24);
            }
        }
        let mut trunk_joint_mask: [[f32; 4]; 4] = std::array::from_fn(|col| std::array::from_fn(|row| mask_words[col * 4 + row] as f32));

        // The final column is outside the 208-bit trunk mask. Store the four
        // proximal-thigh joint IDs there for a smooth transition at the crease.
        trunk_joint_mask[3] = ["mHipLeft", "mHipRight", "L_UPPER_LEG", "R_UPPER_LEG"].map(|name| joint(name).map_or(-1.0, |j| j as f32));
        Some(Self {
            bones,
            pec_l,
            pec_r,
            belly,
            butt,
            pelvis_vol: joint("PELVIS"),
            bind_down,
            head,
            arm_l,
            arm_r,
            leg_l,
            leg_r,
            collar_l: joint("mCollarLeft"),
            collar_r: joint("mCollarRight"),
            trunk_joint_mask,
            appendages: AppendageRig::new(rig),
            hair: HairRig::new(rig),
        })
    }
}

/// Posed anatomical & external collision context extracted for an avatar frame.
#[derive(Clone, Copy, Debug)]
pub struct PoseContext {
    /// Shaped rest levers in parent-bone local metres (`[pec_l, pec_r, belly, butt]`).
    pub levers: [Vec3; 4],
    /// Shaped soft-tissue sphere radii `[pec_l, pec_r, belly, butt]` (m).
    pub radii: [f32; 4],
    /// Sub-skin anterior/posterior depths `[pec_l, pec_r, belly, butt]` (m).
    pub skin_depths: [f32; 4],
    /// Orthonormal skeleton-space poses `(pos, rot)` of `[mChest, mTorso, mPelvis]`.
    pub bone_skel: [(Vec3, Quat); 3],
    /// Neutral relaxed-arm horizontal clearances to `[pec, belly, butt]` per side (m).
    pub neutral_arm_clear: [f32; 2],
    pub neutral_arm_belly_clear: [f32; 2],
    pub neutral_arm_butt_clear: [f32; 2],
    /// Posed head capsule `[chin_neck, cranium]` in skeleton space and cranium radius (m).
    pub head_skel: Option<[Vec3; 2]>,
    /// Posed Bento facial landmarks `[chin_tip, nose_tip, forehead]` in skeleton space.
    pub head_face_skel: Option<[Vec3; 3]>,
    pub head_radius: f32,
    /// Posed arm chains `[shoulder, elbow, wrist, hand_tip]` in skeleton space.
    pub arm_l_skel: Option<[Vec3; 4]>,
    pub arm_r_skel: Option<[Vec3; 4]>,
    pub arm_radii: [f32; 2],
    pub forearm_radii: [f32; 2],
    pub hand_radii: [f32; 2],
    pub palm_radii: [f32; 2],
    /// All 5 Bento fingers per hand (`[Thumb, Index, Middle, Ring, Pinky]`), each `[knuckle, pip, tip]`.
    pub fingers_l_skel: Option<[[Vec3; 3]; 5]>,
    pub fingers_r_skel: Option<[[Vec3; 3]; 5]>,
    pub finger_radii: [[f32; 5]; 2],
    /// Posed leg chains `[hip, knee, ankle, foot_tip]` in skeleton space.
    pub leg_l_skel: Option<[Vec3; 4]>,
    pub leg_r_skel: Option<[Vec3; 4]>,
    /// Shaped `[thigh, calf, foot]` capsule radii per leg `[left, right]` (m).
    pub leg_radii: [[f32; 3]; 2],
    /// Unit thigh directions `(knee - hip)` in `mPelvis` local space (`[left, right]`).
    pub thigh_pelvis: [Vec3; 2],
    /// External solid world-object, terrain, and nearby-avatar contacts per target.
    pub contacts: ExternalContacts,
}

impl Default for PoseContext {
    fn default() -> Self {
        Self {
            levers: [Vec3::ZERO; 4],
            radii: [0.06, 0.06, 0.09, 0.095],
            skin_depths: [0.024, 0.024, 0.024, 0.032],
            bone_skel: [(Vec3::ZERO, Quat::IDENTITY); 3],
            neutral_arm_clear: [0.16; 2],
            neutral_arm_belly_clear: [0.20; 2],
            neutral_arm_butt_clear: [0.18; 2],
            head_skel: None,
            head_face_skel: None,
            head_radius: 0.072,
            arm_l_skel: None,
            arm_r_skel: None,
            arm_radii: [0.042; 2],
            forearm_radii: [0.031; 2],
            hand_radii: [0.024; 2],
            palm_radii: [0.020; 2],
            fingers_l_skel: None,
            fingers_r_skel: None,
            finger_radii: [[0.0088, 0.0076, 0.0080, 0.0074, 0.0064]; 2],
            leg_l_skel: None,
            leg_r_skel: None,
            leg_radii: [[0.060, 0.042, 0.028]; 2],
            thigh_pelvis: [Vec3::NEG_Z; 2],
            contacts: [[LocalContact::default(); MAX_TARGET_CONTACTS]; 4],
        }
    }
}

/// Shaped rest levers and soft-tissue radii `[pec_l, pec_r, belly, butt]`,
/// shared with scene-space world/avatar contact queries.
pub fn shaped_targets(erig: &EnhancedRig, rig: &Rig, base: &SkeletonBase) -> ([Vec3; 4], [f32; 4]) {
    let scale_of = |j: usize| {
        base.scale
            .get(j)
            .copied()
            .unwrap_or_else(|| rig.scale.get(j).copied().unwrap_or(Vec3::ONE))
    };
    let pos_of = |j: usize| {
        base.local_pos
            .get(j)
            .copied()
            .unwrap_or_else(|| rig.local_pos.get(j).copied().unwrap_or(Vec3::ZERO))
    };

    let chest_scale = scale_of(erig.bones[0]);
    let torso_scale = scale_of(erig.bones[1]);
    let pelvis_scale = scale_of(erig.bones[2]);

    let pec_l_rest = pos_of(erig.pec_l) * chest_scale + Vec3::new(PEC_COM_ANTERIOR, 0.0, 0.0);
    let pec_r_rest = pos_of(erig.pec_r) * chest_scale + Vec3::new(PEC_COM_ANTERIOR, 0.0, 0.0);
    let belly_rest = pos_of(erig.belly) * torso_scale + Vec3::new(BELLY_COM_ANTERIOR, 0.0, 0.0);
    let butt_rest = pos_of(erig.butt) * pelvis_scale + Vec3::new(BUTT_COM_POSTERIOR, 0.0, 0.0);

    let pec_radius = |j: usize| {
        let s = scale_of(j);
        let mean = (s.x.abs() + s.y.abs() + s.z.abs()) / 3.0;
        (mean * 1.15).clamp(0.045, 0.095)
    };
    let belly_s = scale_of(erig.belly);
    let belly_r = ((belly_s.x.abs() + belly_s.y.abs()) * 0.42).clamp(0.065, 0.135);
    let butt_s = scale_of(erig.butt);
    let butt_r = (((butt_s.x.abs() + butt_s.y.abs() + butt_s.z.abs()) / 3.0) * 0.95).clamp(0.075, 0.150);

    let levers = [pec_l_rest, pec_r_rest, belly_rest, butt_rest];
    let radii = [pec_radius(erig.pec_l), pec_radius(erig.pec_r), belly_r, butt_r];
    (levers, radii)
}

/// Exact sub-skin depths `[pec_l, pec_r, belly, butt]` (m) from `shaped_targets`
/// centres of mass (`levers`) to the rendered outer skin surface, used for
/// world-object & terrain triangle collisions so prims/meshes deflect soft
/// tissue right upon touching the visible skin (zero early air-gap push).
pub fn world_skin_depths(erig: &EnhancedRig, rig: &Rig, base: &SkeletonBase) -> [f32; 4] {
    let scale_of = |j: usize| {
        base.scale
            .get(j)
            .copied()
            .unwrap_or_else(|| rig.scale.get(j).copied().unwrap_or(Vec3::ONE))
    };
    let pec_skin = |j: usize| {
        let s = scale_of(j);
        let mean = (s.x.abs() + s.y.abs() + s.z.abs()) / 3.0;
        (mean * 0.42).clamp(0.020, 0.036)
    };
    let belly_s = scale_of(erig.belly);
    let belly_skin = (belly_s.x.abs() * 0.26).clamp(0.018, 0.038);
    // `Butt Size` (`avatar_lad.xml` id=151) expands `PELVIS` rather than `BUTT`.
    let pelvis_extra = erig
        .pelvis_vol
        .map(|pv| ((scale_of(pv).x.abs() - 0.12).max(0.0) * 1.15).min(0.032))
        .unwrap_or(0.0);
    let butt_s = scale_of(erig.butt);
    let butt_skin = (((butt_s.x.abs() + butt_s.y.abs()) * 0.5) * 0.30).clamp(0.026, 0.042) + pelvis_extra;
    [pec_skin(erig.pec_l), pec_skin(erig.pec_r), belly_skin, butt_skin]
}

/// Directional skin-surface distance from `levers[target]` along `dir_bone` (in
/// parent-bone local space), matching `world_skin_depths` along the outward
/// anterior/posterior skin normal (`+X` chest/belly, `-X` butt) and `0.86 * radii`
/// tangentially so narrow fingers and limbs touch flush on the visible skin.
#[inline]
pub fn directional_skin_radius(target: usize, dir_bone: Vec3, skin_depths: [f32; 4], radii: [f32; 4]) -> f32 {
    let len_sq = dir_bone.length_squared();
    let r_front = skin_depths[target].max(0.016);
    let r_side = (0.86 * radii[target]).max(r_front);
    if len_sq <= 1e-8 {
        return r_front;
    }
    let d = dir_bone / len_sq.sqrt();
    let axial = if target == 3 { -d.x } else { d.x };
    let r_ax = if axial >= 0.0 {
        r_front
    } else {
        (0.70 * radii[target]).max(r_front)
    };
    let ax2 = axial * axial;
    let tr2 = (1.0 - ax2).max(0.0);
    let denom = (ax2 / (r_ax * r_ax) + tr2 / (r_side * r_side)).sqrt().max(1e-4);
    1.0 / denom
}

impl PoseContext {
    #[cfg(test)]
    pub fn from_palette(erig: &EnhancedRig, rig: &Rig, base: &SkeletonBase, palette: &[[[f32; 4]; 4]]) -> Self {
        Self::from_palette_with_contacts(erig, rig, base, palette, Default::default())
    }

    pub fn from_palette_with_contacts(
        erig: &EnhancedRig,
        rig: &Rig,
        base: &SkeletonBase,
        palette: &[[[f32; 4]; 4]],
        contacts: ExternalContacts,
    ) -> Self {
        let scale_of = |j: usize| {
            base.scale
                .get(j)
                .copied()
                .unwrap_or_else(|| rig.scale.get(j).copied().unwrap_or(Vec3::ONE))
        };
        let pos_of = |j: usize| {
            base.local_pos
                .get(j)
                .copied()
                .unwrap_or_else(|| rig.local_pos.get(j).copied().unwrap_or(Vec3::ZERO))
        };

        let (levers, radii) = shaped_targets(erig, rig, base);
        let skin_depths = world_skin_depths(erig, rig, base);
        let chest_scale = scale_of(erig.bones[0]);

        let bone_pose = |j: usize| -> (Vec3, Quat) {
            palette
                .get(j)
                .map(|m| {
                    let (_, rot, trans) = Mat4::from_cols_array_2d(m).to_scale_rotation_translation();
                    if trans.is_finite() && rot.is_finite() {
                        (trans, rot.normalize())
                    } else {
                        (Vec3::ZERO, Quat::IDENTITY)
                    }
                })
                .unwrap_or((Vec3::ZERO, Quat::IDENTITY))
        };
        let bone_skel = erig.bones.map(bone_pose);

        let pt_skel = |j: usize| -> Option<Vec3> {
            let m = palette.get(j)?;
            let p = Vec3::new(m[3][0], m[3][1], m[3][2]);
            p.is_finite().then_some(p)
        };

        let head_radius = erig
            .head
            .and_then(|h| h.head_vol)
            .map(|v| {
                let s = scale_of(v);
                (((s.x.abs() + s.y.abs() + s.z.abs()) / 3.0) * 0.72).clamp(0.062, 0.088)
            })
            .unwrap_or(0.072);

        let xform_skel = |j: usize, off: Vec3| -> Option<Vec3> {
            let m = Mat4::from_cols_array_2d(palette.get(j)?);
            let p = m.transform_point3(off);
            p.is_finite().then_some(p)
        };

        let head_skel = erig.head.and_then(|h| {
            let m = Mat4::from_cols_array_2d(palette.get(h.head)?);
            let head_pos = Vec3::new(m.w_axis.x, m.w_axis.y, m.w_axis.z);
            if !head_pos.is_finite() {
                return None;
            }
            let chin = m.transform_point3(Vec3::new(0.055, 0.0, -0.030));
            let base_pt = match h.neck.and_then(pt_skel) {
                Some(neck_pos) => neck_pos.lerp(chin, 0.65),
                None => chin,
            };
            let cranium = h
                .skull
                .and_then(pt_skel)
                .unwrap_or_else(|| m.transform_point3(Vec3::new(0.020, 0.0, 0.075)));
            (base_pt.is_finite() && cranium.is_finite()).then_some([base_pt, cranium])
        });

        let head_face_skel = erig.head.and_then(|h| {
            let chin = h
                .face_chin
                .and_then(|cj| xform_skel(cj, Vec3::new(0.021, 0.0, -0.018)))
                .or_else(|| xform_skel(h.head, Vec3::new(0.070, 0.0, -0.045)))?;
            let nose = h
                .face_nose
                .and_then(|nj| xform_skel(nj, Vec3::new(0.025, 0.0, 0.0)))
                .or_else(|| xform_skel(h.head, Vec3::new(0.115, 0.0, 0.025)))?;
            let forehead = h
                .face_forehead
                .and_then(|fj| xform_skel(fj, Vec3::new(0.030, 0.0, 0.0)))
                .or_else(|| xform_skel(h.head, Vec3::new(0.095, 0.0, 0.065)))?;
            Some([chin, nose, forehead])
        });

        let arm_radius = |arm: Option<ArmChain>| {
            arm.and_then(|a| a.upper_vol)
                .map(|v| {
                    let s = scale_of(v);
                    (0.5 * (s.x.abs() + s.z.abs()) * 0.86).clamp(0.034, 0.054)
                })
                .unwrap_or(0.042)
        };
        let arm_radii = [arm_radius(erig.arm_l), arm_radius(erig.arm_r)];
        let forearm_radius = |arm: Option<ArmChain>| {
            arm.and_then(|a| a.lower_vol)
                .map(|v| {
                    let s = scale_of(v);
                    (0.5 * (s.x.abs() + s.z.abs()) * 0.80).clamp(0.025, 0.040)
                })
                .unwrap_or(0.031)
        };
        let forearm_radii = [forearm_radius(erig.arm_l), forearm_radius(erig.arm_r)];
        let hand_radius = |arm: Option<ArmChain>| {
            arm.and_then(|a| a.hand_vol)
                .map(|v| {
                    let s = scale_of(v);
                    (0.5 * (s.x.abs() + s.z.abs()) * 0.62).clamp(0.020, 0.032)
                })
                .unwrap_or(0.024)
        };
        let hand_radii = [hand_radius(erig.arm_l), hand_radius(erig.arm_r)];
        let palm_radii = [
            (hand_radii[0] * 0.82).clamp(0.017, 0.025),
            (hand_radii[1] * 0.82).clamp(0.017, 0.025),
        ];
        let finger_radii_of = |arm: Option<ArmChain>, palm_r: f32| -> [f32; 5] {
            let scale_f = (palm_r / 0.020).clamp(0.80, 1.25);
            match arm.and_then(|a| a.fingers) {
                Some(fs) => fs.map(|f| f.base_radius * scale_f),
                None => [0.0088, 0.0076, 0.0080, 0.0074, 0.0064].map(|r| r * scale_f),
            }
        };
        let finger_radii = [
            finger_radii_of(erig.arm_l, palm_radii[0]),
            finger_radii_of(erig.arm_r, palm_radii[1]),
        ];
        let fingers_skel_of = |arm: Option<ArmChain>| -> Option<[[Vec3; 3]; 5]> {
            let fs = arm?.fingers?;
            let mut out = [[Vec3::ZERO; 3]; 5];
            for (i, fb) in fs.iter().enumerate() {
                out[i] = [
                    pt_skel(fb.joints[0])?,
                    pt_skel(fb.joints[1])?,
                    xform_skel(fb.joints[2], fb.tip_offset)?,
                ];
            }
            Some(out)
        };

        // Neutral relaxed-side arm hangs vertically (`-Z`) from the shoulder pivot.
        let shoulder_xy_chest = |collar: Option<usize>, arm: Option<ArmChain>, fallback_y: f32| -> (f32, f32) {
            if let (Some(c), Some(a)) = (collar, arm) {
                let c_pos = pos_of(c) * chest_scale;
                let s_pos = c_pos + pos_of(a.shoulder) * scale_of(c);
                (s_pos.x, s_pos.y)
            } else {
                (-0.021, fallback_y)
            }
        };
        let sh_xy = [
            shoulder_xy_chest(erig.collar_l, erig.arm_l, 0.164),
            shoulder_xy_chest(erig.collar_r, erig.arm_r, -0.164),
        ];
        let horiz_dist = |target: Vec3, (sx, sy): (f32, f32)| -> f32 {
            let dx = target.x - sx;
            let dy = target.y - sy;
            (dx * dx + dy * dy).sqrt().max(0.08)
        };
        let neutral_arm_clear = [horiz_dist(levers[0], sh_xy[0]), horiz_dist(levers[1], sh_xy[1])];
        let neutral_arm_belly_clear = [
            horiz_dist(levers[2], (sh_xy[0].0 - 0.015, sh_xy[0].1)).max(0.14),
            horiz_dist(levers[2], (sh_xy[1].0 - 0.015, sh_xy[1].1)).max(0.14),
        ];
        let neutral_arm_butt_clear = [
            horiz_dist(levers[3], (sh_xy[0].0 - 0.015, sh_xy[0].1)).max(0.14),
            horiz_dist(levers[3], (sh_xy[1].0 - 0.015, sh_xy[1].1)).max(0.14),
        ];

        let arm_chain_skel = |arm: Option<ArmChain>, sign_y: f32| -> Option<[Vec3; 4]> {
            let a = arm?;
            let s = pt_skel(a.shoulder)?;
            let e = pt_skel(a.elbow)?;
            let (w, tip) = match a.wrist {
                Some(wj) => {
                    let wm = Mat4::from_cols_array_2d(palette.get(wj)?);
                    let w_pt = Vec3::new(wm.w_axis.x, wm.w_axis.y, wm.w_axis.z);
                    if !w_pt.is_finite() {
                        return None;
                    }
                    let tip_pt = a
                        .hand_tip
                        .and_then(pt_skel)
                        .unwrap_or_else(|| wm.transform_point3(Vec3::new(0.012, sign_y * 0.135, 0.0)));
                    (w_pt, if tip_pt.is_finite() { tip_pt } else { w_pt })
                }
                None => (e, e),
            };
            Some([s, e, w, tip])
        };

        let leg_radii_of = |leg: Option<LegChain>| -> [f32; 3] {
            let thigh_r = leg
                .and_then(|l| l.thigh_vol)
                .map(|v| {
                    let s = scale_of(v);
                    (0.5 * (s.x.abs() + s.y.abs()) * 0.72).clamp(0.048, 0.078)
                })
                .unwrap_or(0.060);
            let calf_r = leg
                .and_then(|l| l.calf_vol)
                .map(|v| {
                    let s = scale_of(v);
                    (0.5 * (s.x.abs() + s.y.abs()) * 0.72).clamp(0.034, 0.056)
                })
                .unwrap_or(0.042);
            let foot_r = leg
                .and_then(|l| l.foot_vol)
                .map(|v| {
                    let s = scale_of(v);
                    (0.5 * (s.y.abs() + s.z.abs()) * 0.56).clamp(0.022, 0.036)
                })
                .unwrap_or(0.028);
            [thigh_r, calf_r, foot_r]
        };

        let leg_chain_skel = |leg: Option<LegChain>| -> Option<[Vec3; 4]> {
            let l = leg?;
            let h = pt_skel(l.hip)?;
            let k = pt_skel(l.knee)?;
            let a = l.ankle.and_then(pt_skel).unwrap_or(k);
            let f = l
                .toe
                .and_then(pt_skel)
                .or_else(|| l.foot.and_then(pt_skel))
                .or_else(|| {
                    let aj = l.ankle?;
                    let am = Mat4::from_cols_array_2d(palette.get(aj)?);
                    let tip = am.transform_point3(Vec3::new(0.16, 0.0, -0.05));
                    tip.is_finite().then_some(tip)
                })
                .unwrap_or(a);
            Some([h, k, a, f])
        };

        let leg_l_skel = leg_chain_skel(erig.leg_l);
        let leg_r_skel = leg_chain_skel(erig.leg_r);

        let inv_pelvis_rot = bone_skel[2].1.inverse();
        let thigh_dir = |pts: Option<[Vec3; 4]>| -> Vec3 {
            pts.and_then(|p| (inv_pelvis_rot * (p[1] - p[0])).try_normalize())
                .unwrap_or(Vec3::NEG_Z)
        };
        let thigh_pelvis = [thigh_dir(leg_l_skel), thigh_dir(leg_r_skel)];

        Self {
            levers,
            radii,
            skin_depths,
            bone_skel,
            neutral_arm_clear,
            neutral_arm_belly_clear,
            neutral_arm_butt_clear,
            head_skel,
            head_face_skel,
            head_radius,
            arm_l_skel: arm_chain_skel(erig.arm_l, 1.0),
            arm_r_skel: arm_chain_skel(erig.arm_r, -1.0),
            arm_radii,
            forearm_radii,
            hand_radii,
            palm_radii,
            fingers_l_skel: fingers_skel_of(erig.arm_l),
            fingers_r_skel: fingers_skel_of(erig.arm_r),
            finger_radii,
            leg_l_skel,
            leg_r_skel,
            leg_radii: [leg_radii_of(erig.leg_l), leg_radii_of(erig.leg_r)],
            thigh_pelvis,
            contacts,
        }
    }
}

/// `C^2`-continuous asymptotic soft limiter mapping `(-∞, +∞) -> (-1, +1)`:
/// exact identity on `[-SOFT_KNEE, +SOFT_KNEE]` with continuous value, slope
/// and curvature at `±SOFT_KNEE`.
#[inline]
pub fn soft_limit(q: f32) -> f32 {
    if !q.is_finite() {
        return 0.0;
    }
    let a = q.abs();
    if a <= SOFT_KNEE {
        q
    } else {
        let span = 1.0 - SOFT_KNEE;
        q.signum() * (SOFT_KNEE + span * ((a - SOFT_KNEE) / span).tanh())
    }
}

/// Map symmetric mode coordinate `s` (`0` = rest) into a driven parameter weight
/// within `[min, max]`, strictly respecting Legacy's `Max Effect` hard cap and
/// scaling by viewer `strength` (`[0, 1]`).
#[inline]
pub fn mode_to_weight(s: f32, max_effect: f32, strength: f32, min: f32, max: f32) -> f32 {
    let effect = max_effect.max(0.0);
    let scale = strength.clamp(0.0, 1.0);
    if effect == 0.0 || scale == 0.0 {
        return min + (max - min) * 0.5;
    }
    let half_cap = 0.5 * effect.min(1.0);
    let q = effect.max(1.0) * s;
    let delta = half_cap * soft_limit(q) * scale;
    let rescaled = (0.5 + delta).clamp(0.0, 1.0);
    (min + (max - min) * rescaled).clamp(min, max)
}

/// Effective collision-volume amplitude cap for Butt `Max Effect` (`0.0..=3.0`).
///
/// In `avatar_lad.xml`, `Big_Butt_Legs` (`Butt Size`, id=151) morphs `PELVIS`
/// rather than `BUTT`, so standard fitted-mesh bodies weight gluteal vertices
/// ~88–94% to `PELVIS` and only ~6–12% to `BUTT`. A smooth convex-power ramp
/// keeps `0%` strictly immobile and `10–25%` gentle for high-`BUTT`-weight
/// meshes while scaling up to `14.85x` (`±0.74 m` bone offset -> `±5 cm` actual
/// rendered cheek bounce/sway on `7%`-weighted meshes) at `100%` (`3.0`).
#[inline]
pub fn butt_effect_cap(max_effect: f32) -> f32 {
    let e = max_effect.clamp(0.0, 3.0);
    if !e.is_finite() || e <= 0.0 { 0.0 } else { 2.4 * e + 0.85 * e * e }
}

/// Match the standard spring's static sag near rest. The fitted volume
/// multiplier and the softer spring both amplify the response to gravity.
/// Leave posture, stride and contact forces independent of this adjustment.
pub(super) fn butt_gravity_scale(effect: f32) -> f32 {
    let gain = butt_effect_cap(effect) * (0.95 + 0.40 * effect);
    if gain > 0.0 {
        BUTT_FREQ_FACTOR * BUTT_FREQ_FACTOR * effect / gain
    } else {
        0.0
    }
}

/// Map Butt symmetric mode coordinate `s` into a collision-volume morph weight
/// scaled smoothly across the full `0.0..=3.0` `Max Effect` slider.
#[inline]
pub fn butt_volume_weight(s: f32, max_effect: f32, strength: f32, min: f32, max: f32) -> f32 {
    let cap = butt_effect_cap(max_effect);
    let scale = strength.clamp(0.0, 1.0);
    let mid = min + (max - min) * 0.5;
    if cap == 0.0 || scale == 0.0 {
        return mid;
    }
    let half_span = 0.5 * (max - min) * cap;
    let q = (0.95 + 0.40 * max_effect.clamp(0.0, 3.0)) * s;
    mid + half_span * soft_limit(q) * scale
}

#[derive(Clone, Copy, Debug, Default)]
struct AxisState {
    pos: f32,
    prev: f32,
    vel: f32,
    active: bool,
}

impl AxisState {
    fn interpolated(&self, alpha: f32) -> f32 {
        self.prev + (self.pos - self.prev) * alpha
    }

    fn reset(&mut self, eq: f32) {
        self.pos = eq;
        self.prev = eq;
        self.vel = 0.0;
        self.active = true;
    }
}

/// Compare the two springs with the same translation, separately from
/// the real pose. Changing gravity, a contact or a stride must never turn
/// the following bounce up or down. Only the real Enhanced springs reach
/// the skeleton. No sample history or per-frame allocation is needed.
#[derive(Clone, Copy, Debug, Default)]
struct TranslationResponse {
    layer: Option<Behavior>,
    legacy: super::body_physics::TranslationSpring,
    enhanced: AxisState,
    standard_energy: f32,
    enhanced_energy: f32,
    multiplier: f32,
    quiet: u8,
}

impl TranslationResponse {
    fn advance(&mut self, axis: usize, layer: Behavior, mut b: Behavior, displacement: f32, acceleration: f32) -> f32 {
        let butt = matches!(axis, 3 | 4);
        // Starting ratios for an ordinary walk. The fitted butt volume
        // already magnifies motion and cleavage projects only 85% of X.
        let initial = if butt {
            0.72
        } else if axis == 0 {
            2.4
        } else {
            2.0
        };
        let idle = displacement.abs() < 1e-6 && acceleration.abs() < 0.005;
        if self.layer != Some(layer) {
            *self = Self {
                layer: Some(layer),
                multiplier: initial,
                quiet: 60,
                ..Default::default()
            };
        }
        if idle {
            if self.quiet >= 60 {
                return initial;
            }
            self.quiet += 1;
            if self.quiet == 60 {
                // Let a new movement start cleanly even for an undamped
                // standard layer. The visible springs keep settling.
                *self = Self {
                    layer: Some(layer),
                    multiplier: initial,
                    quiet: 60,
                    ..Default::default()
                };
                return initial;
            }
        } else {
            self.quiet = 0;
        }

        // Ignore drag in both references. A constant walk can pin the
        // standard spring via drag and should not amplify the next stop.
        let legacy = self.legacy.travel(&layer, displacement);
        let (frequency, projection, end_gain) = if butt {
            b.damping *= 0.72;
            (BUTT_FREQ_FACTOR, BUTT_TRANSLATION * BUTT_DRIVE_BOOST, 0.95 + 0.40 * b.max_effect)
        } else {
            (1.0, if axis == 0 { 0.85 } else { 1.0 }, b.max_effect.max(1.0))
        };
        let drive = ACCEL_TO_MODE * b.gain * projection * acceleration;
        step_axis(&mut self.enhanced, b, frequency, end_gain, drive, STEP);
        let enhanced = if butt {
            butt_volume_weight(self.enhanced.pos, b.max_effect, 1.0, -1.0, 1.0)
        } else {
            mode_to_weight(self.enhanced.pos, b.max_effect, 1.0, -1.0, 1.0)
        };

        // Compare RMS travel over roughly 0.6 s at 120 Hz. A small floor
        // keeps sub-millimetre noise from driving the ratio. Bound both
        // the target and its rate of change near a Legacy resonance.
        const FLOOR: f32 = 0.00005;
        self.standard_energy += 0.014 * (legacy * legacy - self.standard_energy);
        self.enhanced_energy += 0.014 * (enhanced * enhanced - self.enhanced_energy);
        let ratio = ((self.standard_energy + FLOOR) / (self.enhanced_energy + FLOOR / (initial * initial))).sqrt();
        // Leave room for damping and end stops. Over a range of speeds
        // and wearables this gives about 15% more RMS travel, on average.
        let target = 1.23 * ratio;
        let target = if butt { target.clamp(0.18, 1.8) } else { target.clamp(0.52, 4.5) };
        self.multiplier += (0.024 * (target - self.multiplier)).clamp(-0.015, 0.015);
        self.multiplier
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct BoneTrack {
    pos: Vec3,
    rot: Quat,
    vel_world: Vec3,
    omega_local: Vec3,
}

#[derive(Clone, Copy, Debug, Default)]
struct HipTrack {
    dir: Vec3,
    vel: Vec3,
}

#[derive(Clone, Copy, Debug)]
struct FrameSample {
    t: f64,
    bones: [(Vec3, Quat); 3],
    pose: PoseContext,
    appendage_pose: AppendagePose,
    hair_pose: HairPose,
}

/// Local rotation and redistribution about a chest-wall attachment.
/// Stretch follows the fitted volume's own axes to keep the bind orthogonal.
#[derive(Clone, Copy, Debug)]
pub(super) struct PecPose {
    pub joint: usize,
    pub rotation: Quat,
    pub stretch: Vec3,
    pub depth: f32,
}

/// Per-avatar Enhanced 3D soft-tissue physics state.
///
/// Primary mode indices (`axes`):
/// - `0`: Left breast InOut (cleavage)
/// - `1`: Right breast InOut (cleavage)
/// - `2`: Left breast UpDown (`+` = down)
/// - `3`: Right breast UpDown (`+` = down)
/// - `4`: Left breast LeftRight (`+` = left)
/// - `5`: Right breast LeftRight (`+` = left)
/// - `6`: Butt UpDown (`+` = up)
/// - `7`: Butt LeftRight (`+` = left)
/// - `8`: Belly UpDown (`+` = up)
///
/// Auxiliary contact-compression / lateral-yield indices (`squish`):
/// - `0`: Left breast `-X` inward compression
/// - `1`: Right breast `-X` inward compression
/// - `2`: Belly `-X` inward indentation
/// - `3`: Belly `±Y` lateral yield
/// - `4`: Butt `+X` anterior seated/contact compression
#[derive(Clone, Debug)]
pub struct EnhancedPhysics {
    soft_contacts: SoftContacts,
    // Gravity low-passed in chest space. The separate inertial modes keep
    // the existing wearable response and do not drive the shape change.
    chest_load: Vec3,
    // Signed room to settle on the low side, filtered across panel seams.
    roll_room: f32,
    appendages: AppendagePhysics,
    hair: HairPhysics,
    epoch: Instant,
    axes: [AxisState; 9],
    translations: [TranslationResponse; 6],
    squish: [AxisState; 5],
    tracks: [BoneTrack; 3],
    hips: [HipTrack; 2],
    /// Local left/right and vertical residual springs, one pair per cheek.
    cheeks: [[AxisState; 2]; 2],
    last: Option<FrameSample>,
    sim_t: f64,
    alpha: f32,
}

fn settle_load(load: Vec3, before: Vec3, after: Vec3, seconds: f32) -> Vec3 {
    let dt = seconds / 0.095;
    let gain = -(-dt).exp_m1();
    let ramp = if dt < 0.001 { 0.5 * dt } else { 1.0 - gain / dt };
    load + (before - load) * gain + (after - before) * ramp
}

impl EnhancedPhysics {
    pub fn new(now: Instant) -> Self {
        Self {
            soft_contacts: SoftContacts::default(),
            chest_load: Vec3::NEG_Z,
            roll_room: 0.0,
            appendages: AppendagePhysics::default(),
            hair: HairPhysics::default(),
            epoch: now,
            axes: [AxisState::default(); 9],
            translations: Default::default(),
            squish: [AxisState::default(); 5],
            tracks: [BoneTrack::default(); 3],
            cheeks: Default::default(),
            hips: [HipTrack {
                dir: Vec3::NEG_Z,
                vel: Vec3::ZERO,
            }; 2],
            last: None,
            sim_t: 0.0,
            alpha: 1.0,
        }
    }

    pub fn hold(&mut self) {
        self.soft_contacts = SoftContacts::default();
        self.appendages.reset();
        self.hair.reset();
        self.last = None;
    }

    /// Advance to `now` given world transforms of `[mChest, mTorso, mPelvis]`
    /// and the current posed skeleton + external collision geometry.
    #[cfg(test)]
    pub fn update(&mut self, erig: &EnhancedRig, params: &Params, now: Instant, bones: [(Vec3, Quat); 3], pose: PoseContext) {
        self.update_with_appendages(
            erig,
            params,
            now,
            bones,
            pose,
            &AppendageGeometry::default(),
            AppendagePose::default(),
            &AppendageContacts::default(),
            &HairGeometry::default(),
            HairPose::default(),
            &HairContacts::default(),
        );
    }

    /// Advance soft-tissue modes plus coupled Bento ear, tail, and hair chains to `now`.
    #[allow(clippy::too_many_arguments)]
    pub fn update_with_appendages(
        &mut self,
        erig: &EnhancedRig,
        params: &Params,
        now: Instant,
        bones: [(Vec3, Quat); 3],
        pose: PoseContext,
        appendage_geom: &AppendageGeometry,
        appendage_pose: AppendagePose,
        appendage_contacts: &AppendageContacts,
        hair_geom: &HairGeometry,
        hair_pose: HairPose,
        hair_contacts: &HairContacts,
    ) {
        let behaviors = params.behaviors();
        let eq = equilibria(erig, &behaviors, bones);
        let active_map = [
            behaviors[0].is_some(),
            behaviors[0].is_some(),
            behaviors[1].is_some(),
            behaviors[1].is_some(),
            behaviors[2].is_some(),
            behaviors[2].is_some(),
            behaviors[3].is_some(),
            behaviors[4].is_some(),
            behaviors[5].is_some(),
        ];
        for ((ax, &on), &rest) in self.axes.iter_mut().zip(&active_map).zip(&eq) {
            if on && !ax.active {
                ax.reset(rest);
            } else if !on {
                *ax = AxisState::default();
            }
        }

        // Removing a wearable can leave the same simulation alive for
        // hair or ears. Forget its reference springs even on a short frame.
        for (i, state) in self.translations.iter_mut().enumerate() {
            if state.layer.is_some() && params.standard.as_ref().is_none_or(|inputs| inputs[i].is_none()) {
                *state = TranslationResponse::default();
            }
        }

        let chest_any = behaviors[0].is_some() || behaviors[1].is_some() || behaviors[2].is_some();
        let belly_any = behaviors[5].is_some();
        let butt_any = behaviors[3].is_some() || behaviors[4].is_some();
        let squish_map = [chest_any, chest_any, belly_any, belly_any, butt_any];
        for (sq, &on) in self.squish.iter_mut().zip(&squish_map) {
            if on && !sq.active {
                sq.reset(0.0);
            } else if !on {
                *sq = AxisState::default();
            }
        }

        for springs in &mut self.cheeks {
            for (spring, behavior) in springs.iter_mut().zip([behaviors[4], behaviors[3]]) {
                if behavior.is_none_or(|b| b.max_effect <= 0.0) {
                    *spring = AxisState::default();
                }
            }
        }

        let t = now.saturating_duration_since(self.epoch).as_secs_f64();
        let sample = FrameSample {
            t,
            bones,
            pose,
            appendage_pose,
            hair_pose,
        };
        let restart = match &self.last {
            None => true,
            Some(last) => {
                t - last.t > MAX_GAP
                    || last
                        .bones
                        .iter()
                        .zip(&bones)
                        .any(|(a, b)| a.0.distance(b.0) > MAX_JUMP || !b.0.is_finite() || !b.1.is_finite())
            }
        };
        if restart {
            self.restart(sample);
            if appendage_geom.has_any() {
                self.appendages.substep(appendage_geom, &appendage_pose, appendage_contacts, STEP);
            }
            if hair_geom.has_any() {
                self.hair.substep(hair_geom, &hair_pose, hair_contacts, STEP);
            }
            return;
        }
        let Some(last) = self.last else {
            return;
        };
        if t <= last.t {
            return;
        }

        let dt_frame = (t - last.t) as f32;
        // Exact exponential response to a linearly changing load over the
        // frame. A reversal goes through zero without a normalisation flip.
        let before = last.bones[0].1.inverse() * Vec3::NEG_Z;
        let after = bones[0].1.inverse() * Vec3::NEG_Z;
        self.chest_load = settle_load(self.chest_load, before, after, dt_frame);
        let inv_dt_frame = if dt_frame > 1e-5 { 1.0 / dt_frame } else { 0.0 };
        let h = f64::from(STEP);
        let filter_alpha = 1.0 - (-STEP / VELOCITY_TAU).exp();
        let has_appendages = appendage_geom.has_any();
        let has_hair = hair_geom.has_any();
        while self.sim_t + h <= t {
            self.sim_t += h;
            let f = ((self.sim_t - last.t) / (t - last.t)).clamp(0.0, 1.0) as f32;
            let sub_bones: [(Vec3, Quat); 3] = std::array::from_fn(|i| {
                let (p0, r0) = last.bones[i];
                let (p1, r1) = bones[i];
                let p = if p0 == p1 { p1 } else { p0.lerp(p1, f) };
                let r = if r0 == r1 { r1 } else { r0.slerp(r1, f).normalize() };
                (p, r)
            });
            let sub_pose = lerp_pose(&last.pose, &pose, f);
            self.substep(
                erig,
                &behaviors,
                params.standard.as_ref(),
                sub_bones,
                &sub_pose,
                &last.pose,
                &pose,
                inv_dt_frame,
                filter_alpha,
                STEP,
            );
            if has_appendages {
                let sub_app = last.appendage_pose.lerp(&appendage_pose, f);
                self.appendages.substep(appendage_geom, &sub_app, appendage_contacts, STEP);
            } else {
                self.appendages.reset();
            }
            if has_hair {
                let sub_hair = last.hair_pose.lerp(&hair_pose, f);
                self.hair.substep(hair_geom, &sub_hair, hair_contacts, STEP);
            } else {
                self.hair.reset();
            }
        }
        self.last = Some(sample);
        self.alpha = ((t - self.sim_t) / h).clamp(0.0, 1.0) as f32;
    }

    fn restart(&mut self, sample: FrameSample) {
        self.chest_load = sample.bones[0].1.inverse() * Vec3::NEG_Z;
        self.roll_room = 0.0;
        self.soft_contacts = SoftContacts::default();
        self.appendages.reset();
        self.hair.reset();
        self.last = Some(sample);
        self.sim_t = sample.t;
        self.translations = Default::default();
        self.cheeks = Default::default();
        self.alpha = 1.0;
        for (track, &(pos, rot)) in self.tracks.iter_mut().zip(&sample.bones) {
            *track = BoneTrack {
                pos,
                rot: rot.normalize(),
                vel_world: Vec3::ZERO,
                omega_local: Vec3::ZERO,
            };
        }
        for (hip, &dir) in self.hips.iter_mut().zip(&sample.pose.thigh_pelvis) {
            *hip = HipTrack { dir, vel: Vec3::ZERO };
        }
    }

    /// Previous-frame simulated world-space ear and tail link tips for contact gathering.
    pub fn appendage_sim_probes(&self) -> AppendageSimProbes {
        self.appendages.sim_probes()
    }

    /// Previous-frame simulated world-space hair strand tips for contact gathering.
    pub fn hair_sim_probes(&self) -> HairSimProbes {
        self.hair.sim_probes()
    }

    /// Compose interpolated Bento ear and tail multi-bone chain physics onto `palette`.
    pub fn apply_appendages(&self, erig: &EnhancedRig, geom: &AppendageGeometry, ears: f32, tail: f32, palette: &mut [[[f32; 4]; 4]]) {
        if let Some(arig) = &erig.appendages
            && geom.has_any()
        {
            self.appendages.apply(arig, geom, self.alpha, ears, tail, palette);
        }
    }

    /// Write the GPU hair weight-transfer, 6-strand spline, and live body/world
    /// collision guard block into `palette[AVATAR_HAIR_PHYSICS..+AVATAR_HAIR_MATRICES]`.
    #[allow(clippy::too_many_arguments)]
    pub fn write_hair_deform(
        &self,
        erig: &EnhancedRig,
        full_rig: &Rig,
        base: &SkeletonBase,
        geom: &HairGeometry,
        skel_to_world: Mat4,
        strength: f32,
        palette: &mut [[[f32; 4]; 4]],
    ) {
        // Keep hair on the authored BUTT pose even while guides load or the hair slider is off.
        if let Some(hrig) = &erig.hair {
            self.hair
                .write_hair_deform(hrig, Some(erig), full_rig, base, geom, skel_to_world, self.alpha, strength, palette);
        } else {
            HairPhysics::clear_palette(palette);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn substep(
        &mut self,
        erig: &EnhancedRig,
        behaviors: &[Option<Behavior>; 6],
        standard: Option<&[Option<super::body_physics::TranslationInput>; 6]>,
        sub_bones: [(Vec3, Quat); 3],
        pose: &PoseContext,
        pose_t0: &PoseContext,
        pose_t1: &PoseContext,
        inv_dt_frame: f32,
        filter_alpha: f32,
        h: f32,
    ) {
        // 1. Exact non-inertial kinematics of [mChest, mTorso, mPelvis].
        let mut disp = [Vec3::ZERO; 3];
        let mut v_loc = [Vec3::ZERO; 3];
        let mut a_loc = [Vec3::ZERO; 3];
        let mut omega = [Vec3::ZERO; 3];
        let mut alpha = [Vec3::ZERO; 3];
        let mut g_loc = [Vec3::NEG_Z; 3];
        let mut dg_pose = [Vec3::ZERO; 3];

        for i in 0..3 {
            let (pos, rot) = sub_bones[i];
            let tr = &mut self.tracks[i];

            let dp = pos - tr.pos;
            let v_raw = if dp.length_squared() > 1e-13 { dp / h } else { Vec3::ZERO };
            let v_prev = tr.vel_world;
            let v_new = v_prev + filter_alpha * (v_raw - v_prev);
            let a_world = ((v_new - v_prev) / h).clamp_length_max(MAX_LIN_ACCEL);

            let w_raw = if tr.rot == rot {
                Vec3::ZERO
            } else {
                let mut dq = (tr.rot.inverse() * rot).normalize();
                if dq.w < 0.0 {
                    dq = -dq;
                }
                let qv = Vec3::new(dq.x, dq.y, dq.z);
                let sin_half = qv.length();
                if sin_half > 1e-6 {
                    let angle = 2.0 * sin_half.atan2(dq.w);
                    (qv * (angle / (sin_half * h))).clamp_length_max(MAX_ANG_VEL)
                } else {
                    Vec3::ZERO
                }
            };
            let w_prev = tr.omega_local;
            let w_new = (w_prev + filter_alpha * (w_raw - w_prev)).clamp_length_max(MAX_ANG_VEL);
            let alpha_new = ((w_new - w_prev) / h).clamp_length_max(MAX_ANG_ACCEL);

            tr.pos = pos;
            tr.rot = rot;
            tr.vel_world = v_new;
            tr.omega_local = w_new;

            let inv_rot = rot.inverse();
            disp[i] = inv_rot * dp;
            v_loc[i] = inv_rot * v_new;
            a_loc[i] = inv_rot * a_world;
            omega[i] = w_new;
            alpha[i] = alpha_new;
            g_loc[i] = inv_rot * Vec3::NEG_Z;
            let raw_dg = g_loc[i] - erig.bind_down[i];
            dg_pose[i] = if raw_dg.length_squared() > 1e-10 { raw_dg } else { Vec3::ZERO };
        }

        // Compare only the translations the standard layer can see. Use
        // one adjustment per axis for both sides, before shoulder rotation,
        // stride, gravity or contacts enter the real integration.
        let mut correction = [0.0; 6];
        if let Some(layer) = standard {
            let project = |v: &[Vec3; 3]| [-v[0].x, v[0].z, -v[0].y, -v[2].z, -v[2].y, -v[2].z];
            let deltas = project(&disp);
            let accelerations = project(&a_loc);
            for (i, state) in self.translations.iter_mut().enumerate() {
                let (Some(input), Some(fitted)) = (layer[i], behaviors[i]) else {
                    continue;
                };
                let accel = accelerations[i];
                let multiplier = state.advance(i, input.authored, fitted, deltas[i], accel);
                // Legacy uses pelvis for belly and Enhanced uses torso.
                // Correct only the part in which both move together.
                let shared = if i == 5 {
                    (-a_loc[1].z).clamp(accel.min(0.0), accel.max(0.0))
                } else {
                    accel
                };
                correction[i] = input.weight * (multiplier - 1.0) * shared;
            }
        }

        // Bilateral femoral (`mHipLeft` / `mHipRight`) kinematics in mPelvis space.
        let mut hip_vel = [Vec3::ZERO; 2];
        let mut hip_acc = [Vec3::ZERO; 2];
        for side in 0..2 {
            let d_cur = pose.thigh_pelvis[side];
            let ht = &mut self.hips[side];
            let delta_d = d_cur - ht.dir;
            let v_raw = if delta_d.length_squared() > 1e-12 {
                delta_d / h
            } else {
                Vec3::ZERO
            };
            let v_prev = ht.vel;
            let v_new = (v_prev + filter_alpha * (v_raw - v_prev)).clamp_length_max(MAX_ANG_VEL);
            let a_new = ((v_new - v_prev) / h).clamp_length_max(MAX_HIP_ACCEL);
            ht.dir = d_cur;
            ht.vel = v_new;
            hip_vel[side] = v_new;
            hip_acc[side] = a_new;
        }

        // 2. Current physical offsets & velocities of [pec_l, pec_r, belly, butt] in parent-bone metres.
        let chest_ref_b = behaviors[1].or(behaviors[0]).or(behaviors[2]);
        let chest_sq_cap = chest_ref_b.map_or(0.0, |b| b.max_effect.min(1.0)) * PEC_SQUISH_MAX_M;
        let chest_disp_vel = |io_idx: usize, ud_idx: usize, lr_idx: usize, sq_idx: usize, sign_io: f32| -> (Vec3, Vec3) {
            let s_io = self.axes[io_idx].pos;
            let s_ud = self.axes[ud_idx].pos;
            let s_lr = self.axes[lr_idx].pos;
            let v_io = self.axes[io_idx].vel;
            let v_ud = self.axes[ud_idx].vel;
            let v_lr = self.axes[lr_idx].vel;

            let e_io = behaviors[0].map_or(0.0, |b| b.max_effect.min(1.0));
            let e_ud = behaviors[1].map_or(0.0, |b| b.max_effect.min(1.0));
            let e_lr = behaviors[2].map_or(0.0, |b| b.max_effect.min(1.0));

            let k_io = sign_io * BREAST_IO_M_PER_WEIGHT * BREAST_IO_MAX_WEIGHT * e_io;
            let k_ud = -BREAST_UD_M_PER_WEIGHT * BREAST_UD_MAX_WEIGHT * e_ud;
            let k_lr = BREAST_LR_M_PER_WEIGHT * BREAST_LR_MAX_WEIGHT * e_lr;

            let x = chest_sq_cap * soft_limit(self.squish[sq_idx].pos).min(0.0);
            let dx = chest_sq_cap * self.squish[sq_idx].vel;
            let u = Vec3::new(x, k_io * soft_limit(s_io) + k_lr * soft_limit(s_lr), k_ud * soft_limit(s_ud));
            let du = Vec3::new(dx, k_io * v_io + k_lr * v_lr, k_ud * v_ud);
            (u, du)
        };

        let (u_l, du_l) = chest_disp_vel(0, 2, 4, 0, -1.0);
        let (u_r, du_r) = chest_disp_vel(1, 3, 5, 1, 1.0);

        let e_belly = behaviors[5].map_or(0.0, |b| b.max_effect.min(1.0));
        let u_belly = Vec3::new(
            BELLY_SQUISH_X_MAX_M * e_belly * soft_limit(self.squish[2].pos).min(0.0),
            BELLY_SWAY_Y_MAX_M * e_belly * soft_limit(self.squish[3].pos),
            0.05 * e_belly * soft_limit(self.axes[8].pos),
        );
        let du_belly = Vec3::new(
            BELLY_SQUISH_X_MAX_M * e_belly * self.squish[2].vel,
            BELLY_SWAY_Y_MAX_M * e_belly * self.squish[3].vel,
            0.05 * e_belly * self.axes[8].vel,
        );

        // Physical skin-space displacement of `BUTT` (`±0.068 m` max) for internal inertia & contact geometry,
        // kept separate from the larger fitted-mesh bone-weight multiplier applied in `offsets()`.
        let phys_butt_ud = behaviors[3].map_or(0.0, |b| (b.max_effect / 3.0).clamp(0.0, 1.0) * 1.35);
        let phys_butt_lr = behaviors[4].map_or(0.0, |b| (b.max_effect / 3.0).clamp(0.0, 1.0) * 1.35);
        let e_butt_sq = behaviors[3].or(behaviors[4]).map_or(0.0, |b| (b.max_effect / 3.0).clamp(0.0, 1.0));
        let q_butt_ud = behaviors[3].map_or(1.0, |b| 0.95 + 0.40 * b.max_effect.clamp(0.0, 3.0));
        let q_butt_lr = behaviors[4].map_or(1.0, |b| 0.95 + 0.40 * b.max_effect.clamp(0.0, 3.0));
        let u_butt = Vec3::new(
            BUTT_SQUISH_X_MAX_M * e_butt_sq * soft_limit(self.squish[4].pos).max(0.0),
            BUTT_M_PER_WEIGHT * phys_butt_lr * soft_limit(q_butt_lr * self.axes[7].pos),
            BUTT_M_PER_WEIGHT * phys_butt_ud * soft_limit(q_butt_ud * self.axes[6].pos),
        );
        let du_butt = Vec3::new(
            BUTT_SQUISH_X_MAX_M * e_butt_sq * self.squish[4].vel,
            BUTT_M_PER_WEIGHT * phys_butt_lr * self.axes[7].vel,
            BUTT_M_PER_WEIGHT * phys_butt_ud * self.axes[6].vel,
        );

        let r_l = pose.levers[0] + u_l;
        let r_r = pose.levers[1] + u_r;
        let a_lin_l = -a_loc[0] - alpha[0].cross(r_l) - 2.0 * omega[0].cross(du_l);
        let a_lin_r = -a_loc[0] - alpha[0].cross(r_r) - 2.0 * omega[0].cross(du_r);
        let a_cent_l = -omega[0].cross(omega[0].cross(r_l));
        let a_cent_r = -omega[0].cross(omega[0].cross(r_r));
        let a_inert_l = a_lin_l + a_cent_l;
        let a_inert_r = a_lin_r + a_cent_r;

        // 3. Full-body anatomical (head, arms/hands, legs/feet, medial cleavage) +
        //    external (world objects, terrain, other avatars) viscoelastic collisions.
        let [col_l, col_r, col_belly, col_butt] = soft_tissue_collisions(
            pose,
            pose_t0,
            pose_t1,
            inv_dt_frame,
            v_loc,
            omega,
            [u_l, u_r, u_belly, u_butt],
            [du_l, du_r, du_belly, du_butt],
        );

        let comp_l = (-col_l.x).max(0.0);
        let comp_r = (-col_r.x).max(0.0);
        let col_l_y = col_l.y + 0.22 * comp_l;
        let col_r_y = col_r.y - 0.22 * comp_r;
        let col_l_z = col_l.z + 0.35 * comp_l;
        let col_r_z = col_r.z + 0.35 * comp_r;

        // --- Breasts: InOut (cleavage / spread) ---
        if let Some(b) = behaviors[0] {
            let cent_out_l = -1.35 * a_cent_l.y - 0.45 * a_cent_l.x.max(0.0);
            let cent_out_r = 1.35 * a_cent_r.y - 0.45 * a_cent_r.x.max(0.0);
            let drive_l = ACCEL_TO_MODE * b.gain * (0.85 * (a_lin_l.x + correction[0]) - 0.95 * a_lin_l.y + cent_out_l)
                + POSE_GRAVITY_SCALE * (0.75 * dg_pose[0].x - 0.35 * dg_pose[0].y)
                + aero_drag(-v_loc[0].x, b)
                - col_l_y * 18.0;
            let drive_r = ACCEL_TO_MODE * b.gain * (0.85 * (a_lin_r.x + correction[0]) + 0.95 * a_lin_r.y + cent_out_r)
                + POSE_GRAVITY_SCALE * (0.75 * dg_pose[0].x + 0.35 * dg_pose[0].y)
                + aero_drag(-v_loc[0].x, b)
                + col_r_y * 18.0;
            let wear_grav = wearable_gravity_accel(b, -g_loc[0].x);
            step_axis(
                &mut self.axes[0],
                b,
                LEFT_FREQ_FACTOR,
                b.max_effect.max(1.0),
                drive_l + wear_grav,
                h,
            );
            step_axis(
                &mut self.axes[1],
                b,
                RIGHT_FREQ_FACTOR,
                b.max_effect.max(1.0),
                drive_r + wear_grav,
                h,
            );
        }

        // --- Breasts: UpDown (`+` = downward in mChest) ---
        if let Some(b) = behaviors[1] {
            let drive_l = ACCEL_TO_MODE * b.gain * (correction[1] - a_inert_l.z - 0.22 * a_inert_l.x)
                + POSE_GRAVITY_SCALE * (-dg_pose[0].z)
                + aero_drag(v_loc[0].z, b)
                - col_l_z * 22.0;
            let drive_r = ACCEL_TO_MODE * b.gain * (correction[1] - a_inert_r.z - 0.22 * a_inert_r.x)
                + POSE_GRAVITY_SCALE * (-dg_pose[0].z)
                + aero_drag(v_loc[0].z, b)
                - col_r_z * 22.0;
            let wear_grav = wearable_gravity_accel(b, -g_loc[0].z);
            step_axis(
                &mut self.axes[2],
                b,
                LEFT_FREQ_FACTOR,
                b.max_effect.max(1.0),
                drive_l + wear_grav,
                h,
            );
            step_axis(
                &mut self.axes[3],
                b,
                RIGHT_FREQ_FACTOR,
                b.max_effect.max(1.0),
                drive_r + wear_grav,
                h,
            );
        }

        // --- Breasts: LeftRight (`+` = left `+Y` in mChest) ---
        if let Some(b) = behaviors[2] {
            let drive_l = ACCEL_TO_MODE * b.gain * (a_inert_l.y + correction[2])
                + POSE_GRAVITY_SCALE * dg_pose[0].y
                + aero_drag(-v_loc[0].y, b)
                + col_l_y * 16.0;
            let drive_r = ACCEL_TO_MODE * b.gain * (a_inert_r.y + correction[2])
                + POSE_GRAVITY_SCALE * dg_pose[0].y
                + aero_drag(-v_loc[0].y, b)
                + col_r_y * 16.0;
            let wear_grav = wearable_gravity_accel(b, g_loc[0].y);
            step_axis(
                &mut self.axes[4],
                b,
                LEFT_FREQ_FACTOR,
                b.max_effect.max(1.0),
                drive_l + wear_grav,
                h,
            );
            step_axis(
                &mut self.axes[5],
                b,
                RIGHT_FREQ_FACTOR,
                b.max_effect.max(1.0),
                drive_r + wear_grav,
                h,
            );
        }

        if let Some(b_chest) = chest_ref_b {
            step_axis(&mut self.squish[0], b_chest, LEFT_FREQ_FACTOR, 1.0, -comp_l * 24.0, h);
            step_axis(&mut self.squish[1], b_chest, RIGHT_FREQ_FACTOR, 1.0, -comp_r * 24.0, h);
        }

        // --- Butt (`mPelvis`): UpDown (`+` = up `+Z`) and LeftRight (`+` = left `+Y`) ---
        if behaviors[3].is_some() || behaviors[4].is_some() {
            let r_butt = pose.levers[3] + Vec3::new(-0.04, 0.0, -0.03) + u_butt;
            let a_inert_butt = -a_loc[2] * BUTT_TRANSLATION
                - alpha[2].cross(r_butt)
                - omega[2].cross(omega[2].cross(r_butt))
                - 2.0 * omega[2].cross(du_butt);

            // Lumbar-thoracic counter-reaction in `mPelvis` space: AO idle stands,
            // breathing and upper-body dances often sway/twist `mTorso` & `mChest`
            // while keeping `mPelvis` stationary; gluteal fascia couples to that motion.
            let inv_pelvis = sub_bones[2].1.inverse();
            let q_torso_p = inv_pelvis * sub_bones[1].1;
            let q_chest_p = inv_pelvis * sub_bones[0].1;
            let a_torso_rel = q_torso_p * a_loc[1] - a_loc[2];
            let alpha_torso_rel = q_torso_p * alpha[1] - alpha[2];
            let alpha_chest_rel = q_chest_p * alpha[0] - alpha[2];
            let lumbar_lever = Vec3::new(-0.14, 0.0, -0.14);
            let a_lumbar = -0.55 * BUTT_TRANSLATION * a_torso_rel - (0.45 * alpha_torso_rel + 0.20 * alpha_chest_rel).cross(lumbar_lever);

            // Inverted-pendulum double-step vertical bounce & contralateral hip-stride sway.
            let d_l = pose.thigh_pelvis[0];
            let d_r = pose.thigh_pelvis[1];
            let gait_z_dd = -BUTT_GAIT_LEVER
                * (hip_vel[0].x * hip_vel[0].x + d_l.x * hip_acc[0].x + hip_vel[1].x * hip_vel[1].x + d_r.x * hip_acc[1].x);
            let hip_ud = -gait_z_dd + 0.65 * (hip_acc[0].z + hip_acc[1].z) - 0.45 * (hip_acc[0].x + hip_acc[1].x);
            let hip_lr = 1.15 * (hip_acc[0].x - hip_acc[1].x) - 0.75 * (hip_acc[0].y + hip_acc[1].y);

            // The shared BUTT bone carries whole-pelvis motion. Each cheek also
            // follows its own femur, so alternating and one-sided steps differ.
            for (side, springs) in self.cheeks.iter_mut().enumerate() {
                let a = hip_acc[side];
                let lateral = -0.48 * a.y + 0.24 * a.x + 0.25 * a_inert_butt.y;
                let vertical = -0.82 * a.x + 0.40 * a.z + 0.25 * a_inert_butt.z;
                for ((spring, behavior), drive) in springs.iter_mut().zip([behaviors[4], behaviors[3]]).zip([lateral, vertical]) {
                    if let Some(b) = behavior.filter(|b| b.max_effect > 0.0) {
                        step_axis(
                            spring,
                            b,
                            BUTT_FREQ_FACTOR,
                            1.0,
                            ACCEL_TO_MODE * BUTT_DRIVE_BOOST * b.gain * drive,
                            h,
                        );
                    }
                }
            }

            let comp_butt = col_butt.x.max(0.0);

            if let Some(b) = behaviors[3] {
                let mut b_butt = b;
                b_butt.damping = (b.damping * 0.72).clamp(0.0, 1.0);
                let drive = ACCEL_TO_MODE
                    * BUTT_DRIVE_BOOST
                    * b.gain
                    * (a_inert_butt.z + BUTT_TRANSLATION * correction[3] - 0.30 * a_inert_butt.x + a_lumbar.z - 0.25 * a_lumbar.x + hip_ud)
                    + POSE_GRAVITY_SCALE * dg_pose[2].z
                    + aero_drag(-v_loc[2].z, b)
                    + (col_butt.z + 0.55 * comp_butt) * 26.0;
                let wear_grav = wearable_gravity_accel(b, g_loc[2].z);
                step_axis(&mut self.axes[6], b_butt, BUTT_FREQ_FACTOR, q_butt_ud, drive + wear_grav, h);
            }
            if let Some(b) = behaviors[4] {
                let mut b_butt = b;
                b_butt.damping = (b.damping * 0.72).clamp(0.0, 1.0);
                let drive =
                    ACCEL_TO_MODE * BUTT_DRIVE_BOOST * b.gain * (a_inert_butt.y + BUTT_TRANSLATION * correction[4] + a_lumbar.y + hip_lr)
                        + POSE_GRAVITY_SCALE * dg_pose[2].y
                        + aero_drag(-v_loc[2].y, b)
                        + col_butt.y * 24.0;
                let wear_grav = wearable_gravity_accel(b, g_loc[2].y);
                step_axis(&mut self.axes[7], b_butt, BUTT_FREQ_FACTOR, q_butt_lr, drive + wear_grav, h);
            }
            if let Some(b_sq) = behaviors[3].or(behaviors[4]) {
                step_axis(&mut self.squish[4], b_sq, BUTT_FREQ_FACTOR, 1.0, comp_butt * 28.0, h);
            }
        }

        // --- Belly (`mTorso`): UpDown (`+` = up `+Z`) + contact indent/sway ---
        if let Some(b) = behaviors[5] {
            let r_belly = pose.levers[2] + u_belly;
            let a_inert_belly =
                -a_loc[1] - alpha[1].cross(r_belly) - omega[1].cross(omega[1].cross(r_belly)) - 2.0 * omega[1].cross(du_belly);

            // Some walks roll the hips under a nearly level torso. Project the
            // pelvis into torso space and pass on only its missing vertical
            // motion. Shared bob already has the wearable correction above.
            let pelvis_to_torso = sub_bones[1].1.inverse() * sub_bones[2].1;
            let pelvis_z = (pelvis_to_torso * a_loc[2]).z;
            let residual = pelvis_z - a_loc[1].z.clamp(pelvis_z.min(0.0), pelvis_z.max(0.0));

            // Accelerations of the two unit thigh directions give a pulse
            // per step even when the root glides at a constant speed. The
            // 16 cm lever and soft acceleration limit keep pose cuts gentle.
            let stride = 0.16 * (hip_acc[0].z + hip_acc[1].z) * (pelvis_to_torso * Vec3::Z).z;
            let support = 1.8 * ((stride - 0.4 * residual) / 1.8).tanh();

            // Restore headroom toward the top of Maximum Effect and Gain.
            // Boost inertia alone, after calibration, so the resting shape,
            // contact pressure and the existing 5 cm travel limit stay put.
            let effect = b.max_effect.clamp(0.0, 1.4);
            let high_gain = ((b.gain - 35.0) / 15.0).clamp(0.0, 1.0);
            let boost = 1.0 + 0.18 * effect * effect + 0.30 * effect.min(1.0) * high_gain;
            let inertia = a_inert_belly.z + correction[5] + 0.25 * a_inert_belly.x + support;
            let comp_belly = (-col_belly.x).max(0.0);
            let drive = ACCEL_TO_MODE * b.gain * boost * inertia
                + POSE_GRAVITY_SCALE * dg_pose[1].z
                + aero_drag(-v_loc[1].z, b)
                + (col_belly.z + 0.42 * comp_belly) * 20.0;
            let wear_grav = wearable_gravity_accel(b, g_loc[1].z);
            step_axis(&mut self.axes[8], b, 1.0, b.max_effect.max(1.0), drive + wear_grav, h);
            step_axis(&mut self.squish[2], b, 1.0, 1.0, -comp_belly * 24.0, h);
            step_axis(&mut self.squish[3], b, 1.0, 1.0, col_belly.y * 22.0, h);
        }
    }

    /// Collision-volume offsets `(joint, local_offset)` at the interpolated frame time,
    /// with independent Left & Right breast displacements, full-range Butt scaling,
    /// and 3D viscoelastic contact compression.
    pub(super) fn offsets(
        &self,
        erig: &EnhancedRig,
        rig: &PhysicsRig,
        params: &Params,
        strength: impl Into<TissueStrength>,
        out: &mut Vec<(usize, Vec3)>,
    ) {
        out.clear();
        let [breasts, belly, butt] = strength.into().effective();
        if breasts.max(belly).max(butt) <= 0.0 {
            return;
        }
        let behaviors = params.behaviors();
        let s: [f32; 9] = std::array::from_fn(|i| self.axes[i].interpolated(self.alpha));
        let sq: [f32; 5] = std::array::from_fn(|i| self.squish[i].interpolated(self.alpha));

        let mut add = |joint: usize, delta: Vec3| {
            if delta == Vec3::ZERO {
                return;
            }
            match out.iter_mut().find(|o| o.0 == joint) {
                Some(o) => o.1 += delta,
                None => out.push((joint, delta)),
            }
        };

        // Breast motions (0: InOut, 1: UpDown, 2: LeftRight) split per side (LEFT_PEC vs RIGHT_PEC).
        for (motion_idx, (l_ax, r_ax)) in [(0usize, (0usize, 1usize)), (1, (2, 3)), (2, (4, 5))] {
            let Some(b) = behaviors[motion_idx] else {
                continue;
            };
            for d in rig.driven_morphs(motion_idx, params.is_male()) {
                let w_l = mode_to_weight(s[l_ax], b.max_effect, breasts, d.min, d.max);
                let w_r = mode_to_weight(s[r_ax], b.max_effect, breasts, d.min, d.max);
                for &(joint, offset) in &d.offsets {
                    let w = if joint == erig.pec_l {
                        w_l
                    } else if joint == erig.pec_r {
                        w_r
                    } else {
                        0.5 * (w_l + w_r)
                    };
                    add(joint, offset * w);
                }
            }
        }

        // Butt (3: UpDown -> axis 6, 4: LeftRight -> axis 7) with full 0..=3 fitted-mesh scaling
        // plus curved free-air gluteal arc projection (suppressed during seated/posterior `+X` contact squish).
        let free_air_butt = 1.0 - (sq[4].max(0.0) * 5.0).clamp(0.0, 1.0);
        for (motion_idx, ax_idx) in [(3usize, 6usize), (4, 7)] {
            let Some(b) = behaviors[motion_idx] else {
                continue;
            };
            for d in rig.driven_morphs(motion_idx, params.is_male()) {
                let w = butt_volume_weight(s[ax_idx], b.max_effect, butt, d.min, d.max);
                for &(joint, offset) in &d.offsets {
                    let mut delta = offset * w;
                    if motion_idx == 3 && joint == erig.butt {
                        delta.x -= 0.14 * free_air_butt * delta.z;
                    }
                    add(joint, delta);
                }
            }
        }

        // Belly (5: UpDown -> axis 8).
        if let Some(b) = behaviors[5] {
            for d in rig.driven_morphs(5, params.is_male()) {
                let w = mode_to_weight(s[8], b.max_effect, belly, d.min, d.max);
                for &(joint, offset) in &d.offsets {
                    add(joint, offset * w);
                }
            }
        }

        // 3D viscoelastic contact squish / lateral yield (strictly 0 in free air).
        if !params.is_male()
            && let Some(b_chest) = behaviors[1].or(behaviors[0]).or(behaviors[2])
        {
            let cap = b_chest.max_effect.min(1.0) * PEC_SQUISH_MAX_M * breasts;
            let dx_l = cap * soft_limit(sq[0]).min(0.0);
            let dx_r = cap * soft_limit(sq[1]).min(0.0);
            if dx_l.abs() > 1e-6 {
                add(erig.pec_l, Vec3::new(dx_l, 0.0, 0.0));
            }
            if dx_r.abs() > 1e-6 {
                add(erig.pec_r, Vec3::new(dx_r, 0.0, 0.0));
            }
        }
        if let Some(b_belly) = behaviors[5] {
            let e = b_belly.max_effect.min(1.0) * belly;
            let dx = BELLY_SQUISH_X_MAX_M * e * soft_limit(sq[2]).min(0.0);
            let dy = BELLY_SWAY_Y_MAX_M * e * soft_limit(sq[3]);
            if dx.abs() > 1e-6 || dy.abs() > 1e-6 {
                add(erig.belly, Vec3::new(dx, dy, 0.0));
            }
        }
        if let Some(b_butt) = behaviors[3].or(behaviors[4]) {
            let sq_gain = butt_effect_cap(b_butt.max_effect).min(7.5) * butt;
            let dx = BUTT_SQUISH_X_MAX_M * sq_gain * soft_limit(sq[4]).max(0.0);
            if dx.abs() > 1e-6 {
                add(erig.butt, Vec3::new(dx, 0.0, 0.0));
            }
        }
    }

    /// Driven parameter weights for classic system-body vertex morphs (`live_morphs.rs`).
    pub(super) fn driven_weights(&self, rig: &PhysicsRig, params: &Params, strength: impl Into<TissueStrength>, out: &mut Vec<(i32, f32)>) {
        out.clear();
        let strength = strength.into();
        let behaviors = params.behaviors();
        let s: [f32; 9] = std::array::from_fn(|i| self.axes[i].interpolated(self.alpha));
        let motion_s = [0.5 * (s[0] + s[1]), 0.5 * (s[2] + s[3]), 0.5 * (s[4] + s[5]), s[6], s[7], s[8]];
        for (motion_idx, &ms) in motion_s.iter().enumerate() {
            let Some(b) = behaviors[motion_idx] else {
                continue;
            };
            for &(id, min, max, female, male) in rig.weight_defs(motion_idx) {
                if if params.is_male() { male } else { female } {
                    out.push((id, mode_to_weight(ms, b.max_effect, strength.motion(motion_idx), min, max)));
                }
            }
        }
    }

    /// Gravity and bounce on fitted pecs in
    /// `mChest` local space around each breast's chest-wall root pivot, so the
    /// breast apex/point angles naturally toward gravity when bending forward,
    /// leaning, or lying on either side (`None` at standing rest or for male avatars).
    pub(super) fn pec_poses(&self, erig: &EnhancedRig, params: &Params, strength: f32) -> Option<[PecPose; 2]> {
        const MAX_PEC_TILT_RAD: f32 = 0.29;
        if params.is_male() {
            return None;
        }
        let scale = strength.clamp(0.0, 1.0);
        if scale <= 1e-3 {
            return None;
        }
        let sample = self.last?;
        let behaviors = params.behaviors();
        let chest_effect = [behaviors[0], behaviors[1], behaviors[2]]
            .into_iter()
            .flatten()
            .map(|b| (b.max_effect / 1.5).clamp(0.0, 1.0))
            .fold(0.0f32, f32::max)
            * scale;
        if chest_effect <= 1e-4 {
            return None;
        }

        let g = self.chest_load.clamp_length_max(1.0);
        if !g.is_finite() {
            return None;
        }
        let bind_down = erig.bind_down[0].normalize_or(Vec3::NEG_Z);
        let cos_up = g.dot(bind_down).clamp(-1.0, 1.0);
        let raw_tilt = ((1.0 - cos_up - 0.02) / 0.53).clamp(0.0, 1.0);
        let tilt_weight = raw_tilt * raw_tilt * (3.0 - 2.0 * raw_tilt);

        let upright_bones = [(Vec3::ZERO, Quat::IDENTITY); 3];
        let eq_up = equilibria(erig, &behaviors, upright_bones);
        let s: [f32; 9] = std::array::from_fn(|i| self.axes[i].interpolated(self.alpha));

        let dynamic_yz = |io_idx: usize, ud_idx: usize, lr_idx: usize, sign_io: f32| -> (f32, f32) {
            let e_io = behaviors[0].map_or(0.0, |b| b.max_effect.min(1.0)) * scale;
            let e_ud = behaviors[1].map_or(0.0, |b| b.max_effect.min(1.0)) * scale;
            let e_lr = behaviors[2].map_or(0.0, |b| b.max_effect.min(1.0)) * scale;
            let k_io = sign_io * BREAST_IO_M_PER_WEIGHT * BREAST_IO_MAX_WEIGHT * e_io;
            let k_ud = -BREAST_UD_M_PER_WEIGHT * BREAST_UD_MAX_WEIGHT * e_ud;
            let k_lr = BREAST_LR_M_PER_WEIGHT * BREAST_LR_MAX_WEIGHT * e_lr;
            let dy =
                k_io * (soft_limit(s[io_idx]) - soft_limit(eq_up[io_idx])) + k_lr * (soft_limit(s[lr_idx]) - soft_limit(eq_up[lr_idx]));
            let dz = k_ud * (soft_limit(s[ud_idx]) - soft_limit(eq_up[ud_idx]));
            (dy, dz)
        };

        // A reclined chest takes the load at the ribs. Remove the upright
        // downward pull progressively as support builds. A forward lean
        // leaves the lower pole free to hang. Use the same filtered gravity
        // for the lean and stretch, including diagonal poses.
        let back = (-g.x).max(0.0);
        let front = g.x.max(0.0);
        let supported = smoothstep(0.0, 1.0, back);
        let hanging = smoothstep(0.0, 1.0, front);
        // The free ends move closer early in a forward bend, then mostly
        // lengthen. Keep the standing dead zone and full-lean limit. Use
        // just the forward component so a side roll alone cannot pinch.
        let inward = smoothstep(0.02, 0.32, 1.0 - cos_up) * smoothstep(0.0, 0.76, front);
        let tilt_for = |side: f32, (dyn_y, dyn_z): (f32, f32)| -> Quat {
            // On a roll the high side hangs farther. Most lateral travel
            // is shared, so the pair can settle together without crossing.
            let upper = (-side * g.y).max(0.0);
            let lower = (side * g.y).max(0.0);
            let roll = 1.24 - 0.21 * side * g.y
                + 0.49 * upper * self.roll_room.max(0.0)
                + (0.10 * lower - 0.11 * upper) * (-self.roll_room).max(0.0);
            let spread = 0.235 * tilt_weight * supported - 0.18 * inward;
            let grav_y = tilt_weight * roll * g.y + side * spread;
            let grav_z = tilt_weight
                * (0.80 * g.z * (1.0 - supported) + 0.235 * supported - 0.12 * front * (1.0 - 0.55 * hanging) - 0.08 * g.y.abs());
            let pull_y = (grav_y + 3.2 * dyn_y) * (0.30 * chest_effect);
            let pull_z = (grav_z + 3.8 * dyn_z) * (0.30 * chest_effect);
            let len = pull_y.hypot(pull_z);
            if !len.is_finite() || len < 1e-4 {
                return Quat::IDENTITY;
            }
            let limit = MAX_PEC_TILT_RAD + 0.11 * tilt_weight;
            let angle = limit * (len / limit).tanh();
            let (sin_a, cos_a) = angle.sin_cos();
            let target = Vec3::new(cos_a, (pull_y / len) * sin_a, (pull_z / len) * sin_a).normalize_or(Vec3::X);
            Quat::from_rotation_arc(Vec3::X, target)
        };

        let q_l = tilt_for(1.0, dynamic_yz(0, 2, 4, -1.0));
        let q_r = tilt_for(-1.0, dynamic_yz(1, 3, 5, 1.0));
        let load = chest_effect * tilt_weight;
        if load <= 1e-4 && q_l == Quat::IDENTITY && q_r == Quat::IDENTITY {
            return None;
        }
        // Use log strains so extension and transverse contraction cancel.
        // The outer, strongly weighted part elongates when hanging and
        // spreads when supported. The ribs keep their original transform.
        let pose = |i: usize, side: f32, joint: usize, rotation: Quat| {
            let lower = (side * g.y).max(0.0);
            let upper = (-side * g.y).max(0.0);
            // Compression on the lower side leaves less room for lateral
            // expansion there than on the free side during a partial roll.
            let axial = load * (0.172 * front - 0.230 * back - 0.046 * lower);
            let across = -(0.58 + 0.035 * supported) * axial
                + load * ((0.036 + 0.045 * self.roll_room) * upper - (0.074 + 0.020 * supported) * lower);
            let x = axial.exp();
            let y = across.exp();
            PecPose {
                joint,
                rotation,
                stretch: Vec3::new(x, y, 1.0 / (x * y)),
                depth: 0.015 + load * (0.25 * sample.pose.radii[i]).min(0.022),
            }
        };
        Some([pose(0, 1.0, erig.pec_l, q_l), pose(1, -1.0, erig.pec_r, q_r)])
    }

    /// Interpolated physical skin-space displacements `[pec_l, pec_r, belly, butt]`
    /// in parent-bone local metres (`[mChest, mChest, mTorso, mPelvis]`).
    fn interpolated_skin_displacements(&self, behaviors: &[Option<Behavior>; 6], scale: f32) -> [Vec3; 4] {
        let s: [f32; 9] = std::array::from_fn(|i| self.axes[i].interpolated(self.alpha));
        let sq: [f32; 5] = std::array::from_fn(|i| self.squish[i].interpolated(self.alpha));

        let chest_ref_b = behaviors[1].or(behaviors[0]).or(behaviors[2]);
        let chest_sq_cap = chest_ref_b.map_or(0.0, |b| b.max_effect.min(1.0)) * PEC_SQUISH_MAX_M * scale;
        let chest_u = |io_idx: usize, ud_idx: usize, lr_idx: usize, sq_idx: usize, sign_io: f32| -> Vec3 {
            let e_io = behaviors[0].map_or(0.0, |b| b.max_effect.min(1.0)) * scale;
            let e_ud = behaviors[1].map_or(0.0, |b| b.max_effect.min(1.0)) * scale;
            let e_lr = behaviors[2].map_or(0.0, |b| b.max_effect.min(1.0)) * scale;
            let k_io = sign_io * BREAST_IO_M_PER_WEIGHT * BREAST_IO_MAX_WEIGHT * e_io;
            let k_ud = -BREAST_UD_M_PER_WEIGHT * BREAST_UD_MAX_WEIGHT * e_ud;
            let k_lr = BREAST_LR_M_PER_WEIGHT * BREAST_LR_MAX_WEIGHT * e_lr;
            Vec3::new(
                chest_sq_cap * soft_limit(sq[sq_idx]).min(0.0),
                k_io * soft_limit(s[io_idx]) + k_lr * soft_limit(s[lr_idx]),
                k_ud * soft_limit(s[ud_idx]),
            )
        };
        let e_belly = behaviors[5].map_or(0.0, |b| b.max_effect.min(1.0)) * scale;
        let u_belly = Vec3::new(
            BELLY_SQUISH_X_MAX_M * e_belly * soft_limit(sq[2]).min(0.0),
            BELLY_SWAY_Y_MAX_M * e_belly * soft_limit(sq[3]),
            0.05 * e_belly * soft_limit(s[8]),
        );
        let phys_butt_ud = behaviors[3].map_or(0.0, |b| (b.max_effect / 3.0).clamp(0.0, 1.0) * 1.35) * scale;
        let phys_butt_lr = behaviors[4].map_or(0.0, |b| (b.max_effect / 3.0).clamp(0.0, 1.0) * 1.35) * scale;
        let e_butt_sq = behaviors[3].or(behaviors[4]).map_or(0.0, |b| (b.max_effect / 3.0).clamp(0.0, 1.0)) * scale;
        let q_butt_ud = behaviors[3].map_or(1.0, |b| 0.95 + 0.40 * b.max_effect.clamp(0.0, 3.0));
        let q_butt_lr = behaviors[4].map_or(1.0, |b| 0.95 + 0.40 * b.max_effect.clamp(0.0, 3.0));
        let u_butt = Vec3::new(
            BUTT_SQUISH_X_MAX_M * e_butt_sq * soft_limit(sq[4]).max(0.0),
            BUTT_M_PER_WEIGHT * phys_butt_lr * soft_limit(q_butt_lr * s[7]),
            BUTT_M_PER_WEIGHT * phys_butt_ud * soft_limit(q_butt_ud * s[6]),
        );
        [chest_u(0, 2, 4, 0, -1.0), chest_u(1, 3, 5, 1, 1.0), u_belly, u_butt]
    }

    fn cheek_motion(&self, behaviors: &[Option<Behavior>; 6], strength: f32) -> [[f32; 2]; 2] {
        self.cheeks.map(|springs| {
            std::array::from_fn(|axis| {
                let Some(b) = behaviors[[4, 3][axis]] else { return 0.0 };
                let gain = (b.max_effect / 1.5).clamp(0.0, 2.0) * strength;
                0.016 * gain * soft_limit(springs[axis].interpolated(self.alpha))
            })
        })
    }

    /// Pack up to [`MAX_SOFT_INDENTERS`] active skeleton-space soft-contact mesh
    /// indenters into `palette[AVATAR_SOFT_DEFORM..AVATAR_SOFT_DEFORM + AVATAR_SOFT_MATRICES]`.
    ///
    /// When no collider is within contact range, writes `0.0` into the sentinel
    /// `palette[AVATAR_SOFT_DEFORM][3][3]` so the GPU vertex shader exits in a
    /// single float compare (`0` vertex deformation overhead).
    pub(super) fn write_soft_deform(
        &mut self,
        erig: &EnhancedRig,
        rig: &Rig,
        base: &SkeletonBase,
        params: &Params,
        strength: impl Into<TissueStrength>,
        palette: &mut [[[f32; 4]; 4]],
    ) {
        let base_idx = super::anim::AVATAR_SOFT_DEFORM;
        let end_idx = base_idx + super::anim::AVATAR_SOFT_MATRICES;
        if palette.len() < end_idx {
            return;
        }
        palette[base_idx][3][3] = 0.0;

        let strength = strength.into();
        let [breasts, belly, butt] = strength.effective();
        if breasts.max(belly).max(butt) <= 1e-3 {
            self.soft_contacts = SoftContacts::default();
            return;
        }
        let soft = params.soft_deform();
        let s_pec = soft.breasts.clamp(0.0, 2.0);
        let s_belly = soft.belly.clamp(0.0, 2.0);
        let s_butt = soft.butt.clamp(0.0, 2.0);
        let s_bulge = soft.bulge.clamp(0.0, 2.0);
        let soft_target = [s_pec, s_pec, s_belly, s_butt];
        let behaviors = params.behaviors();
        let chest_on = !params.is_male() && s_pec > 1e-3 && breasts > 1e-3;
        let belly_on = s_belly > 1e-3 && belly > 1e-3;
        let butt_on = s_butt > 1e-3 && butt > 1e-3;
        let cheek_motion = self.cheek_motion(&behaviors, butt);
        let stride_active = cheek_motion.iter().flatten().any(|d| d.abs() > 0.00002);
        if !chest_on && !belly_on && !butt_on && !stride_active {
            self.soft_contacts = SoftContacts::default();
            return;
        }

        let Some(sample) = &self.last else { return };
        let contacts_now = sample.pose.contacts;
        let pose = PoseContext::from_palette_with_contacts(erig, rig, base, palette, contacts_now);
        let skin_depths = world_skin_depths(erig, rig, base);
        let [pec_gain, belly_gain, butt_gain] = strength.parts;
        let target_gain = [pec_gain, pec_gain, belly_gain, butt_gain];
        let displacements = self.interpolated_skin_displacements(&behaviors, strength.master);
        let u: [Vec3; 4] = std::array::from_fn(|target| displacements[target] * target_gain[target]);

        let (chest_pos, chest_rot) = pose.bone_skel[0];
        let (torso_pos, torso_rot) = pose.bone_skel[1];
        let (pelvis_pos, pelvis_rot) = pose.bone_skel[2];
        let parent_pose = [
            (chest_pos, chest_rot),
            (chest_pos, chest_rot),
            (torso_pos, torso_rot),
            (pelvis_pos, pelvis_rot),
        ];

        // Measure pressure on the unyielded anatomy. The compliance zones follow
        // the displaced mesh, which may already have moved clear of the collider.
        let rest_centers: [Vec3; 4] = std::array::from_fn(|t| parent_pose[t].0 + parent_pose[t].1 * pose.levers[t]);
        let zone_skel = [
            chest_pos + chest_rot * (pose.levers[0] + u[0] + Vec3::new(0.018, 0.0, 0.0)),
            chest_pos + chest_rot * (pose.levers[1] + u[1] + Vec3::new(0.018, 0.0, 0.0)),
            torso_pos + torso_rot * (pose.levers[2] + u[2] + Vec3::new(0.016, 0.0, 0.0)),
            pelvis_pos + pelvis_rot * (pose.levers[3] + u[3] + Vec3::new(-0.020, 0.0, -0.008)),
        ];
        if zone_skel.iter().any(|p| !p.is_finite()) {
            return;
        }

        let chest_fwd = (chest_rot * Vec3::X).normalize_or(Vec3::X);
        let torso_fwd = (torso_rot * Vec3::X).normalize_or(Vec3::X);
        let butt_out = (pelvis_rot * Vec3::new(-0.88, 0.0, -0.47)).normalize_or(Vec3::NEG_X);
        let out_dirs = [chest_fwd, chest_fwd, torso_fwd, butt_out];
        let core_skel = [chest_pos, chest_pos, torso_pos, pelvis_pos];

        // The fixed cushion settings use 1.0 as the baseline. Bound the maximum
        // indentation even on very large bodies.
        let max_d_scale = |s: f32| -> f32 { if s <= 1.0 { s } else { 1.0 + 0.48 * (s - 1.0) } };
        let max_d = [
            ((0.45 * skin_depths[0] + 0.0106).clamp(0.017, 0.0245) * max_d_scale(s_pec)).min(0.035),
            ((0.45 * skin_depths[1] + 0.0106).clamp(0.017, 0.0245) * max_d_scale(s_pec)).min(0.035),
            ((0.43 * skin_depths[2] + 0.0096).clamp(0.016, 0.0225) * max_d_scale(s_belly)).min(0.033),
            ((0.48 * skin_depths[3] + 0.0117).clamp(0.019, 0.0285) * max_d_scale(s_butt)).min(0.041),
        ];
        let region_on = [chest_on, chest_on, belly_on, butt_on];
        let bulge_for = |base_bulge: f32, target: usize| -> f32 {
            let mult = s_bulge * soft_target[target].min(1.25);
            (base_bulge * mult).min(0.013) * strength.master * target_gain[target]
        };

        let mut indenters: Vec<SoftIndenter> = Vec::with_capacity(12);
        let mut push_indenter = |cand: SoftIndenter| {
            if !(cand.a.is_finite() && cand.b_or_n.is_finite() && cand.r_or_patch.is_finite()) {
                return;
            }
            for item in &mut indenters {
                if item.key == cand.key {
                    for m in 0..4 {
                        item.mask[m] = item.mask[m].max(cand.mask[m]);
                    }
                    item.score = item.score.max(cand.score);
                    item.bulge = item.bulge.max(cand.bulge);
                    item.compression = item.compression.max(cand.compression);
                    if cand.kind < 1.5 {
                        item.r_or_patch = item.r_or_patch.max(cand.r_or_patch);
                    }
                    return;
                }
            }
            indenters.push(cand);
        };

        // 1. External world-prim, terrain, and nearby-avatar contacts.
        for target in 0..4 {
            if !region_on[target] {
                continue;
            }
            let (b_pos, b_rot) = parent_pose[target];
            for c in &contacts_now[target] {
                if !c.active {
                    continue;
                }
                let c_t = rest_centers[target] + b_rot * c.tissue_offset;
                let pt_skel = b_pos + b_rot * c.point;
                let n_skel = (b_rot * c.normal).normalize_or(Vec3::Z);
                let region_mask = |depth| {
                    let mut mask = [0.0; 4];
                    mask[target] = contact_weight(depth);
                    mask
                };
                if c.planar && c.shape_radius <= 0.0 {
                    let signed_d = (c_t - pt_skel).dot(n_skel);
                    let outer_skin = c.radius + 0.028;
                    if signed_d < outer_skin && signed_d > -0.11 {
                        let pen = (outer_skin - signed_d).clamp(0.0, 0.036);
                        let comp_m = (c.radius - signed_d).clamp(0.0, 0.045);
                        push_indenter(SoftIndenter {
                            key: IndenterKey::Surface(c.source, target),
                            score: 2.2 * comp_m + 0.6 * pen + 0.02,
                            compression: comp_m,
                            a: pt_skel,
                            r_or_patch: c.patch_extent.clamp(0.025, 0.45),
                            b_or_n: n_skel,
                            kind: 1.0,
                            mask: region_mask(pen),
                            bulge: bulge_for((0.17 * pen).min(0.0064), target),
                            inv_rim: 11.0,
                        });
                    }
                } else if c.planar {
                    let r_sph = c.shape_radius.clamp(0.015, 1.5);
                    let signed_d = (c_t - pt_skel).dot(n_skel);
                    let outer_skin = c.radius + 0.028;
                    if signed_d < outer_skin && signed_d > -0.11 {
                        let pen = (outer_skin - signed_d).clamp(0.0, 0.038);
                        let comp_m = (c.radius - signed_d).clamp(0.0, 0.045);
                        let center = pt_skel - n_skel * r_sph;
                        push_indenter(SoftIndenter {
                            key: IndenterKey::Surface(c.source, target),
                            score: 2.2 * comp_m + 0.6 * pen + 0.025,
                            compression: comp_m,
                            a: center,
                            r_or_patch: r_sph,
                            // For a breast, keep the sampled surface normal even at light pressure.
                            b_or_n: if target < 2 { n_skel } else { center },
                            kind: if target < 2 { 3.0 } else { 2.0 },
                            mask: region_mask(pen),
                            bulge: bulge_for((0.19 * pen).min(0.0069), target),
                            inv_rim: (0.45 / r_sph.clamp(0.018, 0.085)).clamp(11.0, 22.0),
                        });
                    }
                } else {
                    let r_limb = if c.shape_radius > 0.0 {
                        c.shape_radius
                    } else {
                        (c.radius - pose.radii[target]).clamp(0.006, 0.095)
                    };
                    let band = (0.65 * r_limb + 0.008).clamp(0.012, 0.026);
                    let dist = c_t.distance(pt_skel);
                    let outer_skin = c.radius + band;
                    if dist < outer_skin {
                        let pen = (outer_skin - dist).clamp(0.0, 0.037);
                        let comp_m = (c.radius - dist).clamp(0.0, 0.045);
                        let [a, b] = c.segment.map_or([pt_skel; 2], |seg| seg.map(|p| b_pos + b_rot * p));
                        push_indenter(SoftIndenter {
                            key: IndenterKey::Limb(c.source),
                            score: 2.2 * comp_m + 0.6 * pen + 0.02,
                            compression: comp_m,
                            a,
                            r_or_patch: r_limb,
                            b_or_n: b,
                            kind: 2.0,
                            mask: region_mask(pen),
                            bulge: bulge_for((0.19 * pen).min(0.0069), target),
                            inv_rim: (0.45 / r_limb.clamp(0.018, 0.085)).clamp(11.5, 22.0),
                        });
                    }
                }
            }
        }

        // 2. Self-limb capsules: individual Bento fingers, slim palms, tapered forearms/arms,
        //    cranium + jaw/chin + nose/forehead, and tapered knees/calves/heels/toes.
        let mut test_self_capsule = |key: u8, target: usize, seg_a: Vec3, seg_b: Vec3, r_seg: f32, clear_cap: f32| {
            if !region_on[target] {
                return;
            }
            let c_t = rest_centers[target];
            let ab = seg_b - seg_a;
            let len_sq = ab.length_squared();
            let t = if len_sq > 1e-8 {
                ((c_t - seg_a).dot(ab) / len_sq).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let closest = seg_a + ab * t;
            let front = contact_weight((closest - core_skel[target]).dot(out_dirs[target]) - 0.012);
            if front == 0.0 {
                return;
            }
            let dist = c_t.distance(closest);
            let dir_bone = parent_pose[target].1.inverse() * (closest - c_t);
            let r_skin = directional_skin_radius(target, dir_bone, skin_depths, pose.radii);
            let band = (0.65 * r_seg + 0.008).clamp(0.012, 0.026);
            let surf_reach = (r_skin + r_seg).min(clear_cap);
            let outer_skin = surf_reach + band;
            if dist < outer_skin {
                let pen = (outer_skin - dist).clamp(0.0, 0.036);
                let comp_m = (surf_reach - dist).clamp(0.0, 0.045);
                let mut mask = [0.0f32; 4];
                mask[target] = contact_weight(pen) * front;
                push_indenter(SoftIndenter {
                    key: IndenterKey::OwnLimb(key),
                    score: 2.2 * comp_m + 0.6 * pen + 0.015,
                    compression: comp_m,
                    a: seg_a,
                    r_or_patch: r_seg,
                    b_or_n: seg_b,
                    kind: 2.0,
                    mask,
                    bulge: bulge_for((0.18 * pen).min(0.0064), target),
                    inv_rim: (0.45 / r_seg.clamp(0.018, 0.085)).clamp(11.5, 22.0),
                });
            }
        };

        if let Some([h_a, h_b]) = pose.head_skel {
            let face_consistent = pose.head_face_skel.filter(|face| face[0].distance_squared(h_a) < 0.16 * 0.16);
            for target in 0..4 {
                if let Some([chin, nose, forehead]) = face_consistent {
                    test_self_capsule(0, target, h_a.lerp(h_b, 0.35), h_b, pose.head_radius * 0.90, f32::INFINITY);
                    test_self_capsule(60, target, h_a, chin, 0.033, f32::INFINITY);
                    test_self_capsule(61, target, chin, nose, 0.025, f32::INFINITY);
                    test_self_capsule(62, target, nose, forehead, 0.026, f32::INFINITY);
                } else {
                    test_self_capsule(0, target, h_a, h_b, pose.head_radius * 0.92, f32::INFINITY);
                }
            }
        }
        for (side, arm_pts, fingers_opt) in [
            (0usize, pose.arm_l_skel, pose.fingers_l_skel),
            (1usize, pose.arm_r_skel, pose.fingers_r_skel),
        ] {
            if let Some(pts) = arm_pts {
                let key = 1 + side as u8 * 4;
                let r_upper = pose.arm_radii[side];
                let r_fore = pose.forearm_radii[side];
                let r_wrist = r_fore * 0.78;
                let r_palm = pose.palm_radii[side];
                let upper_start = pts[0].lerp(pts[1], 0.38);
                let mid_fore = pts[1].lerp(pts[2], 0.55);
                let valid_fingers = fingers_opt.filter(|fs| fs[2][0].distance_squared(pts[2]) < 0.16 * 0.16);
                let wrist_near = |target: usize| rest_centers[target].distance_squared(pts[2]) < 0.30 * 0.30;

                for target in 0..=1 {
                    let same_side = side == target;
                    let arm_clear = if same_side {
                        0.85 * pose.neutral_arm_clear[side]
                    } else {
                        f32::INFINITY
                    };
                    if same_side {
                        test_self_capsule(key, target, upper_start, pts[1], r_upper * 0.90, arm_clear);
                    }
                    test_self_capsule(key + 1, target, pts[1], mid_fore, r_fore * 0.92, arm_clear);
                    test_self_capsule(key + 2, target, mid_fore, pts[2], r_wrist, arm_clear);
                    if let Some(fs) = valid_fingers {
                        if wrist_near(target) {
                            test_self_capsule(key + 3, target, pts[2], fs[2][0], r_palm, arm_clear);
                            let f_base = 20 + side as u8 * 10;
                            for (fi, f_pts) in fs.iter().enumerate() {
                                let rf = pose.finger_radii[side][fi];
                                test_self_capsule(f_base + fi as u8 * 2, target, f_pts[0], f_pts[1], rf * 1.08, arm_clear);
                                test_self_capsule(f_base + fi as u8 * 2 + 1, target, f_pts[1], f_pts[2], rf, arm_clear);
                            }
                        }
                    } else {
                        test_self_capsule(key + 3, target, pts[2], pts[3], pose.hand_radii[side], arm_clear);
                    }
                }

                for (target, clear) in [
                    (2usize, 0.84 * pose.neutral_arm_belly_clear[side]),
                    (3usize, 0.84 * pose.neutral_arm_butt_clear[side]),
                ] {
                    test_self_capsule(key + 1, target, pts[1], mid_fore, r_fore * 0.92, clear);
                    test_self_capsule(key + 2, target, mid_fore, pts[2], r_wrist, clear);
                    if let Some(fs) = valid_fingers {
                        if wrist_near(target) {
                            test_self_capsule(key + 3, target, pts[2], fs[2][0], r_palm, clear);
                            let f_base = 20 + side as u8 * 10;
                            for (fi, f_pts) in fs.iter().enumerate() {
                                let rf = pose.finger_radii[side][fi];
                                test_self_capsule(f_base + fi as u8 * 2, target, f_pts[0], f_pts[1], rf * 1.08, clear);
                                test_self_capsule(f_base + fi as u8 * 2 + 1, target, f_pts[1], f_pts[2], rf, clear);
                            }
                        }
                    } else {
                        test_self_capsule(key + 3, target, pts[2], pts[3], pose.hand_radii[side], clear);
                    }
                }
            }
        }
        for (side, leg_pts) in [(0usize, pose.leg_l_skel), (1usize, pose.leg_r_skel)] {
            if let Some(pts) = leg_pts {
                let key = 10 + side as u8 * 4;
                let [r_thigh, r_calf, r_foot] = pose.leg_radii[side];
                let knee_lead = pts[0].lerp(pts[1], 0.55);
                let shin_mid = pts[1].lerp(pts[2], 0.55);
                for target in 0..=2 {
                    test_self_capsule(key, target, knee_lead, pts[1], r_thigh * 0.90, f32::INFINITY);
                    test_self_capsule(key + 1, target, pts[1], shin_mid, r_calf * 0.92, f32::INFINITY);
                    test_self_capsule(key + 2, target, shin_mid, pts[2], r_calf * 0.75, f32::INFINITY);
                    test_self_capsule(key + 3, target, pts[2], pts[3], r_foot, f32::INFINITY);
                }
                let calf_lead = pts[1].lerp(pts[2], 0.35);
                test_self_capsule(key + 1, 3, calf_lead, shin_mid, r_calf * 0.90, f32::INFINITY);
                test_self_capsule(key + 2, 3, shin_mid, pts[2], r_calf * 0.78, f32::INFINITY);
                test_self_capsule(key + 3, 3, pts[2], pts[3], r_foot, f32::INFINITY);
            }
        }

        // 3. Medial breast-breast cleavage press when squeezed together.
        if chest_on {
            let p_l = pose.levers[0] + u[0];
            let p_r = pose.levers[1] + u[1];
            let d0 = (pose.levers[0].y - pose.levers[1].y).max(0.06);
            let min_sep = (d0 - 0.034).max(0.55 * d0);
            let dist_yz = (p_l.y - p_r.y).hypot(p_l.z - p_r.z);
            if dist_yz < min_sep {
                let pen_cleav = (min_sep - dist_yz).min(0.030);
                let mid_skel = 0.5 * (rest_centers[0] + rest_centers[1] + chest_rot * (u[0] + u[1]));
                let n_left = (chest_rot * Vec3::Y).normalize_or(Vec3::Y);
                let bulge = bulge_for((0.15 * pen_cleav).min(0.005), 0);
                push_indenter(SoftIndenter {
                    score: pen_cleav,
                    compression: pen_cleav,
                    key: IndenterKey::Cleavage(0),
                    a: mid_skel + n_left * 0.003,
                    r_or_patch: 0.10,
                    b_or_n: n_left,
                    kind: 1.0,
                    mask: [contact_weight(pen_cleav), 0.0, 0.0, 0.0],
                    bulge,
                    inv_rim: 13.0,
                });
                push_indenter(SoftIndenter {
                    score: pen_cleav,
                    compression: pen_cleav,
                    key: IndenterKey::Cleavage(1),
                    a: mid_skel - n_left * 0.003,
                    r_or_patch: 0.10,
                    b_or_n: -n_left,
                    kind: 1.0,
                    mask: [0.0, contact_weight(pen_cleav), 0.0, 0.0],
                    bulge,
                    inv_rim: 13.0,
                });
            }
        }

        self.soft_contacts.update(&mut indenters, sample.t);
        let indenters = &self.soft_contacts.visible;
        if indenters.is_empty() && !stride_active {
            return;
        }
        let count = indenters.len();

        let inv_zone = |on: bool, r: f32| -> f32 { if on && r > 1e-4 { 1.0 / r } else { 0.0 } };
        let r_zone_pec_l = (2.65 * pose.radii[0]).clamp(0.165, 0.245);
        let r_zone_pec_r = (2.65 * pose.radii[1]).clamp(0.165, 0.245);
        let r_zone_belly = (2.45 * pose.radii[2]).clamp(0.175, 0.260);
        let r_zone_butt = (2.60 * pose.radii[3] + skin_depths[3] * 0.7).clamp(0.210, 0.310);

        palette[base_idx] = [
            [zone_skel[0].x, zone_skel[0].y, zone_skel[0].z, inv_zone(chest_on, r_zone_pec_l)],
            [zone_skel[1].x, zone_skel[1].y, zone_skel[1].z, inv_zone(chest_on, r_zone_pec_r)],
            [zone_skel[2].x, zone_skel[2].y, zone_skel[2].z, inv_zone(belly_on, r_zone_belly)],
            [zone_skel[3].x, zone_skel[3].y, zone_skel[3].z, aurora_render::AVATAR_SOFT_MARK],
        ];
        palette[base_idx + 1] = [
            [chest_pos.x, chest_pos.y, chest_pos.z, max_d[0].max(max_d[1])],
            [torso_pos.x, torso_pos.y, torso_pos.z, max_d[2]],
            [pelvis_pos.x, pelvis_pos.y, pelvis_pos.z, max_d[3]],
            [inv_zone(butt_on, r_zone_butt), count as f32, strength.master, 1.0],
        ];
        palette[base_idx + 2] = [
            [chest_fwd.x, chest_fwd.y, chest_fwd.z, 0.022],
            [torso_fwd.x, torso_fwd.y, torso_fwd.z, 0.025],
            [butt_out.x, butt_out.y, butt_out.z, 0.000],
            [s_pec, s_pec, s_belly, s_butt],
        ];
        let mut mask = erig.trunk_joint_mask;
        // Only x is occupied in the last trunk-joint word. Store reductions
        // in the other lanes so a zero-initialized mask means full gain.
        mask[2][1..].copy_from_slice(&strength.parts.map(|gain| 1.0 - gain));
        palette[base_idx + 3] = mask;
        let side = pelvis_rot * Vec3::Y;
        let up = pelvis_rot * Vec3::Z;
        let center = rest_centers[3] + pelvis_rot * Vec3::new(0.0, 0.0, -0.025);
        palette[base_idx + 4 + MAX_SOFT_INDENTERS] = [
            side.extend(r_zone_butt).to_array(),
            up.extend(0.0).to_array(),
            center.extend(0.0).to_array(),
            [cheek_motion[0][0], cheek_motion[0][1], cheek_motion[1][0], cheek_motion[1][1]],
        ];
        for (k, ind) in indenters.iter().take(count).enumerate() {
            palette[base_idx + 4 + k] = [
                [ind.a.x, ind.a.y, ind.a.z, ind.r_or_patch],
                [ind.b_or_n.x, ind.b_or_n.y, ind.b_or_n.z, ind.kind],
                ind.mask,
                [ind.bulge, ind.inv_rim, ind.breast_press(), ind.compression],
            ];
        }
    }

    #[cfg(test)]
    pub fn mode_positions(&self) -> [f32; 9] {
        std::array::from_fn(|i| self.axes[i].interpolated(self.alpha))
    }
}

/// Static equilibria of all 9 axes at the given bone orientations, so newly
/// activated wearables start settled under gravity without a first-frame kick.
fn equilibria(erig: &EnhancedRig, behaviors: &[Option<Behavior>; 6], bones: [(Vec3, Quat); 3]) -> [f32; 9] {
    let mut g_loc = [Vec3::NEG_Z; 3];
    let mut dg_pose = [Vec3::ZERO; 3];
    for i in 0..3 {
        g_loc[i] = bones[i].1.inverse() * Vec3::NEG_Z;
        let raw_dg = g_loc[i] - erig.bind_down[i];
        dg_pose[i] = if raw_dg.length_squared() > 1e-10 { raw_dg } else { Vec3::ZERO };
    }

    let solve_eq_freq = |b: Option<Behavior>, freq_factor: f32, wear_dir: f32, pose_accel: f32| -> f32 {
        let Some(b) = b else {
            return 0.0;
        };
        let omega0_sq = natural_omega(b, freq_factor).powi(2);
        let a_static = wearable_gravity_accel(b, wear_dir) + pose_accel;
        solve_fung_equilibrium(a_static / omega0_sq.max(1.0))
    };
    let solve_eq = |b: Option<Behavior>, wear_dir: f32, pose_accel: f32| solve_eq_freq(b, 1.0, wear_dir, pose_accel);

    [
        solve_eq(
            behaviors[0],
            -g_loc[0].x,
            POSE_GRAVITY_SCALE * (0.75 * dg_pose[0].x - 0.35 * dg_pose[0].y),
        ),
        solve_eq(
            behaviors[0],
            -g_loc[0].x,
            POSE_GRAVITY_SCALE * (0.75 * dg_pose[0].x + 0.35 * dg_pose[0].y),
        ),
        solve_eq(behaviors[1], -g_loc[0].z, POSE_GRAVITY_SCALE * (-dg_pose[0].z)),
        solve_eq(behaviors[1], -g_loc[0].z, POSE_GRAVITY_SCALE * (-dg_pose[0].z)),
        solve_eq(behaviors[2], g_loc[0].y, POSE_GRAVITY_SCALE * dg_pose[0].y),
        solve_eq(behaviors[2], g_loc[0].y, POSE_GRAVITY_SCALE * dg_pose[0].y),
        solve_eq_freq(behaviors[3], BUTT_FREQ_FACTOR, g_loc[2].z, POSE_GRAVITY_SCALE * dg_pose[2].z),
        solve_eq_freq(behaviors[4], BUTT_FREQ_FACTOR, g_loc[2].y, POSE_GRAVITY_SCALE * dg_pose[2].y),
        solve_eq(behaviors[5], g_loc[1].z, POSE_GRAVITY_SCALE * dg_pose[1].z),
    ]
}

/// Solve `s * (1 + FUNG_BETA s^2 + FUNG_GAMMA s^4) = rhs` via 4 Newton steps.
fn solve_fung_equilibrium(rhs: f32) -> f32 {
    if !rhs.is_finite() || rhs.abs() < 1e-7 {
        return 0.0;
    }
    let mut s = rhs.clamp(-1.5, 1.5);
    for _ in 0..4 {
        let s2 = s * s;
        let f = s * (1.0 + FUNG_BETA * s2 + FUNG_GAMMA * s2 * s2) - rhs;
        let df = 1.0 + 3.0 * FUNG_BETA * s2 + 5.0 * FUNG_GAMMA * s2 * s2;
        s -= f / df;
    }
    s
}

#[inline]
fn natural_omega(b: Behavior, side_factor: f32) -> f32 {
    let k_eff = b.spring.max(MIN_SPRING);
    (k_eff / b.mass.max(0.05)).sqrt() * FREQUENCY_SCALE * side_factor
}

#[inline]
fn wearable_gravity_accel(b: Behavior, proj: f32) -> f32 {
    2.0 * proj * b.gravity * FREQUENCY_SCALE * FREQUENCY_SCALE
}

#[inline]
fn aero_drag(vel_along: f32, b: Behavior) -> f32 {
    if b.drag <= 0.0 {
        return 0.0;
    }
    let omega0_sq = natural_omega(b, 1.0).powi(2);
    let raw_s = AERO_DRAG_SCALE * b.drag * vel_along * vel_along.abs() / omega0_sq.max(10.0);
    let capped_s = AERO_DRAG_CAP * (raw_s / AERO_DRAG_CAP).tanh();
    capped_s * omega0_sq
}

/// Unconditionally A-stable linearly-implicit symplectic Euler step with
/// Fung hyperelastic J-curve restoring force and critical-ratio viscoelasticity.
fn step_axis(ax: &mut AxisState, b: Behavior, side_factor: f32, q_gain: f32, drive_accel: f32, h: f32) {
    let omega0 = natural_omega(b, side_factor);
    let omega0_sq = omega0 * omega0;

    // Biomechanical viscoelastic damping ratio ζ ∈ [0.14, 0.92].
    let d_norm = b.damping.clamp(0.0, 1.0);
    let zeta = 0.14 + 0.78 * d_norm.powf(0.75);

    let s = ax.pos;
    let s2 = (s * s).min(9.0);
    let secant = 1.0 + FUNG_BETA * s2 + FUNG_GAMMA * s2 * s2;
    let tangent = 1.0 + 3.0 * FUNG_BETA * s2 + 5.0 * FUNG_GAMMA * s2 * s2;

    // Extra progressive collagen end-stop damping when moving outward near limits.
    let q_abs = (q_gain * s).abs();
    let end_damp = if q_abs > SOFT_KNEE && s * ax.vel > 0.0 {
        let excess = (q_abs - SOFT_KNEE).min(2.0);
        2.5 * excess * excess * omega0
    } else {
        0.0
    };

    let damp_rate = 2.0 * zeta * omega0 + end_damp;
    let accel_elastic = -omega0_sq * secant * s;
    let accel_total = accel_elastic + drive_accel;

    let denom = 1.0 + damp_rate * h + (omega0_sq * tangent) * (h * h);
    let mut new_vel = ((ax.vel + accel_total * h) / denom).clamp(-MAX_MODE_VEL, MAX_MODE_VEL);
    let mut new_pos = (s + new_vel * h).clamp(-3.0, 3.0);

    if !(new_pos.is_finite() && new_vel.is_finite()) {
        ax.reset(0.0);
        return;
    }

    // Clean micro-settle around equilibrium once external forcing subsides.
    let eq = solve_fung_equilibrium(drive_accel / omega0_sq.max(1.0));
    if (new_pos - eq).abs() < SETTLE_POS_EPS
        && new_vel.abs() < SETTLE_VEL_EPS
        && (accel_total - damp_rate * new_vel).abs() < SETTLE_DRIVE_EPS
    {
        new_pos = eq;
        new_vel = 0.0;
    }

    ax.prev = s;
    ax.pos = new_pos;
    ax.vel = new_vel;
}

/// Compute Hunt-Crossley / Hertzian viscoelastic contact accelerations `[col_l, col_r, col_belly, col_butt]`
/// in each target's parent-bone local space (`[mChest, mChest, mTorso, mPelvis]`).
#[allow(clippy::too_many_arguments)]
fn soft_tissue_collisions(
    pose: &PoseContext,
    pose_t0: &PoseContext,
    pose_t1: &PoseContext,
    inv_dt: f32,
    bone_vel_loc: [Vec3; 3],
    bone_omega_loc: [Vec3; 3],
    u: [Vec3; 4],
    du: [Vec3; 4],
) -> [Vec3; 4] {
    let mut f = [Vec3::ZERO; 4];
    let p: [Vec3; 4] = std::array::from_fn(|k| pose.levers[k] + u[k]);

    // 1. Medial breast-breast contact in mChest (Y, Z) plane.
    let d0 = (pose.levers[0].y - pose.levers[1].y).max(0.06);
    let min_sep = (d0 - 0.036).max(0.55 * d0);
    let dy = p[0].y - p[1].y;
    let dz = p[0].z - p[1].z;
    let dist_yz = (dy * dy + dz * dz).sqrt();
    if dist_yz < min_sep {
        let pen = (min_sep - dist_yz).min(0.05);
        let n = if dist_yz > 1e-5 {
            Vec3::new(0.0, dy / dist_yz, dz / dist_yz)
        } else {
            Vec3::Y
        };
        let rel_vn = (du[0] - du[1]).dot(n);
        let hertz = 950.0 * pen * pen.sqrt();
        let damp = if rel_vn < 0.0 {
            -28.0 * rel_vn * (pen / 0.015).min(1.0)
        } else {
            0.0
        };
        let push = (hertz + damp).min(35.0);
        let lift = 0.28 * push;
        f[0] += n * push + Vec3::Z * lift;
        f[1] += -n * push + Vec3::Z * lift;
    }

    // Transform skeleton-space point + finite-difference local velocity into parent bone `b_idx` (`0=Chest, 1=Torso, 2=Pelvis`).
    let to_bone = |b_idx: usize, pt_cur: Vec3, pt0: Vec3, pt1: Vec3| -> (Vec3, Vec3) {
        let (b_pos, b_rot) = pose.bone_skel[b_idx];
        let loc = b_rot.inverse() * (pt_cur - b_pos);
        let vel = if inv_dt > 0.0 {
            let (b0_p, b0_r) = pose_t0.bone_skel[b_idx];
            let (b1_p, b1_r) = pose_t1.bone_skel[b_idx];
            let loc0 = b0_r.inverse() * (pt0 - b0_p);
            let loc1 = b1_r.inverse() * (pt1 - b1_p);
            ((loc1 - loc0) * inv_dt).clamp_length_max(MAX_COLLIDER_VEL)
        } else {
            Vec3::ZERO
        };
        (loc, vel)
    };

    // 2. Self Head, Chin & Nose/Forehead capsules vs Breasts, Belly and Butt.
    if let Some([h_a, h_b]) = pose.head_skel {
        let [h0_a, h0_b] = pose_t0.head_skel.unwrap_or([h_a, h_b]);
        let [h1_a, h1_b] = pose_t1.head_skel.unwrap_or([h_a, h_b]);
        let face_cur = pose.head_face_skel.filter(|face| face[0].distance_squared(h_a) < 0.16 * 0.16);
        for (target, b_idx, fb) in [
            (0usize, 0usize, Vec3::new(0.0, -0.35, -0.94)),
            (1, 0, Vec3::new(0.0, 0.35, -0.94)),
            (2, 1, Vec3::NEG_Z),
            (3, 2, Vec3::NEG_Z),
        ] {
            if let Some(fc) = face_cur {
                let f0 = pose_t0.head_face_skel.unwrap_or(fc);
                let f1 = pose_t1.head_face_skel.unwrap_or(fc);
                let c_start = h_a.lerp(h_b, 0.35);
                let c0_start = h0_a.lerp(h0_b, 0.35);
                let c1_start = h1_a.lerp(h1_b, 0.35);
                let (ca, vca) = to_bone(b_idx, c_start, c0_start, c1_start);
                let (cb, vcb) = to_bone(b_idx, h_b, h0_b, h1_b);
                let (ha, vha) = to_bone(b_idx, h_a, h0_a, h1_a);
                let (ch, vch) = to_bone(b_idx, fc[0], f0[0], f1[0]);
                let (ns, vns) = to_bone(b_idx, fc[1], f0[1], f1[1]);
                let (fh, vfh) = to_bone(b_idx, fc[2], f0[2], f1[2]);
                for (sa, sb, va, vb, r_seg) in [
                    (ca, cb, vca, vcb, pose.head_radius),
                    (ha, ch, vha, vch, 0.034),
                    (ch, ns, vch, vns, 0.026),
                    (ns, fh, vns, vfh, 0.027),
                ] {
                    f[target] += capsule_contact_accel(
                        target,
                        p[target],
                        du[target],
                        sa,
                        sb,
                        va,
                        vb,
                        pose.skin_depths,
                        pose.radii,
                        r_seg,
                        f32::INFINITY,
                        fb,
                    );
                }
            } else {
                let (sa, va) = to_bone(b_idx, h_a, h0_a, h1_a);
                let (sb, vb) = to_bone(b_idx, h_b, h0_b, h1_b);
                f[target] += capsule_contact_accel(
                    target,
                    p[target],
                    du[target],
                    sa,
                    sb,
                    va,
                    vb,
                    pose.skin_depths,
                    pose.radii,
                    pose.head_radius,
                    f32::INFINITY,
                    fb,
                );
            }
        }
    }

    // 3. Self Tapered Arms, Slim Palms & All 10 Bento Fingers vs Breasts, Belly and Butt.
    for (side, arm_cur, arm_0, arm_1, fin_cur, fin_0, fin_1) in [
        (
            0usize,
            pose.arm_l_skel,
            pose_t0.arm_l_skel,
            pose_t1.arm_l_skel,
            pose.fingers_l_skel,
            pose_t0.fingers_l_skel,
            pose_t1.fingers_l_skel,
        ),
        (
            1usize,
            pose.arm_r_skel,
            pose_t0.arm_r_skel,
            pose_t1.arm_r_skel,
            pose.fingers_r_skel,
            pose_t0.fingers_r_skel,
            pose_t1.fingers_r_skel,
        ),
    ] {
        let Some(pts) = arm_cur else {
            continue;
        };
        let pts0 = arm_0.unwrap_or(pts);
        let pts1 = arm_1.unwrap_or(pts);
        let r_upper = pose.arm_radii[side];
        let r_fore = pose.forearm_radii[side];
        let r_wrist = r_fore * 0.78;
        let r_palm = pose.palm_radii[side];
        let inward_y = if side == 0 { -1.0 } else { 1.0 };
        let valid_fin = fin_cur.filter(|fs| fs[2][0].distance_squared(pts[2]) < 0.16 * 0.16);

        let mut add_arm_against = |target: usize, b_idx: usize, cap_clear: f32, include_upper: bool, fb: Vec3, clamp_pos_x: bool| {
            let arm_b: [(Vec3, Vec3); 4] = std::array::from_fn(|i| to_bone(b_idx, pts[i], pts0[i], pts1[i]));
            let mid_fore = (arm_b[1].0.lerp(arm_b[2].0, 0.55), arm_b[1].1.lerp(arm_b[2].1, 0.55));
            let mut accum = Vec3::ZERO;
            if include_upper {
                accum += capsule_contact_accel(
                    target,
                    p[target],
                    du[target],
                    arm_b[0].0,
                    arm_b[1].0,
                    arm_b[0].1,
                    arm_b[1].1,
                    pose.skin_depths,
                    pose.radii,
                    r_upper,
                    cap_clear,
                    fb,
                );
            }
            for (sa, sb, va, vb, r_seg) in [
                (arm_b[1].0, mid_fore.0, arm_b[1].1, mid_fore.1, r_fore),
                (mid_fore.0, arm_b[2].0, mid_fore.1, arm_b[2].1, r_wrist),
            ] {
                accum += capsule_contact_accel(
                    target,
                    p[target],
                    du[target],
                    sa,
                    sb,
                    va,
                    vb,
                    pose.skin_depths,
                    pose.radii,
                    r_seg,
                    cap_clear,
                    fb,
                );
            }
            if let Some(fs) = valid_fin {
                if p[target].distance_squared(arm_b[2].0) < 0.30 * 0.30 {
                    let fs0 = fin_0.unwrap_or(fs);
                    let fs1 = fin_1.unwrap_or(fs);
                    let mid_knuckle = to_bone(b_idx, fs[2][0], fs0[2][0], fs1[2][0]);
                    accum += capsule_contact_accel(
                        target,
                        p[target],
                        du[target],
                        arm_b[2].0,
                        mid_knuckle.0,
                        arm_b[2].1,
                        mid_knuckle.1,
                        pose.skin_depths,
                        pose.radii,
                        r_palm,
                        cap_clear,
                        fb,
                    );
                    let mut finger_push = Vec3::ZERO;
                    let mut finger_peak = 0.0f32;
                    let mut finger_sum = 0.0f32;
                    for fi in 0..5 {
                        let rf = pose.finger_radii[side][fi];
                        let k_pt = to_bone(b_idx, fs[fi][0], fs0[fi][0], fs1[fi][0]);
                        let m_pt = to_bone(b_idx, fs[fi][1], fs0[fi][1], fs1[fi][1]);
                        let t_pt = to_bone(b_idx, fs[fi][2], fs0[fi][2], fs1[fi][2]);
                        let p1 = capsule_contact_accel(
                            target,
                            p[target],
                            du[target],
                            k_pt.0,
                            m_pt.0,
                            k_pt.1,
                            m_pt.1,
                            pose.skin_depths,
                            pose.radii,
                            rf * 1.08,
                            cap_clear,
                            fb,
                        );
                        let p2 = capsule_contact_accel(
                            target,
                            p[target],
                            du[target],
                            m_pt.0,
                            t_pt.0,
                            m_pt.1,
                            t_pt.1,
                            pose.skin_depths,
                            pose.radii,
                            rf,
                            cap_clear,
                            fb,
                        );
                        let pf = if p2.length_squared() >= p1.length_squared() { p2 } else { p1 };
                        let len = pf.length();
                        if len > 0.0 {
                            finger_push += pf;
                            finger_sum += len;
                            finger_peak = finger_peak.max(len);
                        }
                    }
                    if finger_sum > 1e-6 {
                        accum += finger_push * ((1.18 * finger_peak).min(finger_sum) / finger_sum);
                    }
                }
            } else {
                accum += capsule_contact_accel(
                    target,
                    p[target],
                    du[target],
                    arm_b[2].0,
                    arm_b[3].0,
                    arm_b[2].1,
                    arm_b[3].1,
                    pose.skin_depths,
                    pose.radii,
                    pose.hand_radii[side],
                    cap_clear,
                    fb,
                );
            }
            if clamp_pos_x {
                accum.x = accum.x.max(0.0);
            } else {
                accum.x = accum.x.min(0.0);
            }
            f[target] += accum;
        };

        for target in 0..=1 {
            let same_side = side == target;
            let cap_clear = if same_side {
                0.88 * pose.neutral_arm_clear[side]
            } else {
                f32::INFINITY
            };
            add_arm_against(target, 0, cap_clear, same_side, Vec3::new(0.0, inward_y, 0.2).normalize(), false);
        }
        add_arm_against(
            2,
            1,
            0.84 * pose.neutral_arm_belly_clear[side],
            false,
            Vec3::new(-0.5, inward_y, 0.4).normalize(),
            false,
        );
        add_arm_against(
            3,
            2,
            0.84 * pose.neutral_arm_butt_clear[side],
            false,
            Vec3::new(0.5, inward_y, 0.5).normalize(),
            true,
        );
    }

    // 4. Self Tapered Legs, Calves, Heels & Forefeet/Toes vs Breasts, Belly and Butt.
    for (side, leg_cur, leg_0, leg_1) in [
        (0usize, pose.leg_l_skel, pose_t0.leg_l_skel, pose_t1.leg_l_skel),
        (1usize, pose.leg_r_skel, pose_t0.leg_r_skel, pose_t1.leg_r_skel),
    ] {
        let Some(pts) = leg_cur else {
            continue;
        };
        let pts0 = leg_0.unwrap_or(pts);
        let pts1 = leg_1.unwrap_or(pts);
        let [r_thigh, r_calf, r_foot] = pose.leg_radii[side];

        let mid = pts[0].lerp(pts[1], 0.42);
        let mid0 = pts0[0].lerp(pts0[1], 0.42);
        let mid1 = pts1[0].lerp(pts1[1], 0.42);
        let shin = pts[1].lerp(pts[2], 0.55);
        let shin0 = pts0[1].lerp(pts0[2], 0.55);
        let shin1 = pts1[1].lerp(pts1[2], 0.55);

        // (a) Distal Thigh, Tapered Calf & Foot/Toes against Breasts (mChest, bone 0).
        let (mt_c, vmt_c) = to_bone(0, mid, mid0, mid1);
        let (kn_c, vkn_c) = to_bone(0, pts[1], pts0[1], pts1[1]);
        let (sh_c, vsh_c) = to_bone(0, shin, shin0, shin1);
        let (an_c, van_c) = to_bone(0, pts[2], pts0[2], pts1[2]);
        let (ft_c, vft_c) = to_bone(0, pts[3], pts0[3], pts1[3]);
        for target in 0..=1 {
            for (sa, sb, va, vb, r_seg) in [
                (mt_c, kn_c, vmt_c, vkn_c, r_thigh * 0.92),
                (kn_c, sh_c, vkn_c, vsh_c, r_calf),
                (sh_c, an_c, vsh_c, van_c, r_calf * 0.76),
                (an_c, ft_c, van_c, vft_c, r_foot),
            ] {
                let mut push = capsule_contact_accel(
                    target,
                    p[target],
                    du[target],
                    sa,
                    sb,
                    va,
                    vb,
                    pose.skin_depths,
                    pose.radii,
                    r_seg,
                    f32::INFINITY,
                    Vec3::Z,
                );
                push.x = push.x.min(0.0);
                f[target] += push;
            }
        }

        // (b) Distal Thigh, Tapered Calf & Foot/Toes against Belly (mTorso, bone 1).
        let (mt_t, vmt_t) = to_bone(1, mid, mid0, mid1);
        let (kn_t, vkn_t) = to_bone(1, pts[1], pts0[1], pts1[1]);
        let (sh_t, vsh_t) = to_bone(1, shin, shin0, shin1);
        let (an_t, van_t) = to_bone(1, pts[2], pts0[2], pts1[2]);
        let (ft_t, vft_t) = to_bone(1, pts[3], pts0[3], pts1[3]);
        for (sa, sb, va, vb, r_seg) in [
            (mt_t, kn_t, vmt_t, vkn_t, r_thigh * 0.90),
            (kn_t, sh_t, vkn_t, vsh_t, r_calf),
            (sh_t, an_t, vsh_t, van_t, r_calf * 0.76),
            (an_t, ft_t, van_t, vft_t, r_foot),
        ] {
            let mut push = capsule_contact_accel(
                2,
                p[2],
                du[2],
                sa,
                sb,
                va,
                vb,
                pose.skin_depths,
                pose.radii,
                r_seg,
                f32::INFINITY,
                Vec3::Z,
            );
            push.x = push.x.min(0.0);
            f[2] += push;
        }

        // (c) Tapered Calf & Foot/Heel/Toes against Butt (mPelvis, bone 2).
        let (kn_p, vkn_p) = to_bone(2, pts[1], pts0[1], pts1[1]);
        let (sh_p, vsh_p) = to_bone(2, shin, shin0, shin1);
        let (an_p, van_p) = to_bone(2, pts[2], pts0[2], pts1[2]);
        let (ft_p, vft_p) = to_bone(2, pts[3], pts0[3], pts1[3]);
        for (sa, sb, va, vb, r_seg) in [
            (kn_p, sh_p, vkn_p, vsh_p, r_calf),
            (sh_p, an_p, vsh_p, van_p, r_calf * 0.78),
            (an_p, ft_p, van_p, vft_p, r_foot),
        ] {
            let mut push = capsule_contact_accel(
                3,
                p[3],
                du[3],
                sa,
                sb,
                va,
                vb,
                pose.skin_depths,
                pose.radii,
                r_seg,
                f32::INFINITY,
                Vec3::Z,
            );
            push.x = push.x.max(0.0);
            f[3] += push;
        }
    }

    // 5. External Colliders: solid world objects, terrain, and nearby avatars' limbs.
    let parent_bone = [0usize, 0, 1, 2];
    for target in 0..4 {
        let b_idx = parent_bone[target];
        // True world velocity of the soft tissue expressed in parent-bone local space
        // (locomotion + spine/pelvis rotation + local spring velocity), so walking,
        // dancing or turning into a static prim/mesh produces full dynamic impact bounce!
        let v_tissue_world = bone_vel_loc[b_idx] + bone_omega_loc[b_idx].cross(p[target]) + du[target];
        for (slot_idx, c) in pose.contacts[target].iter().enumerate() {
            if !c.active {
                continue;
            }
            // Include Build-gizmo / scripted `llSetPos` surface velocity when `o.velocity == 0`.
            let c0 = pose_t0.contacts[target][slot_idx];
            let c1 = pose_t1.contacts[target][slot_idx];
            let gizmo_vn = if inv_dt > 0.0 && c.velocity == Vec3::ZERO && c0.active && c1.active && c0.normal.dot(c1.normal) > 0.75 {
                ((c1.point - c0.point).dot(c.normal) * inv_dt).clamp(-MAX_COLLIDER_VEL, MAX_COLLIDER_VEL)
            } else {
                0.0
            };
            let push = if c.planar {
                let signed_d = (p[target] + c.tissue_offset - c.point).dot(c.normal);
                if signed_d < c.radius && signed_d > -0.18 {
                    let pen = (c.radius - signed_d).min(0.065);
                    let n = c.normal;
                    let rel_vn = (v_tissue_world - c.velocity).dot(n) - gizmo_vn;
                    let hertz = 1350.0 * pen * pen.sqrt();
                    let damp = if rel_vn < 0.0 {
                        -36.0 * rel_vn * (pen / 0.012).clamp(0.35, 1.0)
                    } else {
                        0.0
                    };
                    n * (hertz + damp).min(48.0)
                } else {
                    Vec3::ZERO
                }
            } else {
                let diff = p[target] + c.tissue_offset - c.point;
                let dist = diff.length();
                if dist < c.radius {
                    let pen = (c.radius - dist).min(0.065);
                    let n = if dist > 1e-5 { diff / dist } else { c.normal };
                    let rel_vn = (v_tissue_world - c.velocity).dot(n) - gizmo_vn;
                    let r_col = if c.shape_radius > 0.0 { c.shape_radius } else { 0.040 };
                    let mag = two_stage_adipose_push(pen, r_col, rel_vn, 1150.0, 32.0);
                    n * mag.min(45.0)
                } else {
                    Vec3::ZERO
                }
            };
            let mut clamped = push;
            if target == 3 {
                clamped.x = clamped.x.max(0.0);
            } else {
                clamped.x = clamped.x.min(0.0);
            }
            f[target] += clamped;
        }
    }

    f
}

/// Two-stage subcutaneous adipose contact response:
/// 1. For narrow indenters (`r_seg < 30 mm`, e.g. `6.4–8.8 mm` fingers), the first
///    `~11 mm` of penetration (`pre_yield`) yields locally into the GPU fat dimple
///    while transferring only a gentle living preload (`85 * pen`) to the bone spring.
/// 2. Deeper presses (`pen > pre_yield`) or broad limbs (`r_seg >= 30 mm`) engage
///    area-scaled Hertzian viscoelastic resistance (`k * pen^{3/2} + c * v_impact`),
///    pushing the bulk soft-tissue mass away naturally.
#[inline]
fn two_stage_adipose_push(pen: f32, r_seg: f32, rel_vn: f32, k_hertz: f32, c_damp: f32) -> f32 {
    let fine_t = ((r_seg - 0.009) / (0.030 - 0.009)).clamp(0.0, 1.0);
    let fine = 1.0 - fine_t * fine_t * (3.0 - 2.0 * fine_t);
    let pre_yield = 0.011 * fine;
    let area_k = (r_seg.max(0.005) / 0.040).sqrt().clamp(0.46, 1.05);
    let preload = 85.0 * pen.min(pre_yield);
    let deep_pen = (pen - 0.82 * pre_yield).max(0.0);
    let hertz = preload + (k_hertz * area_k) * deep_pen * deep_pen.sqrt();
    let damp = if rel_vn < 0.0 {
        let ramp = (pen / (pre_yield + 0.008)).clamp(0.28, 1.0);
        -c_damp * area_k * rel_vn * ramp
    } else {
        0.0
    };
    hertz + damp
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn capsule_contact_accel(
    target: usize,
    p_tissue: Vec3,
    v_tissue: Vec3,
    seg_a: Vec3,
    seg_b: Vec3,
    vel_a: Vec3,
    vel_b: Vec3,
    skin_depths: [f32; 4],
    radii: [f32; 4],
    r_seg: f32,
    cap_clear: f32,
    fallback_n: Vec3,
) -> Vec3 {
    let ab = seg_b - seg_a;
    let len_sq = ab.length_squared();
    let t = if len_sq > 1e-8 {
        ((p_tissue - seg_a).dot(ab) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let closest = seg_a + ab * t;
    let diff = p_tissue - closest;
    let dist = diff.length();
    let r_skin = directional_skin_radius(target, -diff, skin_depths, radii);
    let r_eff = (r_skin + r_seg).min(cap_clear);
    if dist >= r_eff {
        return Vec3::ZERO;
    }
    let pen = (r_eff - dist).min(0.065);
    let n = if dist > 1e-5 { diff / dist } else { fallback_n };
    let v_seg = vel_a.lerp(vel_b, t);
    let rel_vn = (v_tissue - v_seg).dot(n);
    let mag = two_stage_adipose_push(pen, r_seg, rel_vn, 1100.0, 32.0);
    n * mag.min(45.0)
}

fn lerp_pose(a: &PoseContext, b: &PoseContext, f: f32) -> PoseContext {
    let lerp_opt2 = |x: Option<[Vec3; 2]>, y: Option<[Vec3; 2]>| match (x, y) {
        (Some(u), Some(v)) => Some([u[0].lerp(v[0], f), u[1].lerp(v[1], f)]),
        (_, Some(v)) => Some(v),
        (Some(u), None) => Some(u),
        (None, None) => None,
    };
    let lerp_opt3 = |x: Option<[Vec3; 3]>, y: Option<[Vec3; 3]>| match (x, y) {
        (Some(u), Some(v)) => Some([u[0].lerp(v[0], f), u[1].lerp(v[1], f), u[2].lerp(v[2], f)]),
        (_, Some(v)) => Some(v),
        (Some(u), None) => Some(u),
        (None, None) => None,
    };
    let lerp_opt4 = |x: Option<[Vec3; 4]>, y: Option<[Vec3; 4]>| match (x, y) {
        (Some(u), Some(v)) => Some(std::array::from_fn(|i| u[i].lerp(v[i], f))),
        (_, Some(v)) => Some(v),
        (Some(u), None) => Some(u),
        (None, None) => None,
    };
    let wrist_near_trunk = |arm_a: Option<[Vec3; 4]>, arm_b: Option<[Vec3; 4]>| -> bool {
        let check = |pts: [Vec3; 4], bones: [(Vec3, Quat); 3]| bones.iter().any(|(bp, _)| bp.distance_squared(pts[2]) < 0.42 * 0.42);
        arm_a.is_some_and(|pa| check(pa, a.bone_skel)) || arm_b.is_some_and(|pb| check(pb, b.bone_skel))
    };
    let lerp_fingers = |x: Option<[[Vec3; 3]; 5]>, y: Option<[[Vec3; 3]; 5]>, active: bool| {
        if !active {
            return y.or(x);
        }
        match (x, y) {
            (Some(u), Some(v)) => Some(std::array::from_fn(|fi| {
                [u[fi][0].lerp(v[fi][0], f), u[fi][1].lerp(v[fi][1], f), u[fi][2].lerp(v[fi][2], f)]
            })),
            (_, Some(v)) => Some(v),
            (Some(u), None) => Some(u),
            (None, None) => None,
        }
    };
    let contacts: ExternalContacts = std::array::from_fn(|t| {
        std::array::from_fn(|i| {
            let cb = b.contacts[t][i];
            if cb.active
                && let Some(ca) = a.contacts[t]
                    .iter()
                    .find(|c| c.active && c.source == cb.source && c.planar == cb.planar && c.normal.dot(cb.normal) > 0.5)
            {
                LocalContact {
                    tissue_offset: ca.tissue_offset.lerp(cb.tissue_offset, f),
                    point: ca.point.lerp(cb.point, f),
                    normal: ca.normal.lerp(cb.normal, f).normalize_or(cb.normal),
                    velocity: ca.velocity.lerp(cb.velocity, f),
                    radius: ca.radius + (cb.radius - ca.radius) * f,
                    shape_radius: ca.shape_radius + (cb.shape_radius - ca.shape_radius) * f,
                    patch_extent: ca.patch_extent + (cb.patch_extent - ca.patch_extent) * f,
                    ..cb
                }
            } else {
                cb
            }
        })
    });

    PoseContext {
        levers: std::array::from_fn(|i| a.levers[i].lerp(b.levers[i], f)),
        radii: std::array::from_fn(|i| a.radii[i] + (b.radii[i] - a.radii[i]) * f),
        skin_depths: std::array::from_fn(|i| a.skin_depths[i] + (b.skin_depths[i] - a.skin_depths[i]) * f),
        bone_skel: std::array::from_fn(|i| {
            (
                a.bone_skel[i].0.lerp(b.bone_skel[i].0, f),
                a.bone_skel[i].1.slerp(b.bone_skel[i].1, f).normalize(),
            )
        }),
        neutral_arm_clear: [
            a.neutral_arm_clear[0] + (b.neutral_arm_clear[0] - a.neutral_arm_clear[0]) * f,
            a.neutral_arm_clear[1] + (b.neutral_arm_clear[1] - a.neutral_arm_clear[1]) * f,
        ],
        neutral_arm_belly_clear: [
            a.neutral_arm_belly_clear[0] + (b.neutral_arm_belly_clear[0] - a.neutral_arm_belly_clear[0]) * f,
            a.neutral_arm_belly_clear[1] + (b.neutral_arm_belly_clear[1] - a.neutral_arm_belly_clear[1]) * f,
        ],
        neutral_arm_butt_clear: [
            a.neutral_arm_butt_clear[0] + (b.neutral_arm_butt_clear[0] - a.neutral_arm_butt_clear[0]) * f,
            a.neutral_arm_butt_clear[1] + (b.neutral_arm_butt_clear[1] - a.neutral_arm_butt_clear[1]) * f,
        ],
        head_skel: lerp_opt2(a.head_skel, b.head_skel),
        head_face_skel: lerp_opt3(a.head_face_skel, b.head_face_skel),
        head_radius: a.head_radius + (b.head_radius - a.head_radius) * f,
        arm_l_skel: lerp_opt4(a.arm_l_skel, b.arm_l_skel),
        arm_r_skel: lerp_opt4(a.arm_r_skel, b.arm_r_skel),
        arm_radii: [
            a.arm_radii[0] + (b.arm_radii[0] - a.arm_radii[0]) * f,
            a.arm_radii[1] + (b.arm_radii[1] - a.arm_radii[1]) * f,
        ],
        forearm_radii: [
            a.forearm_radii[0] + (b.forearm_radii[0] - a.forearm_radii[0]) * f,
            a.forearm_radii[1] + (b.forearm_radii[1] - a.forearm_radii[1]) * f,
        ],
        hand_radii: [
            a.hand_radii[0] + (b.hand_radii[0] - a.hand_radii[0]) * f,
            a.hand_radii[1] + (b.hand_radii[1] - a.hand_radii[1]) * f,
        ],
        palm_radii: [
            a.palm_radii[0] + (b.palm_radii[0] - a.palm_radii[0]) * f,
            a.palm_radii[1] + (b.palm_radii[1] - a.palm_radii[1]) * f,
        ],
        fingers_l_skel: lerp_fingers(a.fingers_l_skel, b.fingers_l_skel, wrist_near_trunk(a.arm_l_skel, b.arm_l_skel)),
        fingers_r_skel: lerp_fingers(a.fingers_r_skel, b.fingers_r_skel, wrist_near_trunk(a.arm_r_skel, b.arm_r_skel)),
        finger_radii: [
            std::array::from_fn(|j| a.finger_radii[0][j] + (b.finger_radii[0][j] - a.finger_radii[0][j]) * f),
            std::array::from_fn(|j| a.finger_radii[1][j] + (b.finger_radii[1][j] - a.finger_radii[1][j]) * f),
        ],
        leg_l_skel: lerp_opt4(a.leg_l_skel, b.leg_l_skel),
        leg_r_skel: lerp_opt4(a.leg_r_skel, b.leg_r_skel),
        leg_radii: [
            std::array::from_fn(|j| a.leg_radii[0][j] + (b.leg_radii[0][j] - a.leg_radii[0][j]) * f),
            std::array::from_fn(|j| a.leg_radii[1][j] + (b.leg_radii[1][j] - a.leg_radii[1][j]) * f),
        ],
        thigh_pelvis: [
            if a.thigh_pelvis[0] == b.thigh_pelvis[0] {
                a.thigh_pelvis[0]
            } else {
                a.thigh_pelvis[0].lerp(b.thigh_pelvis[0], f).normalize_or(Vec3::NEG_Z)
            },
            if a.thigh_pelvis[1] == b.thigh_pelvis[1] {
                a.thigh_pelvis[1]
            } else {
                a.thigh_pelvis[1].lerp(b.thigh_pelvis[1], f).normalize_or(Vec3::NEG_Z)
            },
        ],
        contacts,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use crate::scene::body_physics::{BodyPhysics, Config, Mode};
    use std::time::Duration;

    fn sample_behavior(max_effect: f32) -> Behavior {
        Behavior {
            mass: 0.2,
            gravity: 0.0,
            drag: 0.5,
            max_effect,
            spring: 25.0,
            gain: 35.0,
            damping: 0.2,
        }
    }

    fn all_params(max_effect: f32) -> Params {
        Params::with(false, [Some(sample_behavior(max_effect)); 6])
    }

    fn default_pose(erig: &EnhancedRig, rig: &Rig) -> (SkeletonBase, Vec<[[f32; 4]; 4]>, PoseContext) {
        let base = SkeletonBase {
            local_pos: rig.local_pos.clone(),
            scale: rig.scale.clone(),
        };
        let mut rot = rig.local_rot.clone();
        // Relaxed standing arms hanging down (`-90°` around X on left, `+90°` on right).
        if let Some(a) = erig.arm_l {
            rot[a.shoulder] = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        }
        if let Some(a) = erig.arm_r {
            rot[a.shoulder] = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        }
        let palette: Vec<[[f32; 4]; 4]> = rig
            .world_with(&rot, Vec3::ZERO, &base.local_pos, &base.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect();
        let pose = PoseContext::from_palette(erig, rig, &base, &palette);
        (base, palette, pose)
    }

    #[test]
    fn soft_limiter_is_c2_continuous_and_strictly_bounded() {
        assert_eq!(soft_limit(0.0), 0.0);
        assert!((soft_limit(0.5) - 0.5).abs() < 1e-6);
        assert!((soft_limit(-0.5) + 0.5).abs() < 1e-6);

        let eps = 1e-4;
        let f_lo = soft_limit(SOFT_KNEE - eps);
        let f_mid = soft_limit(SOFT_KNEE);
        let f_hi = soft_limit(SOFT_KNEE + eps);
        let d_left = (f_mid - f_lo) / eps;
        let d_right = (f_hi - f_mid) / eps;
        assert!((d_left - 1.0).abs() < 1e-3 && (d_right - 1.0).abs() < 1e-3);
        let d2 = (f_hi - 2.0 * f_mid + f_lo) / (eps * eps);
        assert!(d2.abs() < 5e-2, "C2 continuity at knee: d2={d2}");

        let mut prev = -1.0;
        for k in -200..=200 {
            let q = k as f32 * 0.1;
            let y = soft_limit(q);
            assert!((-1.0..=1.0).contains(&y), "bounded within [-1, 1]: q={q}, y={y}");
            if q.abs() < 3.0 {
                assert!(y.abs() < 1.0, "strictly sub-unit before asymptotic saturation: q={q}, y={y}");
            }
            assert!(y >= prev, "monotonic: {prev} -> {y}");
            prev = y;
        }
    }

    #[test]
    fn max_effect_is_hard_cap_and_zero_means_zero_motion() {
        for &(min, max) in &[(-3.0f32, 3.0f32), (-1.25, 1.25), (-2.0, 2.0), (-1.0, 1.0)] {
            for &s in &[-50.0, -2.0, -0.5, 0.0, 0.5, 2.0, 50.0] {
                assert_eq!(mode_to_weight(s, 0.0, 1.0, min, max), 0.0, "MaxEffect 0 must not move");
                assert_eq!(mode_to_weight(s, 1.5, 0.0, min, max), 0.0, "strength 0 must not move");
                assert_eq!(butt_volume_weight(s, 0.0, 1.0, min, max), 0.0, "Butt MaxEffect 0 must not move");
                assert_eq!(butt_volume_weight(s, 3.0, 0.0, min, max), 0.0, "Butt strength 0 must not move");
                for &effect in &[0.2, 0.5, 1.0, 2.0, 3.0] {
                    let legacy_max = (min + (max - min) * (0.5 + 0.5 * effect)).clamp(min, max);
                    let legacy_min = (min + (max - min) * (0.5 - 0.5 * effect)).clamp(min, max);
                    let w = mode_to_weight(s, effect, 1.0, min, max);
                    assert!(
                        w >= legacy_min - 1e-6 && w <= legacy_max + 1e-6,
                        "Enhanced {w} exceeded Legacy [{legacy_min}, {legacy_max}] at effect={effect}, s={s}"
                    );
                }
            }
        }
        // Butt volume slider continues scaling monotonically across 0.5 -> 1.0 -> 2.0 -> 3.0!
        let b05 = butt_volume_weight(1.2, 0.5, 1.0, -1.0, 1.0);
        let b10 = butt_volume_weight(1.2, 1.0, 1.0, -1.0, 1.0);
        let b20 = butt_volume_weight(1.2, 2.0, 1.0, -1.0, 1.0);
        let b30 = butt_volume_weight(1.2, 3.0, 1.0, -1.0, 1.0);
        assert!(
            0.4 < b05 && b05 < b10 && b10 < b20 && b20 < b30 && b30 > 2.5,
            "Butt slider scales visibly up to max 3.0: {b05}, {b10}, {b20}, {b30}"
        );
    }

    #[test]
    fn standing_rest_leaves_shape_unchanged_without_false_collisions() {
        let lib = AvatarLibrary::load();
        let prig = PhysicsRig::new(&lib.shape_params, &lib.rig).expect("physics rig");
        let erig = prig.enhanced().expect("enhanced rig");
        let (base, palette, _) = default_pose(erig, &lib.rig);
        let params = all_params(3.0);
        let start = Instant::now();
        let mut physics = BodyPhysics::new(start);
        let mut offsets = Vec::new();
        for k in 0..180 {
            physics.update_frame(
                Mode::Enhanced,
                1.0,
                &prig,
                &lib.rig,
                &base,
                &params,
                start + Duration::from_millis(k * 16),
                (Vec3::new(0.0, 0.0, 1.0), Quat::IDENTITY),
                &palette,
                Default::default(),
            );
            physics.offsets(&prig, &params, &mut offsets);
            for &(_, o) in &offsets {
                assert!(o.length() < 1e-5, "standing idle must stay at rest: {offsets:?}");
            }
        }
    }

    #[test]
    fn cheek_springs_follow_each_femur_and_work_without_contact_deformation() {
        let lib = AvatarLibrary::load();
        let prig = PhysicsRig::new(&lib.shape_params, &lib.rig).unwrap();
        let rig = prig.enhanced().unwrap();
        let (base, mut palette, mut pose) = default_pose(rig, &lib.rig);
        palette.resize(crate::scene::anim::PALETTE_JOINTS, [[0.0; 4]; 4]);
        let idx = crate::scene::anim::AVATAR_SOFT_DEFORM;
        let bones = pose.bone_skel;
        let params = all_params(1.5).with_soft_deform(crate::scene::body_physics::SoftDeform {
            breasts: 0.0,
            belly: 0.0,
            butt: 0.0,
            bulge: 0.0,
        });
        let start = Instant::now();
        for moving in 0..2 {
            let mut state = EnhancedPhysics::new(start);
            let mut peak = 0.0f32;
            for i in 0..100 {
                let t = i as f32 / 60.0;
                pose.thigh_pelvis = [Vec3::NEG_Z; 2];
                pose.thigh_pelvis[moving] = Vec3::new(0.42 * (t * 7.5).sin(), 0.0, -1.0).normalize();
                state.update(rig, &params, start + Duration::from_secs_f32(t), bones, pose);
                state.write_soft_deform(rig, &lib.rig, &base, &params, 1.0, &mut palette);
                if i == 0 {
                    assert_eq!(palette[idx][3][3], 0.0);
                } else if palette[idx][3][3] == aurora_render::AVATAR_SOFT_MARK {
                    let motion = palette[idx + 4 + MAX_SOFT_INDENTERS][3];
                    peak = peak.max(motion[2 * moving + 1].abs());
                    assert!(motion[2 * (1 - moving) + 1].abs() < 1e-6);
                    assert_eq!(palette[idx + 1][3][1], 0.0);
                }
            }
            assert!(peak > 0.003, "local vertical stride response {peak}");
            state.write_soft_deform(rig, &lib.rig, &base, &params, 0.0, &mut palette);
            assert_eq!(palette[idx][3][3], 0.0);
            state.update(rig, &params, start + Duration::from_secs(4), bones, pose);
            assert_eq!(state.cheek_motion(&params.behaviors(), 1.0), [[0.0; 2]; 2]);
        }
    }

    #[test]
    fn shared_wearable_motion_tracks_standard_with_a_small_average_lift() {
        let lib = AvatarLibrary::load();
        let rig = PhysicsRig::new(&lib.shape_params, &lib.rig).unwrap();
        let erig = rig.enhanced().unwrap();
        let (_, _, pose) = default_pose(erig, &lib.rig);
        let start = Instant::now();
        let mut offsets = Vec::new();
        let mut ratios = [0.0; 6];
        let rates = [0.8, 1.2, 1.5, 1.8, 2.1, 2.5, 3.0];
        // Vary frequency and slider settings. Measure travel in metres
        // along the actual driven joint, independently of phase.
        for (i, direction, joint, component) in [
            (0, Vec3::X, erig.pec_l, 1),
            (1, Vec3::Z, erig.pec_l, 2),
            (2, Vec3::Y, erig.pec_l, 1),
            (3, Vec3::Z, erig.butt, 2),
            (4, Vec3::Y, erig.butt, 1),
            (5, Vec3::Z, erig.belly, 2),
        ] {
            let travel = |out: &[(usize, Vec3)]| out.iter().find(|o| o.0 == joint).map_or(0.0, |o| o.1[component]);
            for (effect, mass, spring, damping, drag) in
                [(0.25, 0.2, 25.0, 0.2, 0.0), (0.5, 0.3, 40.0, 0.55, 1.0), (1.0, 0.4, 30.0, 0.8, 3.0)]
            {
                let mut motions = [None; 6];
                motions[i] = Some(Behavior {
                    mass,
                    spring,
                    damping,
                    drag,
                    ..sample_behavior(effect)
                });
                let standard = Params::with(false, motions);
                let enhanced = standard.for_enhanced();
                for rate in rates {
                    let mut legacy = BodyPhysics::new(start);
                    let mut state = EnhancedPhysics::new(start);
                    let mut energy = [0.0_f32; 2];
                    for frame in 0..=360 {
                        let t = frame as f32 / 60.0;
                        let now = start + Duration::from_secs_f32(t);
                        let pos = direction * (0.01 * (t * std::f32::consts::TAU * rate).sin());
                        let bones = [1.5, 1.25, 1.0].map(|h| (Vec3::Z * h + pos, Quat::IDENTITY));
                        legacy.update(&rig, &standard, now, [bones[0], bones[2]]);
                        state.update(erig, &enhanced, now, bones, pose);
                        if frame > 120 {
                            legacy.offsets(&rig, &standard, &mut offsets);
                            energy[0] += travel(&offsets).powi(2);
                            state.offsets(erig, &rig, &enhanced, 1.0, &mut offsets);
                            energy[1] += travel(&offsets).powi(2);
                        }
                    }
                    assert!(energy[0] > 0.0, "axis={i}, rate={rate}");
                    let ratio = (energy[1] / energy[0]).sqrt();
                    assert!((0.1..2.5).contains(&ratio), "axis={i}, rate={rate}, effect={effect}, ratio={ratio}");
                    ratios[i] += ratio / (3 * rates.len()) as f32;
                }
            }
        }
        let mean = ratios.iter().sum::<f32>() / ratios.len() as f32;
        assert!(ratios.iter().all(|r| (0.9..1.4).contains(r)), "axis ratios={ratios:?}");
        assert!((1.04..1.26).contains(&mean), "mean={mean}, axis ratios={ratios:?}");
    }

    #[test]
    fn translation_adjustment_is_bounded_and_forgets_idle_or_replaced_layers() {
        let layer = sample_behavior(0.5);
        for (axis, lower, upper) in [(0, 0.52, 4.5), (1, 0.52, 4.5), (3, 0.18, 1.8), (5, 0.52, 4.5)] {
            let mut response = TranslationResponse::default();
            let initial = response.advance(axis, layer, layer, 0.0, 0.0);
            let mut previous = initial;
            for n in 0..600 {
                let wave = (n as f32 * 0.1).sin();
                let gain = response.advance(axis, layer, layer, wave * 0.001, wave * 1.5);
                assert!((lower..=upper).contains(&gain));
                assert!((gain - previous).abs() <= 0.0151);
                previous = gain;
            }
            assert!((previous - initial).abs() > 0.01);
            let mut edited = response;
            let changed = sample_behavior(1.0);
            assert_eq!(edited.advance(axis, changed, changed, 0.0, 0.0), initial);
            for _ in 0..90 {
                response.advance(axis, layer, layer, 0.0, 0.0);
            }
            let restart = |r: &mut TranslationResponse| r.advance(axis, layer, layer, 0.001, 1.5);
            assert_eq!(restart(&mut response), restart(&mut TranslationResponse::default()));
        }
    }

    #[test]
    fn removing_the_physics_layer_clears_translation_history_even_between_steps() {
        let lib = AvatarLibrary::load();
        let rig = PhysicsRig::new(&lib.shape_params, &lib.rig).unwrap();
        let erig = rig.enhanced().unwrap();
        let (_, _, pose) = default_pose(erig, &lib.rig);
        let start = Instant::now();
        let mut state = EnhancedPhysics::new(start);
        let fitted = all_params(0.5).for_enhanced();
        let mut bones = [1.5, 1.25, 1.0].map(|h| (Vec3::Z * h, Quat::IDENTITY));
        state.update(erig, &fitted, start, bones, pose);
        bones[0].0.z += 0.01;
        let now = start + Duration::from_millis(20);
        state.update(erig, &fitted, now, bones, pose);
        assert!(state.translations[1].layer.is_some());
        state.update(erig, &Params::appendages_only(false), now, bones, pose);
        assert!(state.translations.iter().all(|state| state.layer.is_none()));
    }
    #[test]
    fn steady_walking_drag_does_not_prime_a_stronger_stop() {
        let walk = |drag| {
            let mut state = TranslationResponse::default();
            let b = Behavior {
                drag,
                ..sample_behavior(1.0)
            };
            for n in 0..600 {
                state.advance(0, b, b, 1.5 * STEP, if n == 0 { 20.0 } else { 0.0 });
            }
            state.advance(0, b, b, 0.0, -20.0)
        };
        assert_eq!(walk(0.0), walk(3.0));
    }
    #[test]
    fn shared_chest_reference_matches_earlier_travel_and_allows_smaller_and_larger_motions() {
        let lib = AvatarLibrary::load();
        let rig = PhysicsRig::new(&lib.shape_params, &lib.rig).unwrap();
        let erig = rig.enhanced().unwrap();
        let (_, _, pose) = default_pose(erig, &lib.rig);
        let start = Instant::now();
        // Exercise actual wearable quantization with three isolated directions.
        // Compare peak-to-peak travel, so a change to the rest height cannot
        // masquerade as restored motion.
        let standard = lib.shape_params.values_with(&[
            (10000, 0.26),
            (10001, 12.25),
            (10002, 3.6),
            (10003, 0.99),
            (10004, 35.75),
            (10005, 41.5),
            (10006, 0.80),
            (10007, 0.45),
            (10008, 30.0),
            (10009, 18.5),
            (10010, 0.81),
            (10029, 0.45),
            (10030, 20.0),
            (10031, 43.5),
            (10032, 0.95),
        ]);
        let weights = lib.shape_params.effective_weights(&standard);
        let layer = Params::from_weights(&rig, &weights, false).unwrap();
        let reference = |max_effect, spring, gain, damping| Behavior {
            mass: 0.45,
            gravity: 15.6,
            drag: 3.6,
            max_effect,
            spring,
            gain,
            damping,
        };
        let travel = |params: &Params, direction: Vec3, axis: usize, hz: f32| {
            let mut simulation = EnhancedPhysics::new(start);
            let mut out = Vec::new();
            let mut low = f32::INFINITY;
            let mut high = f32::NEG_INFINITY;
            let mut resting = 0.0;
            for frame in 0..=480 {
                let t = frame as f32 / 60.0;
                let delta = if frame < 240 {
                    0.01 * (t * std::f32::consts::TAU * hz).sin()
                } else {
                    0.0
                };
                let bones = [1.5, 1.25, 1.0].map(|z| (Vec3::Z * z + direction * delta, Quat::IDENTITY));
                simulation.update(erig, params, start + Duration::from_secs_f32(t), bones, pose);
                simulation.offsets(erig, &rig, params, 1.0, &mut out);
                let pos = out.iter().find(|o| o.0 == erig.pec_l).map_or(0.0, |o| o.1[axis]);
                if (90..240).contains(&frame) {
                    low = low.min(pos);
                    high = high.max(pos);
                }
                if frame == 450 {
                    resting = pos;
                }
                if frame == 480 {
                    assert!((pos - resting).abs() < 0.0002, "did not settle: {resting} to {pos}");
                }
            }
            high - low
        };
        for (index, direction, axis, target) in [
            (0, Vec3::X, 1, reference(0.45, 30.0, 18.8, 0.81)),
            (1, Vec3::Z, 2, reference(3.0, 66.5, 41.6, 0.05)),
            (2, Vec3::Y, 1, reference(1.44, 20.0, 43.6, 0.775)),
        ] {
            let mut motions = [None; 6];
            motions[index] = Some(target);
            let before = Params::with(false, motions);
            motions[index] = layer.behaviors()[index];
            let fitted = Params::with(false, motions).for_enhanced();
            let adjust = |amount: f32, gain: f32| {
                let mut changed = motions;
                let b = changed[index].as_mut().unwrap();
                b.max_effect *= amount;
                b.gain *= gain;
                Params::with(false, changed).for_enhanced()
            };
            for hz in [1.5, 2.0, 2.5] {
                let expected = travel(&before, direction, axis, hz);
                let actual = travel(&fitted, direction, axis, hz);
                if hz == 2.0 {
                    let less = travel(&adjust(0.5, 1.0), direction, axis, hz);
                    // Bounce is already close to the top of the effect slider.
                    let more = travel(&adjust(1.0, 1.2), direction, axis, hz);
                    assert!(less < 0.9 * actual && more > actual, "axis={index}: {less}, {actual}, {more}");
                }
                assert!(expected > 0.0001);
                assert!(
                    (actual - expected).abs() < 0.1 * expected,
                    "motion {index} at {hz} Hz: expected {expected} m, got {actual} m"
                );
            }
        }
    }

    #[test]
    fn chest_reference_tolerates_wearable_quantization_and_keeps_legacy_values() {
        for n in [-1.0, 0.0, 1.0] {
            let b = Behavior {
                mass: 0.26 + n / 255.0,
                gravity: 12.25 + n * 30.0 / 255.0,
                drag: 3.6 + n * 10.0 / 255.0,
                ..sample_behavior(0.5)
            };
            let original = Params::with(false, [Some(b); 6]);
            let fitted = original.for_enhanced();
            let inputs = fitted.standard.unwrap();
            assert_eq!(original.behaviors(), [Some(b); 6]);
            assert!(inputs[..3].iter().all(Option::is_none));
            assert!(inputs[3..].iter().all(|input| input.unwrap().weight == 1.0));
            assert_eq!(fitted.behaviors()[1].unwrap().max_effect, 1.5);
        }
    }

    #[test]
    fn shared_pelvis_translation_has_comparable_travel_in_both_solvers() {
        let lib = AvatarLibrary::load();
        let rig = PhysicsRig::new(&lib.shape_params, &lib.rig).unwrap();
        let erig = rig.enhanced().unwrap();
        let (_, _, pose) = default_pose(erig, &lib.rig);
        let start = Instant::now();
        let mut offsets = Vec::new();
        let travel = |out: &[(usize, Vec3)]| out.iter().find(|o| o.0 == erig.butt).map_or(0.0, |o| o.1.z);
        // Match the input both viewers see. Keep the independent stride and
        // angular drives idle, and compare peak excursions rather than phases.
        for effect in [0.25, 0.5, 1.0] {
            let mut motions = [None; 6];
            motions[3] = Some(Behavior {
                drag: 0.0,
                ..sample_behavior(effect)
            });
            let standard = Params::with(false, motions);
            let enhanced = standard.for_enhanced();
            for rate in [1.5, 2.1] {
                let mut legacy = BodyPhysics::new(start);
                let mut state = EnhancedPhysics::new(start);
                let mut legacy_peak = 0.0_f32;
                let mut enhanced_peak = 0.0_f32;
                for frame in 0..=240 {
                    let t = frame as f32 / 60.0;
                    let now = start + Duration::from_secs_f32(t);
                    let z = 0.01 * (t * std::f32::consts::TAU * rate).sin();
                    let bones = [1.5, 1.25, 1.0].map(|height| (Vec3::Z * (height + z), Quat::IDENTITY));
                    legacy.update(&rig, &standard, now, [bones[0], bones[2]]);
                    state.update(erig, &enhanced, now, bones, pose);
                    if frame > 60 {
                        legacy.offsets(&rig, &standard, &mut offsets);
                        legacy_peak = legacy_peak.max(travel(&offsets).abs());
                        state.offsets(erig, &rig, &enhanced, 1.0, &mut offsets);
                        enhanced_peak = enhanced_peak.max(travel(&offsets).abs());
                    }
                }
                assert!(legacy_peak > 0.001);
                assert!(
                    (0.4..1.6).contains(&(enhanced_peak / legacy_peak)),
                    "effect={effect}, rate={rate}, standard={legacy_peak}, enhanced={enhanced_peak}"
                );
            }
            motions[3].as_mut().unwrap().gravity = 4.0;
            let standard = Params::with(false, motions);
            let enhanced = standard.for_enhanced();
            let bones = [1.5, 1.25, 1.0].map(|height| (Vec3::Z * height, Quat::IDENTITY));
            let mut legacy = BodyPhysics::new(start);
            let mut state = EnhancedPhysics::new(start);
            legacy.update(&rig, &standard, start, [bones[0], bones[2]]);
            state.update(erig, &enhanced, start, bones, pose);
            legacy.offsets(&rig, &standard, &mut offsets);
            let sag = travel(&offsets);
            state.offsets(erig, &rig, &enhanced, 1.0, &mut offsets);
            assert!(sag < 0.0 && (travel(&offsets) - sag).abs() < 0.0001);
        }
    }

    #[test]
    fn belly_alone_follows_steps_and_pelvis_motion_then_settles() {
        let lib = AvatarLibrary::load();
        let rig = PhysicsRig::new(&lib.shape_params, &lib.rig).unwrap();
        let erig = rig.enhanced().unwrap();
        let (_, _, base) = default_pose(erig, &lib.rig);
        let start = Instant::now();
        let run = |effect: f32, gain: f32, stride: bool, fps: u32| {
            let mut motions = [None; 6];
            motions[5] = Some(Behavior {
                gain,
                gravity: 2.0,
                ..sample_behavior(effect)
            });
            let params = Params::with(false, motions).for_enhanced();
            let mut state = EnhancedPhysics::new(start);
            let mut out = Vec::new();
            let mut weights = Vec::new();
            let mut low = f32::INFINITY;
            let mut high = f32::NEG_INFINITY;
            let mut rest = 0.0;
            for frame in 0..=8 * fps {
                let t = frame as f32 / fps as f32;
                let wave = if frame < 4 * fps { (std::f32::consts::TAU * t).sin() } else { 0.0 };
                let mut pose = base;
                // Keep the torso still. Exercise each source in isolation,
                // without butt physics or a leg touching the belly.
                let swing = if stride { 0.42 * wave } else { 0.0 };
                pose.thigh_pelvis = [swing, -swing].map(|x| Vec3::new(x, 0.0, -1.0).normalize());
                let mut bones = [1.5, 1.25, 1.0].map(|h| (Vec3::Z * h, Quat::IDENTITY));
                if !stride {
                    bones[2].0.z += 0.015 * wave;
                }
                state.update(erig, &params, start + Duration::from_secs_f32(t), bones, pose);
                let mut travel = |strength| {
                    let scale = TissueStrength {
                        master: 1.0,
                        parts: [1.0, strength, 1.0],
                    };
                    state.offsets(erig, &rig, &params, scale, &mut out);
                    assert!(out.iter().all(|o| o.0 == erig.belly));
                    out.first().map_or(0.0, |o| o.1.z)
                };
                let z = travel(1.0);
                assert!(z.abs() <= 0.05001);
                assert!((travel(0.5) - 0.5 * z).abs() < 1e-6);
                assert_eq!(travel(0.0), 0.0);
                state.driven_weights(&rig, &params, 1.0, &mut weights);
                let torso = weights.iter().find(|w| w.0 == 1204).unwrap();
                assert!((z - 0.05 * torso.1).abs() < 1e-6);
                if frame == 0 {
                    rest = z;
                } else if (2 * fps..4 * fps).contains(&frame) {
                    low = low.min(z);
                    high = high.max(z);
                } else if frame == 8 * fps {
                    assert!((z - rest).abs() < 0.0001, "rest={rest}, final={z}");
                }
            }
            (high - low, rest)
        };
        let (gentle, _) = run(0.5, 35.0, true, 60);
        let (full, rest) = run(1.0, 35.0, true, 60);
        let (strong, high_rest) = run(1.0, 100.0, true, 60);
        assert!(gentle > 0.001 && full > 2.0 * gentle, "half={gentle}, full={full}");
        assert!(strong > 1.25 * full && strong < 0.045, "full={full}, strong={strong}");
        assert!((rest - high_rest).abs() < 1e-6);
        assert!(run(1.0, 35.0, false, 60).0 > 0.0005);
        for fps in [30, 120] {
            let other = run(1.0, 35.0, true, fps).0;
            assert!((other - full).abs() < 0.15 * full, "{fps} fps: {other}, 60 fps: {full}");
        }
    }

    #[test]
    fn butt_responds_strongly_to_hip_stride_and_max_slider_settings() {
        let lib = AvatarLibrary::load();
        let prig = PhysicsRig::new(&lib.shape_params, &lib.rig).expect("physics rig");
        let erig = prig.enhanced().expect("enhanced rig");
        let (_, _, base_pose) = default_pose(erig, &lib.rig);
        let bones = [
            (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY),
            (Vec3::new(0.0, 0.0, 1.25), Quat::IDENTITY),
            // Stationary pelvis root (simulating constant-velocity grid locomotion)!
            (Vec3::new(0.0, 0.0, 1.0), Quat::IDENTITY),
        ];

        let run_stride = |effect: f32| -> (f32, f32) {
            let params = all_params(effect);
            let start = Instant::now();
            let mut enh = EnhancedPhysics::new(start);
            let mut peak_z = 0.0f32;
            let mut peak_y = 0.0f32;
            let mut out = Vec::new();
            for k in 0..=120 {
                let t = k as f32 / 60.0;
                let swing = 0.55 * (t * std::f32::consts::TAU * 2.0).sin();
                let mut pose = base_pose;
                pose.thigh_pelvis = [Vec3::new(swing, 0.0, -1.0).normalize(), Vec3::new(-swing, 0.0, -1.0).normalize()];
                enh.update(erig, &params, start + Duration::from_secs_f32(t), bones, pose);
                enh.offsets(erig, &prig, &params, 1.0, &mut out);
                let butt = out.iter().find(|o| o.0 == erig.butt).map_or(Vec3::ZERO, |o| o.1);
                peak_z = peak_z.max(butt.z.abs());
                peak_y = peak_y.max(butt.y.abs());
            }
            (peak_z, peak_y)
        };

        let (z_low, y_low) = run_stride(0.5);
        let (z_max, y_max) = run_stride(3.0);
        assert!(
            z_low > 0.008 && y_low > 0.008,
            "hip stride drives both Butt UpDown ({z_low}) and LeftRight ({y_low}) even with stationary pelvis"
        );
        assert!(
            z_max > 2.2 * z_low && y_max > 2.2 * y_low && z_max > 0.045,
            "Butt Max Effect=3.0 produces strong visible motion: low=({z_low}, {y_low}), max=({z_max}, {y_max})"
        );
    }

    #[test]
    fn fast_spin_produces_outward_centrifugal_swing_where_legacy_stays_dead() {
        let lib = AvatarLibrary::load();
        let prig = PhysicsRig::new(&lib.shape_params, &lib.rig).expect("physics rig");
        let erig = prig.enhanced().expect("enhanced rig");
        let (_, _, pose) = default_pose(erig, &lib.rig);
        let params = all_params(1.0);
        let start = Instant::now();

        let mut enhanced = EnhancedPhysics::new(start);
        let mut legacy = BodyPhysics::new(start);
        for k in 0..=120 {
            let t = k as f32 / 60.0;
            let now = start + Duration::from_secs_f32(t);
            let rot = Quat::from_rotation_z(8.0 * t);
            let bones = [
                (Vec3::new(0.0, 0.0, 1.5), rot),
                (Vec3::new(0.0, 0.0, 1.25), rot),
                (Vec3::new(0.0, 0.0, 1.0), rot),
            ];
            enhanced.update(erig, &params, now, bones, pose);
            legacy.update(&prig, &params, now, [bones[0], bones[2]]);
        }

        let mut enh_offsets = Vec::new();
        enhanced.offsets(erig, &prig, &params, 1.0, &mut enh_offsets);
        let mut leg_offsets = Vec::new();
        legacy.offsets(&prig, &params, &mut leg_offsets);

        let pec_l = enh_offsets.iter().find(|o| o.0 == erig.pec_l).map_or(Vec3::ZERO, |o| o.1);
        let pec_r = enh_offsets.iter().find(|o| o.0 == erig.pec_r).map_or(Vec3::ZERO, |o| o.1);
        assert!(
            pec_l.y > 0.005 && pec_r.y < -0.005,
            "fast spin swings left (+Y) and right (-Y) breasts outward: L={pec_l:?}, R={pec_r:?}"
        );
        assert!(
            leg_offsets.iter().all(|(_, o)| o.length() < 1e-6),
            "Legacy ignores pure rotation at fixed pivot: {leg_offsets:?}"
        );
    }

    #[test]
    fn natural_hang_settles_correctly_in_all_orientations() {
        let lib = AvatarLibrary::load();
        let prig = PhysicsRig::new(&lib.shape_params, &lib.rig).expect("physics rig");
        let erig = prig.enhanced().expect("enhanced rig");
        let (_, _, pose) = default_pose(erig, &lib.rig);
        let params = all_params(1.0);

        let settle_at = |rot: Quat| -> Vec<(usize, Vec3)> {
            let start = Instant::now();
            let mut enh = EnhancedPhysics::new(start);
            let bones = [
                (Vec3::new(0.0, 0.0, 1.5), rot),
                (Vec3::new(0.0, 0.0, 1.25), rot),
                (Vec3::new(0.0, 0.0, 1.0), rot),
            ];
            for k in 0..240 {
                enh.update(erig, &params, start + Duration::from_millis(k * 16), bones, pose);
            }
            let mut out = Vec::new();
            enh.offsets(erig, &prig, &params, 1.0, &mut out);
            out
        };

        let get = |list: &[(usize, Vec3)], j: usize| list.iter().find(|o| o.0 == j).map_or(Vec3::ZERO, |o| o.1);

        let inv = settle_at(Quat::from_rotation_x(std::f32::consts::PI));
        assert!(get(&inv, erig.pec_l).z > 0.005, "inverted breasts: {:?}", get(&inv, erig.pec_l));
        assert!(get(&inv, erig.belly).z > 0.005, "inverted belly: {:?}", get(&inv, erig.belly));
        assert!(get(&inv, erig.butt).z > 0.005, "inverted butt: {:?}", get(&inv, erig.butt));

        let prone = settle_at(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2));
        assert!(
            get(&prone, erig.pec_l).y < -0.003 && get(&prone, erig.pec_r).y > 0.003,
            "prone cleavage: {prone:?}"
        );

        let supine = settle_at(Quat::from_rotation_y(-std::f32::consts::FRAC_PI_2));
        assert!(
            get(&supine, erig.pec_l).y > 0.003 && get(&supine, erig.pec_r).y < -0.003,
            "supine spread: {supine:?}"
        );

        let left_side = settle_at(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2));
        assert!(
            get(&left_side, erig.pec_l).y > 0.005 && get(&left_side, erig.butt).y > 0.005,
            "left side drape (+Y): {left_side:?}"
        );

        let right_side = settle_at(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2));
        assert!(
            get(&right_side, erig.pec_l).y < -0.005 && get(&right_side, erig.butt).y < -0.005,
            "right side drape (-Y): {right_side:?}"
        );
    }

    #[test]
    fn left_and_right_chest_move_independently_on_roll_and_settle_symmetrically() {
        let lib = AvatarLibrary::load();
        let prig = PhysicsRig::new(&lib.shape_params, &lib.rig).expect("physics rig");
        let erig = prig.enhanced().expect("enhanced rig");
        let (_, _, pose) = default_pose(erig, &lib.rig);
        let params = all_params(1.0);
        let start = Instant::now();
        let mut enh = EnhancedPhysics::new(start);

        let mut max_asym_z = 0.0f32;
        for k in 0..=240 {
            let t = k as f32 / 60.0;
            let roll = if t < 1.0 {
                0.25 * (t * std::f32::consts::TAU * 2.0).sin()
            } else {
                0.0
            };
            let rot = Quat::from_rotation_x(roll);
            let bones = [
                (Vec3::new(0.0, 0.0, 1.5), rot),
                (Vec3::new(0.0, 0.0, 1.25), Quat::IDENTITY),
                (Vec3::new(0.0, 0.0, 1.0), Quat::IDENTITY),
            ];
            enh.update(erig, &params, start + Duration::from_secs_f32(t), bones, pose);
            let mut out = Vec::new();
            enh.offsets(erig, &prig, &params, 1.0, &mut out);
            let zl = out.iter().find(|o| o.0 == erig.pec_l).map_or(0.0, |o| o.1.z);
            let zr = out.iter().find(|o| o.0 == erig.pec_r).map_or(0.0, |o| o.1.z);
            max_asym_z = max_asym_z.max((zl - zr).abs());
        }
        assert!(max_asym_z > 0.004, "chest roll moves left & right independently: {max_asym_z}");

        let mut final_out = Vec::new();
        enh.offsets(erig, &prig, &params, 1.0, &mut final_out);
        for &(_, o) in &final_out {
            assert!(o.length() < 5e-4, "settled cleanly back to rest: {final_out:?}");
        }
    }

    #[test]
    fn arm_hand_head_leg_foot_and_world_collisions_deflect_breasts_belly_and_butt() {
        let lib = AvatarLibrary::load();
        let prig = PhysicsRig::new(&lib.shape_params, &lib.rig).expect("physics rig");
        let erig = prig.enhanced().expect("enhanced rig");
        let (_, _, base_pose) = default_pose(erig, &lib.rig);
        let params = all_params(1.5);
        let bones = [
            (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY),
            (Vec3::new(0.0, 0.0, 1.25), Quat::IDENTITY),
            (Vec3::new(0.0, 0.0, 1.0), Quat::IDENTITY),
        ];
        let to_skel = |b_idx: usize, local: Vec3| base_pose.bone_skel[b_idx].0 + base_pose.bone_skel[b_idx].1 * local;
        let run_pose = |pose: PoseContext| -> Vec<(usize, Vec3)> {
            let start = Instant::now();
            let mut enh = EnhancedPhysics::new(start);
            for k in 0..90 {
                enh.update(erig, &params, start + Duration::from_millis(k * 16), bones, pose);
            }
            let mut out = Vec::new();
            enh.offsets(erig, &prig, &params, 1.0, &mut out);
            out
        };
        let get = |list: &[(usize, Vec3)], j: usize| list.iter().find(|o| o.0 == j).map_or(Vec3::ZERO, |o| o.1);

        // 1. Both arms squeeze inward -> medial breast contact prevents overlap and lifts cleavage.
        let mut squeeze = base_pose;
        let pl = base_pose.levers[0];
        let pr = base_pose.levers[1];
        squeeze.arm_l_skel = Some([
            to_skel(0, pl + Vec3::new(-0.02, 0.06, 0.10)),
            to_skel(0, pl + Vec3::new(0.02, 0.03, -0.05)),
            to_skel(0, pl + Vec3::new(0.05, -0.01, -0.07)),
            to_skel(0, pl + Vec3::new(0.06, -0.03, -0.08)),
        ]);
        squeeze.arm_r_skel = Some([
            to_skel(0, pr + Vec3::new(-0.02, -0.06, 0.10)),
            to_skel(0, pr + Vec3::new(0.02, -0.03, -0.05)),
            to_skel(0, pr + Vec3::new(0.05, 0.01, -0.07)),
            to_skel(0, pr + Vec3::new(0.06, 0.03, -0.08)),
        ]);
        let out_sq = run_pose(squeeze);
        let dl = get(&out_sq, erig.pec_l);
        let dr = get(&out_sq, erig.pec_r);
        assert!(dl.y < -0.005 && dr.y > 0.005, "arms deflect breasts inward: L={dl:?}, R={dr:?}");
        assert!((pl.y + dl.y) - (pr.y + dr.y) > 0.05, "medial contact prevents overlap");

        // 2. Head tucked onto left chest -> pushes left breast downward (-Z) and squishes (-X).
        let mut head_chest = base_pose;
        head_chest.head_skel = Some([
            to_skel(0, pl + Vec3::new(0.04, 0.0, 0.07)),
            to_skel(0, pl + Vec3::new(0.02, 0.0, 0.16)),
        ]);
        let out_head = run_pose(head_chest);
        let dh = get(&out_head, erig.pec_l);
        assert!(dh.z < -0.004, "head pressing top of breast pushes it downward (-Z): {dh:?}");

        // 3. Knee/thigh pulled up under belly -> lifts belly (+Z) and indents (-X).
        let mut knee_belly = base_pose;
        let pb = base_pose.levers[2];
        knee_belly.leg_l_skel = Some([
            to_skel(1, Vec3::new(0.03, 0.12, -0.20)),
            to_skel(1, pb + Vec3::new(0.04, 0.01, -0.07)),
            to_skel(1, pb + Vec3::new(0.02, 0.05, -0.45)),
            to_skel(1, pb + Vec3::new(0.14, 0.05, -0.50)),
        ]);
        let out_knee = run_pose(knee_belly);
        let db = get(&out_knee, erig.belly);
        assert!(
            db.z > 0.005 && db.x < -0.002,
            "knee pressing belly lifts (+Z) and indents (-X): {db:?}"
        );

        // 4. Foot/heel pressed against butt -> lifts butt (+Z) and compresses forward (+X).
        let mut heel_butt = base_pose;
        let pbutt = base_pose.levers[3];
        heel_butt.leg_r_skel = Some([
            to_skel(2, Vec3::new(0.03, -0.12, -0.04)),
            to_skel(2, Vec3::new(0.02, -0.10, -0.48)),
            to_skel(2, pbutt + Vec3::new(-0.06, -0.02, -0.06)),
            to_skel(2, pbutt + Vec3::new(-0.04, 0.01, -0.03)),
        ]);
        let out_heel = run_pose(heel_butt);
        let dbutt = get(&out_heel, erig.butt);
        assert!(
            dbutt.z > 0.008 && dbutt.x > 0.002,
            "foot/heel pressing butt lifts (+Z) and compresses (+X): {dbutt:?}"
        );

        let baseline = run_pose(base_pose);
        for (target, joint) in [erig.pec_l, erig.pec_r].into_iter().enumerate() {
            for direction in [Vec3::Z, Vec3::Y, Vec3::NEG_Y, Vec3::new(-0.3, 0.7, 0.6), Vec3::new(-0.3, -0.7, 0.6)] {
                let normal = direction.normalize();
                let mut pose = base_pose;
                pose.contacts[target][0] = LocalContact {
                    point: pose.levers[target] - normal * 0.012,
                    normal,
                    radius: 0.032,
                    shape_radius: 0.095,
                    planar: true,
                    active: true,
                    ..LocalContact::default()
                };
                let movement = get(&run_pose(pose), joint) - get(&baseline, joint);
                assert!(
                    movement.dot(normal) > 0.001,
                    "target {target}, outward {normal}, settled displacement {movement}"
                );
            }
        }

        // 5. Solid world wall pressing chest & belly + solid seat cushion under butt!
        let mut world_col = base_pose;
        world_col.contacts[0][0] = LocalContact {
            point: pl + Vec3::new(0.02, 0.0, 0.0),
            normal: Vec3::NEG_X,
            velocity: Vec3::ZERO,
            radius: base_pose.radii[0],
            planar: true,
            active: true,
            ..LocalContact::default()
        };
        world_col.contacts[2][0] = LocalContact {
            point: pb + Vec3::new(0.03, 0.03, 0.0),
            normal: Vec3::new(-0.8, -0.6, 0.0).normalize(),
            velocity: Vec3::ZERO,
            radius: base_pose.radii[2],
            planar: true,
            active: true,
            ..LocalContact::default()
        };
        world_col.contacts[3][0] = LocalContact {
            point: pbutt + Vec3::new(-0.02, 0.0, -0.04),
            normal: Vec3::new(0.35, 0.0, 0.94).normalize(),
            velocity: Vec3::ZERO,
            radius: base_pose.radii[3],
            planar: true,
            active: true,
            ..LocalContact::default()
        };
        let out_world = run_pose(world_col);
        let wl = get(&out_world, erig.pec_l);
        let wb = get(&out_world, erig.belly);
        let wbutt = get(&out_world, erig.butt);
        assert!(
            wl.x < -0.004 && wl.z > 0.002,
            "wall compresses breast (-X) with Poisson lift (+Z): {wl:?}"
        );
        assert!(
            wb.x < -0.003 && wb.y < -0.004,
            "angled object indents & yields belly (-X, -Y): {wb:?}"
        );
        assert!(wbutt.z > 0.010 && wbutt.x > 0.002, "solid seat cushions butt (+Z, +X): {wbutt:?}");
    }

    #[test]
    fn soft_contact_uses_fixed_cushions_and_respects_viewer_part_strengths() {
        use crate::scene::{anim, body_physics};
        let lib = AvatarLibrary::load();
        let rig = PhysicsRig::new(&lib.shape_params, &lib.rig).unwrap();
        let erig = rig.enhanced().unwrap();
        let (base, mut palette, pose) = default_pose(erig, &lib.rig);
        palette.resize(anim::PALETTE_JOINTS, [[0.0; 4]; 4]);
        let depth = world_skin_depths(erig, &lib.rig, &base)[0];
        let mut contacts = ExternalContacts::default();
        contacts[0][0] = LocalContact {
            point: pose.levers[0] + Vec3::X * (depth - 0.020),
            normal: Vec3::NEG_X,
            radius: depth,
            patch_extent: 0.12,
            active: true,
            planar: true,
            ..Default::default()
        };
        let start = Instant::now();
        let mut physics = body_physics::BodyPhysics::new(start);
        let idx = anim::AVATAR_SOFT_DEFORM;
        // A standard belly layer enables contact without any breast spring.
        let params = Params::from_lookup(&rig, |id| (id == 10014).then_some(0.5), false)
            .unwrap()
            .for_enhanced();
        assert!(params.behaviors()[..3].iter().all(Option::is_none));
        for frame in 1..=36 {
            let now = start + Duration::from_millis(frame * 16);
            physics.update_frame(
                body_physics::Mode::Enhanced,
                1.0,
                &rig,
                &lib.rig,
                &base,
                &params,
                now,
                (Vec3::ZERO, Quat::IDENTITY),
                &palette,
                contacts,
            );
            physics.write_soft_deform(&rig, &lib.rig, &base, &params, &mut palette);
        }
        assert_eq!(palette[idx][3][3], aurora_render::AVATAR_SOFT_MARK);
        assert_eq!(palette[idx + 2][3], [2.0, 2.0, 1.85, 0.40]);
        assert_eq!(params.soft_deform().bulge, 0.30);
        let contact = palette[idx + 4];
        assert!(contact[2][0] > 0.99);
        assert!((contact[3][3] - 0.020).abs() < 1e-4);

        physics.set_part_strengths(body_physics::PartStrengths {
            breasts: 0.5,
            ..Default::default()
        });
        physics.write_soft_deform(&rig, &lib.rig, &base, &params, &mut palette);
        assert_eq!(palette[idx][3][3], aurora_render::AVATAR_SOFT_MARK);
        assert_eq!(palette[idx + 3][2][1..], [0.5, 0.0, 0.0]);

        physics.set_part_strengths(body_physics::PartStrengths {
            breasts: 0.0,
            ..Default::default()
        });
        physics.write_soft_deform(&rig, &lib.rig, &base, &params, &mut palette);
        if palette[idx][3][3] == aurora_render::AVATAR_SOFT_MARK {
            assert_eq!([palette[idx][0][3], palette[idx][1][3]], [0.0, 0.0]);
            assert_eq!(palette[idx + 3][2][1..], [1.0, 0.0, 0.0]);
        }
    }

    #[test]
    fn soft_contacts_ease_in_and_out_at_different_pose_rates() {
        let contact = SoftIndenter {
            key: IndenterKey::OwnLimb(2),
            a: Vec3::ZERO,
            b_or_n: Vec3::Y,
            kind: 2.0,
            mask: [1.0, 0.0, 0.0, 0.0],
            score: 0.03,
            compression: 0.014,
            r_or_patch: 0.05,
            bulge: 0.004,
            inv_rim: 12.5,
        };
        for fps in [30, 60, 120, 144] {
            let mut contacts = SoftContacts::default();
            contacts.update(&mut Vec::new(), 0.0);
            let mut previous = 0.0;
            for i in 1..=fps {
                contacts.update(&mut vec![contact], f64::from(i) / f64::from(fps));
                let w = contacts.visible[0].mask[0];
                assert!(w >= previous && w - previous < 0.46);
                previous = w;
            }
            assert!(previous > 0.99);
            // A different limb replaces the first even when the discovery
            // order changes. It never inherits the old limb's displacement.
            let next = SoftIndenter {
                key: IndenterKey::OwnLimb(3),
                a: Vec3::Z,
                ..contact
            };
            for i in 1..=fps {
                contacts.update(&mut vec![next], 1.0 + f64::from(i) / f64::from(fps));
                let w = contacts.visible.iter().find(|c| c.key == contact.key).map_or(0.0, |c| c.mask[0]);
                assert!(w <= previous && previous - w < 0.41);
                if i == 1 {
                    let added = contacts.visible.iter().find(|c| c.key == next.key).unwrap();
                    assert!(added.mask[0] < 0.46 && added.a == Vec3::Z && w > 0.59);
                }
                previous = w;
            }
            assert_eq!(contacts.visible.len(), 1);
            assert_eq!(previous, 0.0);
            assert!(contacts.visible[0].mask[0] > 0.99);
        }
    }

    #[test]
    fn soft_deform_palette_stays_unmarked_at_rest_and_indents_with_rim_bulge_on_contact() {
        let lib = AvatarLibrary::load();
        let prig = PhysicsRig::new(&lib.shape_params, &lib.rig).expect("physics rig");
        let erig = prig.enhanced().expect("enhanced rig");
        let (base, mut palette, base_pose) = default_pose(erig, &lib.rig);
        palette.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());
        let params = all_params(1.5);
        let bones = [
            (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY),
            (Vec3::new(0.0, 0.0, 1.25), Quat::IDENTITY),
            (Vec3::new(0.0, 0.0, 1.0), Quat::IDENTITY),
        ];
        let start = Instant::now();
        let mut enh = EnhancedPhysics::new(start);
        for k in 0..30 {
            enh.update(erig, &params, start + Duration::from_millis(k * 16), bones, base_pose);
        }

        // 1. Standing rest with no active colliders -> sentinel MUST stay 0.0 (fast GPU early-out).
        enh.write_soft_deform(erig, &lib.rig, &base, &params, 1.0, &mut palette);
        assert_eq!(
            palette[crate::scene::anim::AVATAR_SOFT_DEFORM][3][3],
            0.0,
            "standing rest must leave GPU soft-deform sentinel unmarked"
        );

        // 2. Round 0.21 m sphere prim (`shape_radius = 0.105`) pressing LEFT_PEC + flat seat under BUTT + hand on BELLY!
        let mut col_pose = base_pose;
        let pl = base_pose.levers[0];
        let pb = base_pose.levers[2];
        let pbutt = base_pose.levers[3];
        col_pose.contacts[0][0] = LocalContact {
            point: pl + Vec3::new(0.012, 0.0, 0.0),
            normal: Vec3::NEG_X,
            velocity: Vec3::ZERO,
            radius: 0.030,
            shape_radius: 0.105,
            patch_extent: 0.105,
            planar: true,
            active: true,
            ..LocalContact::default()
        };
        col_pose.contacts[3][0] = LocalContact {
            point: pbutt + Vec3::new(-0.015, 0.0, -0.020),
            normal: Vec3::Z,
            velocity: Vec3::ZERO,
            radius: 0.038,
            shape_radius: 0.0,
            patch_extent: 0.35,
            planar: true,
            active: true,
            ..LocalContact::default()
        };
        let to_skel = |b_idx: usize, local: Vec3| base_pose.bone_skel[b_idx].0 + base_pose.bone_skel[b_idx].1 * local;
        let hand_belly = to_skel(1, pb + Vec3::new(0.045, 0.0, 0.0));
        if let Some(a) = erig.arm_l
            && let Some(wj) = a.wrist
        {
            palette[wj][3] = [hand_belly.x, hand_belly.y, hand_belly.z, 1.0];
            if let Some(tip_j) = a.hand_tip {
                palette[tip_j][3] = [hand_belly.x, hand_belly.y - 0.06, hand_belly.z, 1.0];
            }
        }
        col_pose.arm_l_skel = Some([
            to_skel(0, Vec3::new(0.0, 0.16, 0.05)),
            to_skel(1, pb + Vec3::new(0.08, 0.10, 0.04)),
            hand_belly,
            hand_belly + Vec3::new(0.0, -0.06, 0.0),
        ]);

        for k in 30..45 {
            enh.update(erig, &params, start + Duration::from_millis(k * 16), bones, col_pose);
        }
        enh.write_soft_deform(erig, &lib.rig, &base, &params, 1.0, &mut palette);

        // Verify trunk-only joint mask includes chest/belly/butt/pelvis and strictly excludes arms, hands, collars, head & legs!
        let mask_has = |name: &str| -> bool {
            let j = *lib.rig.names.get(name).expect(name);
            let bucket = j / 24;
            let bits = erig.trunk_joint_mask[bucket / 4][bucket % 4] as u32;
            ((bits >> (j % 24)) & 1) != 0
        };
        for trunk in ["mChest", "LEFT_PEC", "RIGHT_PEC", "mTorso", "BELLY", "mPelvis", "PELVIS", "BUTT"] {
            assert!(mask_has(trunk), "trunk joint {trunk} must be enabled in soft-deform mask");
        }
        for limb in [
            "mCollarLeft",
            "L_CLAVICLE",
            "mShoulderLeft",
            "L_UPPER_ARM",
            "mElbowLeft",
            "L_LOWER_ARM",
            "mWristLeft",
            "L_HAND",
            "mShoulderRight",
            "mWristRight",
            "mHead",
            "mHipLeft",
            "L_UPPER_LEG",
            "mKneeLeft",
            "mAnkleLeft",
        ] {
            assert!(!mask_has(limb), "non-trunk joint {limb} must be excluded from soft-deform mask");
        }

        let idx = crate::scene::anim::AVATAR_SOFT_DEFORM;
        assert_eq!(
            palette[idx][3][3],
            aurora_render::AVATAR_SOFT_MARK,
            "active contacts mark GPU soft-deform header"
        );
        assert_eq!(palette[idx + 3], erig.trunk_joint_mask);
        assert!(
            palette[idx + 1][0][3] <= 0.035 && palette[idx + 1][1][3] <= 0.033 && palette[idx + 1][2][3] <= 0.012,
            "max_d ceilings must prevent pancake flattening or mesh collapse: {:?}",
            palette[idx + 1]
        );
        let count = palette[idx + 1][3][1] as usize;
        assert!(
            (3..=MAX_SOFT_INDENTERS).contains(&count),
            "expected sphere + seat + hand indenters packed, got count={count}"
        );
        // Round sphere prim (`shape_radius = 0.105`) must be emitted as a surface-oriented breast sphere of radius 0.105!
        let has_sphere = (0..count).any(|k| {
            let mc = palette[idx + 4 + k];
            mc[1][3] == 3.0 && (mc[0][3] - 0.105).abs() < 1e-4 && mc[2][0] > 0.5 && mc[3][0] > 0.0
        });
        assert!(
            has_sphere,
            "0.21 m sphere prim emitted as R=0.105 osculating sphere with gentle rim bulge"
        );

        // Stress the kernel at both limits of its internal gain range.
        let zero_soft = all_params(1.5).with_soft_deform(crate::scene::body_physics::SoftDeform {
            breasts: 0.0,
            belly: 0.0,
            butt: 0.0,
            bulge: 0.0,
        });
        enh.write_soft_deform(erig, &lib.rig, &base, &zero_soft, 1.0, &mut palette);
        assert_eq!(palette[idx][3][3], 0.0, "zero gains turn off GPU deformation");

        let max_soft = all_params(1.5).with_soft_deform(crate::scene::body_physics::SoftDeform {
            breasts: 2.0,
            belly: 2.0,
            butt: 2.0,
            bulge: 2.0,
        });
        enh.write_soft_deform(erig, &lib.rig, &base, &max_soft, 1.0, &mut palette);
        assert_eq!(palette[idx][3][3], aurora_render::AVATAR_SOFT_MARK);
        assert_eq!(palette[idx + 2][3], [2.0, 2.0, 2.0, 2.0]);
        assert!(
            palette[idx + 1][0][3] > 0.024
                && palette[idx + 1][0][3] <= 0.035
                && palette[idx + 1][2][3] > 0.028
                && palette[idx + 1][2][3] <= 0.041,
            "maximum gains respect the indentation ceiling: {:?}",
            palette[idx + 1]
        );
    }

    #[test]
    fn sustained_load_is_frame_rate_independent_even_through_a_reversal() {
        let duration = 0.42;
        let from = Vec3::NEG_X;
        let to = Vec3::X;
        let exact = settle_load(from, from, to, duration);
        for frames in [2, 8, 25, 60, 144, 1000] {
            let mut load = from;
            let mut before = from;
            for k in 1..=frames {
                let after = from.lerp(to, k as f32 / frames as f32);
                let old = load;
                load = settle_load(load, before, after, duration / frames as f32);
                assert!(load.is_finite() && load.x >= old.x - 1e-6 && load.x <= 1.0);
                before = after;
            }
            assert!(load.distance(exact) < 1e-5, "{frames} frames {load:?} != {exact:?}");
        }
        let mut load = Vec3::X;
        for _ in 0..120 {
            load = settle_load(load, Vec3::NEG_Z, Vec3::NEG_Z, 1.0 / 60.0);
        }
        assert!(load.distance(Vec3::NEG_Z) < 1e-5);
        assert_eq!(settle_load(from, from, to, 0.0), from);
    }

    #[test]
    fn fitted_shape_has_a_fixed_rib_anchor_and_unit_relative_volume() {
        use crate::scene::body_physics::apply_pec_poses;
        let lib = AvatarLibrary::load();
        let erig = EnhancedRig::new(&lib.rig).unwrap();
        let (_, palette, pose) = default_pose(&erig, &lib.rig);
        let params = all_params(1.5);
        let start = Instant::now();
        let eval = |rot: Quat, room: f32| {
            let mut physics = EnhancedPhysics::new(start);
            physics.update(&erig, &params, start, [(Vec3::ZERO, rot); 3], pose);
            physics.roll_room = room;
            assert!(physics.pec_poses(&erig, &params, 0.0).is_none());
            assert!(physics.pec_poses(&erig, &all_params(0.0), 1.0).is_none());
            assert!(
                physics
                    .pec_poses(&erig, &Params::with(true, [Some(sample_behavior(1.5)); 6]), 1.0)
                    .is_none()
            );
            physics.pec_poses(&erig, &params, 1.0)
        };
        assert!(eval(Quat::IDENTITY, 0.0).is_none());
        let angle = std::f32::consts::FRAC_PI_2;
        let hanging = eval(Quat::from_rotation_y(angle), 0.0).unwrap();
        let supported = eval(Quat::from_rotation_y(-angle), 0.0).unwrap();
        for p in hanging {
            assert!(p.stretch.x > 1.1 && p.stretch.y < 1.0 && p.stretch.z < 1.0);
        }
        for p in supported {
            assert!(p.stretch.x < 0.9 && p.stretch.y > 1.0 && p.stretch.z > 1.0);
        }
        for i in -12..=12 {
            let rot = Quat::from_rotation_y(i as f32 * angle / 6.0) * Quat::from_rotation_x(0.44);
            let poses = eval(rot, 0.2).unwrap();
            let world = Mat4::from_rotation_translation(rot, Vec3::new(0.04, -0.17, 0.8));
            let mut rotated: Vec<_> = palette
                .iter()
                .map(|m| (world * Mat4::from_cols_array_2d(m)).to_cols_array_2d())
                .collect();
            let before = rotated.clone();
            apply_pec_poses(erig.bones[0], &poses, &mut rotated);
            for p in poses {
                let a = Mat4::from_cols_array_2d(&before[p.joint]);
                let b = Mat4::from_cols_array_2d(&rotated[p.joint]);
                let pivot = a.w_axis.truncate() - rot * Vec3::X * p.depth;
                let rel = b * a.inverse();
                assert!((rel.determinant() - 1.0).abs() < 1e-4);
                assert!(rel.transform_point3(pivot).distance(pivot) < 1e-5);
                assert!(p.stretch.min_element() > 0.76 && p.stretch.max_element() < 1.25);
            }
            for j in 0..lib.rig.len() {
                if j != erig.pec_l && j != erig.pec_r {
                    assert_eq!(before[j], rotated[j]);
                }
            }
        }
        let left = eval(Quat::from_rotation_x(-angle), 1.0).unwrap();
        let right = eval(Quat::from_rotation_x(angle), 1.0).unwrap();
        let touching = eval(Quat::from_rotation_x(-angle), -1.0).unwrap();
        assert!((left[1].rotation * Vec3::X).y > (touching[1].rotation * Vec3::X).y);
        assert!(left[1].stretch.y > touching[1].stretch.y);
        for i in 0..2 {
            assert!((left[i].rotation * Vec3::X).y > 0.0 && (right[i].rotation * Vec3::X).y < 0.0);
            assert!(left[i].stretch.distance(right[1 - i].stretch) < 1e-5);
        }
    }

    #[test]
    fn supported_chest_spreads_and_rises_continuously_through_recline_and_roll() {
        let lib = AvatarLibrary::load();
        let rig = EnhancedRig::new(&lib.rig).unwrap();
        let (_, _, pose) = default_pose(&rig, &lib.rig);
        let params = all_params(1.5);
        let start = Instant::now();
        let mut physics = EnhancedPhysics::new(start);
        physics.update(&rig, &params, start, [(Vec3::ZERO, Quat::IDENTITY); 3], pose);
        // Sweep settled loads with the same upright spring state so the
        // gravity response can be checked independently of animation speed.
        let mut sample = |pitch: f32, roll: f32| {
            let rotation = Quat::from_rotation_y(pitch.to_radians()) * Quat::from_rotation_x(roll.to_radians());
            physics.chest_load = rotation.inverse() * Vec3::NEG_Z;
            physics
                .pec_poses(&rig, &params, 1.)
                .map(|poses| poses.map(|p| (p.rotation * Vec3::X, p.stretch)))
                .unwrap_or([(Vec3::X, Vec3::ONE); 2])
        };
        let standing = sample(0., 0.);
        assert_eq!(standing, [(Vec3::X, Vec3::ONE); 2]);
        assert_eq!(sample(-5., 0.), standing);
        for angle in [-60., -75., -90.] {
            let [(left, stretch), (right, _)] = sample(angle, 0.);
            assert!(
                left.z > 0.03 && right.z > 0.03 && left.y > 0. && right.y < 0.,
                "{angle} {left:?} {right:?}"
            );
            assert!(stretch.x < 0.9 && stretch.y > stretch.z && stretch.z > 1.);
        }
        let [(front, length), _] = sample(90., 0.);
        assert!(front.y < 0. && front.z < 0. && length.x > 1.12);
        assert_eq!(sample(10., 0.), standing);
        let [(early, _), _] = sample(30., 0.);
        let [(mid, midway), (other, _)] = sample(45., 0.);
        assert!(mid.y < early.y && early.y < 0. && (mid.y + other.y).abs() < 1e-5);
        assert!((0.80..=1.01).contains(&(mid.y / front.y)) && midway.x < length.x);
        for pitch in (-90..=90).step_by(10) {
            let mut before = sample(pitch as f32, -180.);
            for roll in -179..=180 {
                let current = sample(pitch as f32, roll as f32);
                for ((prev, old), (dir, scale)) in before.into_iter().zip(current) {
                    assert!(
                        dir.is_normalized() && dir.distance(prev) < 0.023,
                        "{pitch} {roll} {prev:?} -> {dir:?}"
                    );
                    assert!(scale.min_element() > 0.76 && scale.max_element() < 1.25);
                    assert!(scale.distance(old) < 0.018, "{pitch} {roll} {old:?} -> {scale:?}");
                    assert!((scale.x * scale.y * scale.z - 1.).abs() < 1e-5);
                }
                before = current;
            }
        }
    }

    #[test]
    fn breast_points_rotate_toward_gravity_when_bent_forward_or_lying_on_side() {
        let lib = AvatarLibrary::load();
        let prig = PhysicsRig::new(&lib.shape_params, &lib.rig).expect("physics rig");
        let erig = prig.enhanced().expect("enhanced rig");
        let (_, _, pose) = default_pose(erig, &lib.rig);
        let params = all_params(1.5);

        let eval_rot = |rot: Quat| -> Option<[(usize, Quat); 2]> {
            let start = Instant::now();
            let mut enh = EnhancedPhysics::new(start);
            let bones = [
                (Vec3::new(0.0, 0.0, 1.5), rot),
                (Vec3::new(0.0, 0.0, 1.25), rot),
                (Vec3::new(0.0, 0.0, 1.0), rot),
            ];
            for k in 0..180 {
                enh.update(erig, &params, start + Duration::from_millis(k * 16), bones, pose);
            }
            enh.pec_poses(erig, &params, 1.0).map(|pair| pair.map(|p| (p.joint, p.rotation)))
        };

        // 1. Standing upright at rest -> zero extra apex rotation.
        assert!(
            eval_rot(Quat::IDENTITY).is_none(),
            "standing upright must leave breast apex rotation untouched"
        );

        // 2. Bent forward 55° (`+Y` pitch): breast points (`+X` in mChest) pitch downward (`-Z` in mChest) toward floor!
        let bent = eval_rot(Quat::from_rotation_y(55.0f32.to_radians())).expect("bent forward pec rotations");
        let dir_l_bent = bent[0].1 * Vec3::X;
        let dir_r_bent = bent[1].1 * Vec3::X;
        assert!(
            dir_l_bent.z < -0.10 && dir_r_bent.z < -0.10 && dir_l_bent.y < 0.0 && dir_r_bent.y > 0.0,
            "bending forward tilts breast points downward toward gravity and slightly inward: L={dir_l_bent:?}, R={dir_r_bent:?}"
        );

        // 3. Lying on left side (`-90°` roll around X -> `+Y` is world down): both breast points rotate toward `+Y`!
        let left_side = eval_rot(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2)).expect("left side pec rotations");
        let dir_l_ls = left_side[0].1 * Vec3::X;
        let dir_r_ls = left_side[1].1 * Vec3::X;
        assert!(
            dir_l_ls.y > 0.15 && dir_r_ls.y > 0.15,
            "lying on left side rotates both breast points toward +Y gravity: L={dir_l_ls:?}, R={dir_r_ls:?}"
        );

        // 4. Lying on right side (`+90°` roll around X -> `-Y` is world down): both breast points rotate toward `-Y`!
        let right_side = eval_rot(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)).expect("right side pec rotations");
        let dir_l_rs = right_side[0].1 * Vec3::X;
        let dir_r_rs = right_side[1].1 * Vec3::X;
        assert!(
            dir_l_rs.y < -0.15 && dir_r_rs.y < -0.15,
            "lying on right side rotates both breast points toward -Y gravity: L={dir_l_rs:?}, R={dir_r_rs:?}"
        );
    }

    #[test]
    fn frame_rate_invariance_at_30_60_and_144_fps() {
        let lib = AvatarLibrary::load();
        let prig = PhysicsRig::new(&lib.shape_params, &lib.rig).expect("physics rig");
        let erig = prig.enhanced().expect("enhanced rig");
        let (_, _, pose) = default_pose(erig, &lib.rig);
        let params = all_params(1.0);

        let run_fps = |fps: f32| -> Vec<(f32, f32)> {
            let start = Instant::now();
            let mut enh = EnhancedPhysics::new(start);
            let steps = (3.0 * fps).round() as u32;
            (0..=steps)
                .map(|k| {
                    let t = k as f32 / fps;
                    let dz = if (0.4..0.7).contains(&t) {
                        0.07 * ((t - 0.4) / 0.3 * std::f32::consts::PI).sin()
                    } else {
                        0.0
                    };
                    let bones = [
                        (Vec3::new(0.0, 0.0, 1.5 + dz), Quat::IDENTITY),
                        (Vec3::new(0.0, 0.0, 1.25 + dz), Quat::IDENTITY),
                        (Vec3::new(0.0, 0.0, 1.0 + dz), Quat::IDENTITY),
                    ];
                    enh.update(erig, &params, start + Duration::from_secs_f32(t), bones, pose);
                    (t, enh.mode_positions()[2])
                })
                .collect()
        };

        let ref_trace = run_fps(240.0);
        let peak = ref_trace.iter().map(|(_, s)| s.abs()).fold(0.0f32, f32::max);
        assert!(peak > 0.1, "hop excites Enhanced bounce: peak={peak}");
        let at = |trace: &[(f32, f32)], t: f32| {
            let idx = trace.partition_point(|x| x.0 < t).min(trace.len() - 1);
            trace[idx].1
        };
        for fps in [30.0, 60.0, 144.0] {
            let tr = run_fps(fps);
            let diff = tr.iter().map(|&(t, s)| (s - at(&ref_trace, t)).abs()).fold(0.0f32, f32::max);
            assert!(diff < 0.22 * peak, "{fps} fps differs by {diff} vs peak {peak}");
            let end = tr.last().expect("end").1.abs();
            assert!(end < 2e-3, "{fps} fps settles cleanly: end={end}");
        }
    }

    #[test]
    fn config_scope_and_per_avatar_overrides_follow_spec() {
        let cfg = Config {
            enabled: true,
            detail: 1.0,
            pixel_angle: 900.0,
            mode: Mode::Enhanced,
            apply_to: 1,
            strength: 0.75,
            ..Config::default()
        };
        assert_eq!(cfg.mode_for(true, false, 0), Some(Mode::Enhanced));
        assert_eq!(cfg.mode_for(false, true, 0), Some(Mode::Enhanced));
        assert_eq!(cfg.mode_for(false, false, 0), Some(Mode::Legacy));

        assert_eq!(cfg.mode_for(false, false, 1), Some(Mode::Enhanced));
        assert_eq!(cfg.mode_for(true, true, 2), Some(Mode::Legacy));
        assert_eq!(cfg.mode_for(true, true, 3), None);

        let me_only = Config { apply_to: 0, ..cfg };
        assert_eq!(me_only.mode_for(true, false, 0), Some(Mode::Enhanced));
        assert_eq!(me_only.mode_for(false, true, 0), Some(Mode::Legacy));
    }

    #[test]
    fn butt_max_effect_and_torso_sway_produce_large_fitted_mesh_travel() {
        let lib = AvatarLibrary::load();
        let prig = PhysicsRig::new(&lib.shape_params, &lib.rig).expect("physics rig");
        let erig = prig.enhanced().expect("enhanced rig");
        let (_, _, pose) = default_pose(erig, &lib.rig);
        let maxed = all_params(3.0);
        let start = Instant::now();
        let mut enh = EnhancedPhysics::new(start);

        // Simulate an AO stand where `mPelvis` is completely stationary while `mTorso` pitches & rolls!
        let mut peak_butt = 0.0f32;
        for k in 0..=90 {
            let t = k as f32 / 60.0;
            let pitch = 0.16 * (t * std::f32::consts::TAU * 1.8).sin();
            let roll = 0.14 * (t * std::f32::consts::TAU * 1.4).cos();
            let torso_rot = Quat::from_euler(glam::EulerRot::XYZ, roll, pitch, 0.0);
            let bones = [
                (Vec3::new(0.0, 0.0, 1.5), torso_rot),
                (Vec3::new(0.0, 0.0, 1.25), torso_rot),
                (Vec3::new(0.0, 0.0, 1.0), Quat::IDENTITY),
            ];
            enh.update(erig, &maxed, start + Duration::from_secs_f32(t), bones, pose);
            let mut out = Vec::new();
            enh.offsets(erig, &prig, &maxed, 1.0, &mut out);
            let b = out.iter().find(|o| o.0 == erig.butt).map_or(Vec3::ZERO, |o| o.1);
            peak_butt = peak_butt.max(b.length());
        }
        assert!(
            peak_butt > 0.12,
            "stationary-pelvis AO torso sway must visibly drive maxed BUTT (`>12 cm` bone travel for 7% mesh weight): {peak_butt}"
        );
    }

    #[test]
    fn bento_finger_poke_indents_locally_before_pushing_bulk_breast_away() {
        let lib = AvatarLibrary::load();
        let prig = PhysicsRig::new(&lib.shape_params, &lib.rig).expect("physics rig");
        let erig = prig.enhanced().expect("enhanced rig");
        assert!(
            erig.arm_l.and_then(|a| a.fingers).is_some() && erig.arm_r.and_then(|a| a.fingers).is_some(),
            "all 10 Bento fingers resolved in EnhancedRig"
        );
        let (base, _, base_pose) = default_pose(erig, &lib.rig);
        let params = all_params(1.5);
        let bones = [
            (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY),
            (Vec3::new(0.0, 0.0, 1.25), Quat::IDENTITY),
            (Vec3::new(0.0, 0.0, 1.0), Quat::IDENTITY),
        ];
        let to_skel = |b_idx: usize, local: Vec3| base_pose.bone_skel[b_idx].0 + base_pose.bone_skel[b_idx].1 * local;
        let pl = base_pose.levers[0];
        let r_front = base_pose.skin_depths[0];
        let r_index = base_pose.finger_radii[1][1];
        assert!(
            (0.006..=0.010).contains(&r_index),
            "index finger radius is anatomically thin (~7.6 mm): {r_index}"
        );

        let run_poke = |indent_m: f32| -> (Vec3, f32, f32, f32, f32) {
            // Pose the actual Bento right-hand skeleton in a Pointing gesture:
            // curl thumb/middle/ring/pinky into a fist (`+X` roll on each phalanx), keep index
            // straight, aim right hand `-X` toward the left breast, and place the index tip at
            // `pl + X * (r_front + r_index - indent_m)`.
            let mut rot = lib.rig.local_rot.clone();
            let arm_r = erig.arm_r.expect("right arm");
            let wj = arm_r.wrist.expect("right wrist");
            rot[wj] = Quat::from_rotation_z(-std::f32::consts::FRAC_PI_2);
            let fingers_r = arm_r.fingers.expect("right Bento fingers");
            for (fi, fb) in fingers_r.iter().enumerate() {
                if fi != 1 {
                    for &fj in &fb.joints {
                        rot[fj] = Quat::from_rotation_x(1.35);
                    }
                }
            }
            let mut pal: Vec<[[f32; 4]; 4]> = lib
                .rig
                .world_with(&rot, Vec3::ZERO, &base.local_pos, &base.scale)
                .into_iter()
                .map(|m| m.to_cols_array_2d())
                .collect();
            let idx_fb = fingers_r[1];
            let tip_now = Mat4::from_cols_array_2d(&pal[idx_fb.joints[2]]).transform_point3(idx_fb.tip_offset);
            let desired_tip = to_skel(0, pl + Vec3::new(r_front + r_index - indent_m, 0.0, 0.0));
            let shift = desired_tip - tip_now;
            for &j in &[arm_r.elbow, wj] {
                pal[j][3][0] += shift.x;
                pal[j][3][1] += shift.y;
                pal[j][3][2] += shift.z;
            }
            for fb in &fingers_r {
                for &fj in &fb.joints {
                    pal[fj][3][0] += shift.x;
                    pal[fj][3][1] += shift.y;
                    pal[fj][3][2] += shift.z;
                }
            }
            pal[arm_r.shoulder][3] = [pal[wj][3][0] - 0.05, pal[wj][3][1] - 0.18, pal[wj][3][2] + 0.12, 1.0];

            let p = PoseContext::from_palette(erig, &lib.rig, &base, &pal);
            pal.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());

            let start = Instant::now();
            let mut enh = EnhancedPhysics::new(start);
            for k in 0..60 {
                enh.update(erig, &params, start + Duration::from_millis(k * 16), bones, p);
                enh.write_soft_deform(erig, &lib.rig, &base, &params, 1.0, &mut pal);
            }
            let mut out = Vec::new();
            enh.offsets(erig, &prig, &params, 1.0, &mut out);
            let pec_disp = out.iter().find(|o| o.0 == erig.pec_l).map_or(Vec3::ZERO, |o| o.1);
            let idx = crate::scene::anim::AVATAR_SOFT_DEFORM;
            let mc = pal[idx + 4];
            (pec_disp, pal[idx][3][3], mc[0][3], mc[3][1], mc[3][3])
        };

        // 1. Finger hovering 2.0 cm outside breast skin (`indent_m = -0.020`) -> zero push & zero GPU mark!
        let (hover_disp, hover_mark, _, _, _) = run_poke(-0.020);
        assert!(
            hover_disp.length() < 1e-4 && hover_mark == 0.0,
            "finger 2 cm outside skin must not push early like a fat tube: disp={hover_disp:?}, mark={hover_mark}"
        );

        // 2. Shallow 8 mm finger poke (`indent_m = 0.008`, inside pre-yield fat cushion):
        //    carves an exact ~7.6 mm-radius dimple (`inv_rim > 20`) with subtle initial spring stir,
        //    WITHOUT shoving the whole breast away prematurely!
        let (shallow_disp, shallow_mark, col_r, inv_rim, comp_shallow) = run_poke(0.008);
        assert_eq!(shallow_mark, aurora_render::AVATAR_SOFT_MARK);
        assert!(
            (col_r - r_index).abs() < 1e-4 && inv_rim > 20.0 && (comp_shallow - 0.008).abs() < 1.5e-3,
            "GPU indenter packs exact ~7.6 mm index fingertip with smooth multi-ring rim: r={col_r}, inv_rim={inv_rim}, comp={comp_shallow}"
        );
        assert!(
            shallow_disp.x < -0.0002 && shallow_disp.length() > 0.0005 && shallow_disp.length() < 0.006,
            "shallow 8 mm finger poke gently stirs breast while letting finger indent into fat first: {shallow_disp:?}"
        );

        // 3. Deep 22 mm finger push (`indent_m = 0.022`, past pre-yield cushion):
        //    engages deep tissue resistance and visibly pushes the breast away!
        let (deep_disp, _, _, _, comp_deep) = run_poke(0.022);
        assert!(
            comp_deep > comp_shallow
                && deep_disp.x < shallow_disp.x
                && deep_disp.length() > shallow_disp.length() * 4.0
                && deep_disp.length() > 0.015,
            "deeper 22 mm finger push strongly deflects bulk breast after initial fat indent: shallow={shallow_disp:?}, deep={deep_disp:?}"
        );
    }

    #[test]
    fn soft_deform_mesh_grid_stays_smooth_without_polygon_crunching() {
        fn wgsl_smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
            let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        }
        fn wgsl_soft_ramp(u: f32, eps: f32) -> f32 {
            if u <= -eps {
                0.0
            } else if u < eps {
                let t = u + eps;
                (t * t) / (4.0 * eps)
            } else {
                u
            }
        }
        fn wgsl_soft_max(a: f32, b: f32, k: f32) -> f32 {
            let h = (k - (a - b).abs()).max(0.0) / k;
            a.max(b) + h * h * k * 0.25
        }
        fn wgsl_soft_rim(s: f32) -> f32 {
            if s <= 0.0 || s >= 4.0 {
                0.0
            } else {
                s * s * (2.0 * (1.0 - s)).exp() * (1.0 - wgsl_smoothstep(2.6, 4.0, s))
            }
        }
        fn wgsl_soft_dome(q: f32, inv_r: f32) -> f32 {
            if inv_r <= 0.0 || q >= 1.0 {
                0.0
            } else {
                1.0 - wgsl_smoothstep(0.15, 1.0, q)
            }
        }
        fn eval_wgsl_soft_offset(pal: &[[[f32; 4]; 4]], p_skel: Vec3) -> Vec3 {
            let idx = crate::scene::anim::AVATAR_SOFT_DEFORM;
            let m0 = pal[idx];
            if m0[3][3] != aurora_render::AVATAR_SOFT_MARK {
                return Vec3::ZERO;
            }
            let m1 = pal[idx + 1];
            let m2 = pal[idx + 2];
            let v3 = |r: [f32; 4]| Vec3::new(r[0], r[1], r[2]);

            let w0 = wgsl_soft_dome((p_skel - v3(m0[0])).length() * m0[0][3], m0[0][3]);
            let w1 = wgsl_soft_dome((p_skel - v3(m0[1])).length() * m0[1][3], m0[1][3]);
            let w2 = wgsl_soft_dome((p_skel - v3(m0[2])).length() * m0[2][3], m0[2][3]);
            let w3 = wgsl_soft_dome((p_skel - v3(m0[3])).length() * m1[3][0], m1[3][0]);

            let g_chest = wgsl_smoothstep(m2[0][3], m2[0][3] + 0.080, (p_skel - v3(m1[0])).dot(v3(m2[0])));
            let g_torso = wgsl_smoothstep(m2[1][3], m2[1][3] + 0.080, (p_skel - v3(m1[1])).dot(v3(m2[1])));
            let g_butt = wgsl_smoothstep(m2[2][3], m2[2][3] + 0.090, (p_skel - v3(m1[2])).dot(v3(m2[2])));

            let comp = [
                w0 * g_chest * m1[3][2],
                w1 * g_chest * m1[3][2],
                w2 * g_torso * m1[3][2],
                w3 * g_butt * m1[3][2],
            ];
            let c_peak = comp[0].max(comp[1]).max(comp[2]).max(comp[3]);
            if c_peak <= 1e-4 {
                return Vec3::ZERO;
            }
            let max_d_region = (comp[0] * m1[0][3])
                .max(comp[1] * m1[0][3])
                .max(comp[2] * m1[1][3])
                .max(comp[3] * m1[2][3]);
            let count = (m1[3][1] as usize).min(6);
            let mut total = Vec3::ZERO;
            let mut support = 0.0f32;
            let mut firm_room = 0.0f32;
            for k in 0..count {
                let mc = pal[idx + 4 + k];
                let masked = [
                    (comp[0] * mc[2][0]).clamp(0.0, 1.0),
                    (comp[1] * mc[2][1]).clamp(0.0, 1.0),
                    (comp[2] * mc[2][2]).clamp(0.0, 1.0),
                    (comp[3] * mc[2][3]).clamp(0.0, 1.0),
                ];
                let c = 1.0 - (1.0 - masked[0]) * (1.0 - masked[1]) * (1.0 - masked[2]) * (1.0 - masked[3]);
                if c <= 1e-4 {
                    continue;
                }
                let bulge_amp = mc[3][0];
                let inv_rim = mc[3][1].min(24.0);
                let eps = 0.018_f32;
                let mass = (masked[0] + masked[1] + masked[2] + masked[3]).max(1e-6);
                let slider = (masked[0] * m2[3][0] + masked[1] * m2[3][1] + masked[2] * m2[3][2] + masked[3] * m2[3][3]) / mass;
                let surface_gain = 0.42 * slider / (0.65 + 0.45 * slider);
                let load = mc[3][3] * slider;
                let limit = (masked[0] * m1[0][3] + masked[1] * m1[0][3] + masked[2] * m1[1][3] + masked[3] * m1[2][3]) / mass;
                let body_out = ((v3(m2[0]) * (masked[0] + masked[1]) + v3(m2[1]) * masked[2] + v3(m2[2]) * masked[3]) / mass
                    + Vec3::new(1e-6, 0.0, 0.0))
                .normalize();
                let mut firm = mc[3][2] * slider.min(1.0);
                let (mut raw_offset, w_k, normal, gap) = if mc[1][3] < 1.5 {
                    let p0 = v3(mc[0]);
                    let patch_r = mc[0][3];
                    let n_c = v3(mc[1]);
                    let rel = p_skel - p0;
                    let z_n = rel.dot(n_c);
                    let depth_w = wgsl_smoothstep(-0.26, -0.13, z_n);
                    let tan_v = rel - n_c * z_n;
                    let r_tan2 = tan_v.length_squared();
                    let r_over = (r_tan2.sqrt() - patch_r).max(0.0);
                    let patch_w = (-(r_over * r_over) / (0.068 * 0.068)).exp();
                    if patch_w <= 1e-3 {
                        continue;
                    }
                    let gap = z_n.max(0.0) / 0.072;
                    let carried = load * (-gap * gap).exp();
                    let direct = surface_gain * wgsl_soft_ramp(-z_n, eps.max(0.032)).min(0.055);
                    let pressure = wgsl_soft_max(carried, direct, 0.010) * depth_w * patch_w;
                    let pen = limit * (pressure / limit.max(1e-5)).tanh();
                    let t_smooth = tan_v / (r_tan2 + 0.038 * 0.038).sqrt();
                    let push_p = (n_c * 0.78 - body_out * 0.28).normalize();
                    let spread = 0.09 * pen;
                    let rim = if z_n > 0.0 && bulge_amp > 0.0 {
                        let env = wgsl_soft_rim(z_n * inv_rim) * patch_w;
                        (t_smooth * 0.55 + body_out * 0.25) * (bulge_amp * env)
                    } else {
                        Vec3::ZERO
                    };
                    let cov = c * patch_w * wgsl_smoothstep(-0.28, -0.15, z_n) * (1.0 - wgsl_smoothstep(0.030, 0.18, z_n));
                    let mut offset = push_p * pen + t_smooth * spread + rim;
                    if masked[0] + masked[1] > 0.0 {
                        offset -= n_c * offset.dot(n_c).min(0.0);
                    }
                    (offset, cov, n_c, z_n)
                } else {
                    let seg_a = v3(mc[0]);
                    let r_col = mc[0][3];
                    let breast_sphere = mc[1][3] == 3.0;
                    let seg_b = if breast_sphere { seg_a } else { v3(mc[1]) };
                    let ab = seg_b - seg_a;
                    let ab_len2 = ab.length_squared();
                    let t_seg = if ab_len2 > 1e-8 {
                        ((p_skel - seg_a).dot(ab) / ab_len2).clamp(0.0, 1.0)
                    } else {
                        0.0
                    };
                    let c_pt = seg_a + ab * t_seg;
                    let diff = p_skel - c_pt;
                    let signed_d = diff.length() - r_col;
                    let out_axis = if breast_sphere {
                        let surface_out = -v3(mc[1]);
                        surface_out
                            .lerp(body_out, wgsl_smoothstep(0.10, 0.85, surface_out.dot(body_out)))
                            .normalize()
                    } else {
                        body_out
                    };
                    let z_b = diff.dot(out_axis);
                    let tan_v = diff - out_axis * z_b;
                    let r_tan2 = tan_v.length_squared();

                    let fine = 1.0 - wgsl_smoothstep(0.010, 0.032, r_col);
                    let core_r = (0.45 * r_col + 0.024).clamp(0.026, 0.055);
                    let t_smooth = tan_v / (r_tan2 + core_r * core_r).sqrt();
                    let broad_dir = (-out_axis * 0.82 + t_smooth * 0.42).normalize();
                    let fine_dir = (-out_axis + t_smooth * 0.15).normalize();
                    let push_dir = broad_dir.lerp(fine_dir, fine).normalize();

                    let broad_eps = eps.max(0.032);
                    let depth_w_broad = wgsl_smoothstep(-0.28, -0.16, signed_d);
                    let gap_broad = signed_d.max(0.0) / 0.072;
                    let carried_broad = load * (-gap_broad * gap_broad).exp();
                    let direct_broad = surface_gain * wgsl_soft_ramp(-signed_d, broad_eps).min(0.055);
                    let press_broad = wgsl_soft_max(carried_broad, direct_broad, 0.010) * depth_w_broad;

                    let dimple_sigma = (1.80 * r_col + 0.016).clamp(0.028, 0.050);
                    let bell_r = (-r_tan2 / (dimple_sigma * dimple_sigma)).exp();
                    let z_pen = wgsl_soft_ramp(z_b + r_col, 0.028);
                    let z_gate_fine = wgsl_smoothstep(-r_col - 0.065, -r_col - 0.005, z_b) * (1.0 - wgsl_smoothstep(0.028, 0.095, z_b));
                    let fine_gain = 0.36 * slider / (0.65 + 0.45 * slider);
                    let press_fine = wgsl_soft_max(load * 0.92, fine_gain * z_pen, 0.008).min(0.022) * bell_r * z_gate_fine;

                    let pressure = press_broad + (press_fine - press_broad) * fine;
                    let fine_cap = (0.80 * r_col + 0.008).clamp(0.014, 0.035);
                    let local_limit = limit + (limit.min(fine_cap) - limit) * fine;
                    let pen = local_limit * (pressure / local_limit.max(1e-5)).tanh();

                    let r_over_col = (r_tan2.sqrt() - r_col).max(0.0);
                    let rim_dist = signed_d + (r_over_col - signed_d) * fine;
                    let rim = if rim_dist > 0.0 && bulge_amp > 0.0 {
                        let z_rim_gate = 1.0 + ((1.0 - wgsl_smoothstep(0.028, 0.085, z_b.abs())) - 1.0) * fine;
                        let env = wgsl_soft_rim(rim_dist * inv_rim.min(18.0)) * z_rim_gate;
                        let rim_dir = (out_axis * 0.70 + t_smooth * 0.45).normalize();
                        rim_dir * (bulge_amp * env)
                    } else {
                        Vec3::ZERO
                    };
                    let cov_hi = (3.2 * r_col + 0.065).clamp(0.085, 0.18);
                    let cov_lo = 0.20 * cov_hi;
                    let cov_d = signed_d + (r_over_col - signed_d) * fine;
                    let cov = c * wgsl_smoothstep(-0.28, -0.16, signed_d) * (1.0 - wgsl_smoothstep(cov_lo, cov_hi, cov_d));
                    firm *= wgsl_smoothstep(0.25 * r_col, 0.75 * r_col, diff.length());
                    let normal = diff.normalize_or_zero();
                    let mut offset = push_dir * pen + rim;
                    if breast_sphere {
                        offset -= normal * offset.dot(normal).min(0.0) * wgsl_smoothstep(0.30 * r_col, 0.75 * r_col, diff.length());
                    }
                    (offset, cov, normal, signed_d)
                };
                if firm > 0.0 {
                    let breast = m0[usize::from(mc[2][0] <= mc[2][1])];
                    let width = (0.42 / breast[3].max(1e-4)).clamp(0.055, 0.10);
                    let delta = p_skel - v3(breast);
                    let tangent = (delta - normal * delta.dot(normal)) / width;
                    let edge = tangent * (0.5 * (1.0 - tangent.length_squared())).exp();
                    let band = (-(gap.max(0.0) / 0.065).powi(2)).exp();
                    let flatten = 0.70 * wgsl_soft_ramp(-gap, 0.016) + (0.34 * load).min(0.54 * limit) * band;
                    let knee = 0.36 * limit;
                    let lift = flatten.min(limit) + knee * ((flatten - limit).max(0.0) / knee.max(1e-5)).tanh();
                    let spread = (0.60 * limit).min(0.18 * load + 1.15 * bulge_amp) * band;
                    raw_offset = raw_offset.lerp(normal * lift + edge * spread, firm);
                    firm_room = firm_room.max(0.36 * limit * firm * w_k);
                }
                total += raw_offset * w_k;
                support += w_k;
            }
            total /= wgsl_soft_max(support, 1.0, 0.25);
            let len = total.length();
            if len <= 1e-6 || max_d_region <= 1e-6 {
                Vec3::ZERO
            } else {
                total * ((max_d_region + firm_room) / len).min(1.0)
            }
        }

        let lib = AvatarLibrary::load();
        let prig = PhysicsRig::new(&lib.shape_params, &lib.rig).expect("physics rig");
        let erig = prig.enhanced().expect("enhanced rig");
        let (base, mut palette, base_pose) = default_pose(erig, &lib.rig);
        palette.resize(crate::scene::anim::PALETTE_JOINTS, Mat4::IDENTITY.to_cols_array_2d());
        let bones = [
            (Vec3::new(0.0, 0.0, 1.5), Quat::IDENTITY),
            (Vec3::new(0.0, 0.0, 1.25), Quat::IDENTITY),
            (Vec3::new(0.0, 0.0, 1.0), Quat::IDENTITY),
        ];
        // Stress the deformation kernel at its maximum internal gain.
        let max_params = all_params(1.5).with_soft_deform(crate::scene::body_physics::SoftDeform {
            breasts: 2.0,
            belly: 2.0,
            butt: 2.0,
            bulge: 2.0,
        });

        let assert_grid_smooth = |label: &str, pal: &[[[f32; 4]; 4]], center: Vec3| -> f32 {
            let step = 0.008f32; // 8 mm polygon spacing on fitted mesh bodies
            let mut max_disp = 0.0f32;
            let mut max_strain = 0.0f32;
            let mut min_edge_ratio = 1.0f32;
            let mut max_curv = 0.0f32;
            for ix in -10..=10 {
                for iy in -12..=12 {
                    for iz in -12..=12 {
                        let p = center + Vec3::new(ix as f32 * step, iy as f32 * step, iz as f32 * step);
                        let u0 = eval_wgsl_soft_offset(pal, p);
                        max_disp = max_disp.max(u0.length());
                        for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                            let p_plus = p + axis * step;
                            let p_minus = p - axis * step;
                            let u_plus = eval_wgsl_soft_offset(pal, p_plus);
                            let u_minus = eval_wgsl_soft_offset(pal, p_minus);
                            let strain = (u_plus - u0).length() / step;
                            let edge_ratio = ((p_plus + u_plus) - (p + u0)).length() / step;
                            let curv = (u_plus - 2.0 * u0 + u_minus).length();
                            max_strain = max_strain.max(strain);
                            min_edge_ratio = min_edge_ratio.min(edge_ratio);
                            max_curv = max_curv.max(curv);
                        }
                    }
                }
            }
            assert!(
                min_edge_ratio > 0.58 && max_strain < 0.68 && max_curv < 0.0032,
                "{label}: polygons must stay smooth without crunching/folding: min_edge_ratio={min_edge_ratio:.3}, max_strain={max_strain:.3}, max_curv={max_curv:.5}, max_disp={max_disp:.4}"
            );
            max_disp
        };

        // 1. Exact video scenario: 36 cm (`R = 0.18 m`) sphere pressed from the 90-degree side & front
        //    at shallow (1.5 cm) and deep (9 cm) overlaps on the right breast!
        for (tag, cp_off, normal) in [
            ("front_shallow", Vec3::new(0.020, 0.0, 0.0), Vec3::NEG_X),
            (
                "side_shallow",
                Vec3::new(0.015, -0.020, -0.010),
                Vec3::new(-0.35, 0.90, 0.26).normalize(),
            ),
            (
                "side_deep_overlap",
                Vec3::new(-0.020, -0.005, -0.010),
                Vec3::new(-0.45, 0.86, 0.24).normalize(),
            ),
        ] {
            let mut pose = base_pose;
            pose.contacts[1][0] = LocalContact {
                source: ContactSource::Object(uuid::Uuid::from_u128(77)),
                tissue_offset: Vec3::ZERO,
                segment: None,
                point: base_pose.levers[1] + cp_off,
                normal,
                velocity: Vec3::ZERO,
                radius: base_pose.skin_depths[1],
                shape_radius: 0.18,
                patch_extent: 0.18,
                planar: true,
                active: true,
            };
            let start = Instant::now();
            let mut enh = EnhancedPhysics::new(start);
            for k in 0..40 {
                enh.update(erig, &max_params, start + Duration::from_millis(k * 16), bones, pose);
                enh.write_soft_deform(erig, &lib.rig, &base, &max_params, 1.0, &mut palette);
            }
            let chest_center = base_pose.bone_skel[0].0 + base_pose.bone_skel[0].1 * (base_pose.levers[1] + Vec3::new(0.04, 0.0, 0.0));
            let peak = assert_grid_smooth(tag, &palette, chest_center);
            assert!(
                peak > 0.008,
                "{tag}: sphere must still produce plush visible cushion indent: {peak}"
            );
        }

        // Sweep a shallow sphere across the outer flank and under both breasts.
        // At this pressure the firm-contact blend is zero. The ordinary dimple
        // must also move away from the local surface, including its free rim.
        let idx = crate::scene::anim::AVATAR_SOFT_DEFORM;
        for (target, side) in [(0, 1.0), (1, -1.0)] {
            for toward in [Vec3::Y * side, Vec3::NEG_Z, Vec3::new(-0.35, side * 0.86, -0.36).normalize()] {
                let mut pose = base_pose;
                let radius = 0.055;
                pose.contacts[target][0] = LocalContact {
                    source: ContactSource::Object(uuid::Uuid::from_u128(78)),
                    normal: -toward,
                    point: pose.levers[target] + toward * (radius - 0.010),
                    radius,
                    shape_radius: 0.055,
                    planar: true,
                    active: true,
                    ..Default::default()
                };
                let start = Instant::now();
                let mut state = EnhancedPhysics::new(start);
                for k in 0..40 {
                    state.update(erig, &max_params, start + Duration::from_millis(k * 16), bones, pose);
                    state.write_soft_deform(erig, &lib.rig, &base, &max_params, 1.0, &mut palette);
                }
                let sphere = palette[idx + 4..idx + 4 + MAX_SOFT_INDENTERS]
                    .iter()
                    .find(|m| m[1][3] == 3.0)
                    .unwrap();
                assert_eq!(sphere[3][2], 0.0);
                let center = Vec3::from_slice(&sphere[0]);
                let n = Vec3::from_slice(&sphere[1]);
                let mut peak = 0.0f32;
                for offset in [-0.025, 0.0, 0.025] {
                    let point = center + n * radius + Vec3::X * offset;
                    let projected = eval_wgsl_soft_offset(&palette, point).dot((point - center).normalize());
                    assert!(projected > -1e-6, "outer/underside pull: {projected}");
                    peak = peak.max(projected);
                }
                assert!(
                    peak > 0.002,
                    "outer/underside contact produced only {peak} m of normal displacement"
                );
            }
        }

        // A shelf pressing from underneath shortens the contour vertically and
        // displaces its free edge along the shelf. Exercise the packed solver output.
        let mut shelf_pose = base_pose;
        shelf_pose.contacts[0][0] = LocalContact {
            source: ContactSource::Object(uuid::Uuid::from_u128(79)),
            normal: Vec3::Z,
            point: base_pose.levers[0] + Vec3::Z * (0.042 - base_pose.skin_depths[0]),
            radius: base_pose.skin_depths[0],
            patch_extent: 0.15,
            planar: true,
            active: true,
            ..Default::default()
        };
        let start = Instant::now();
        let mut shelf_state = EnhancedPhysics::new(start);
        for k in 0..40 {
            shelf_state.update(erig, &max_params, start + Duration::from_millis(k * 16), bones, shelf_pose);
            shelf_state.write_soft_deform(erig, &lib.rig, &base, &max_params, 1.0, &mut palette);
        }
        let idx = crate::scene::anim::AVATAR_SOFT_DEFORM;
        let slot = (idx + 4..idx + 4 + MAX_SOFT_INDENTERS)
            .find(|&i| palette[i][3][2] > 0.99)
            .expect("loaded breast surface");
        let point = Vec3::from_slice(&palette[slot][0]);
        let normal = Vec3::from_slice(&palette[slot][1]);
        let side = base_pose.bone_skel[0].1 * Vec3::Y;
        let edge = point + side * 0.048;
        let deep = edge - normal * 0.024;
        let shallow = edge - normal * 0.004;
        let depth_span =
            |pal: &[[[f32; 4]; 4]]| (shallow + eval_wgsl_soft_offset(pal, shallow) - deep - eval_wgsl_soft_offset(pal, deep)).dot(normal);
        let mut ordinary = palette.clone();
        ordinary[slot][3][2] = 0.0;
        assert!(depth_span(&palette) < depth_span(&ordinary) - 0.004);
        assert!((eval_wgsl_soft_offset(&palette, edge) - eval_wgsl_soft_offset(&ordinary, edge)).dot(side) > 0.003);

        // 2. Narrow 7.6 mm Bento finger poke into left breast -> smooth multi-ring dimple without single-triangle spikes!
        let mut finger_pose = base_pose;
        let p_chest = base_pose.bone_skel[0].0 + base_pose.bone_skel[0].1 * base_pose.levers[0];
        let tip = p_chest + Vec3::new(base_pose.skin_depths[0] + 0.0076 - 0.010, 0.0, 0.0);
        finger_pose.contacts[0][0] = LocalContact {
            source: ContactSource::Limb(uuid::Uuid::from_u128(88), 23),
            tissue_offset: Vec3::ZERO,
            segment: Some([
                base_pose.levers[0] + Vec3::new(base_pose.skin_depths[0] - 0.0024, -0.025, 0.0),
                base_pose.levers[0] + Vec3::new(base_pose.skin_depths[0] - 0.0024, 0.0, 0.0),
            ]),
            point: base_pose.levers[0] + Vec3::new(base_pose.skin_depths[0] - 0.0024, 0.0, 0.0),
            normal: Vec3::NEG_X,
            velocity: Vec3::ZERO,
            radius: base_pose.skin_depths[0] + 0.0076,
            shape_radius: 0.0076,
            patch_extent: 0.0,
            planar: false,
            active: true,
        };
        let start = Instant::now();
        let mut enh = EnhancedPhysics::new(start);
        for k in 0..40 {
            enh.update(erig, &max_params, start + Duration::from_millis(k * 16), bones, finger_pose);
            enh.write_soft_deform(erig, &lib.rig, &base, &max_params, 1.0, &mut palette);
        }
        let dimple_peak = assert_grid_smooth("bento_finger_dimple", &palette, tip);
        assert!(
            dimple_peak > 0.005,
            "7.6 mm finger poke produces smooth localized fat dimple: {dimple_peak}"
        );
    }
}
