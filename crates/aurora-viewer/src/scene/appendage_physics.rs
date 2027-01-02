//! Coupled multi-bone chain physics for Bento ears (`mFaceEar1..2` Left/Right)
//! and Bento tails (`mTail1..6`) in Aurora's Enhanced Avatar Physics (#1786).
//!
//! - **Mesh-length driven:** Measures each avatar's actual visible worn rigged
//!   mesh lengths (from `GpuGeom::joint_bounds` + `SkinInfo` + `JointOverrides`)
//!   once per skeleton rebuild, so natural frequency, damping, gravity drape,
//!   wind lag, and bend limits scale automatically from short cat ears / bobtails
//!   up to long bunny ears / dragon tails (while keeping human ears <= 6.2 cm rigid).
//! - **Animation-blended:** Extracts each chain's live animated local transforms
//!   from the evaluated pose palette, integrates a coupled root-to-tip 120 Hz
//!   linearly-implicit SpringBone chain in world space (so upstream joint motion
//!   and playing Bento animations propagate genuine traveling S-waves down the
//!   chain), and composes local swing deltas back onto the animated pose with
//!   zero bone separation or scale shear.

use super::anim::{Rig, SkeletonBase};
use super::animesh::JointBounds;
use aurora_assets::SkinInfo;
use glam::{Mat4, Quat, Vec3};
use std::f32::consts::TAU;

/// Default `avatar_skeleton.xml` distal bone tip offsets when mesh bounds are still streaming.
const DEFAULT_EAR_TIP: Vec3 = Vec3::new(0.0, 0.0, 0.033);
const DEFAULT_TAIL_TIP: Vec3 = Vec3::new(-0.089, 0.0, 0.0);

/// Human ear length gate (m): ears <= 6.2 cm stay completely rigid; animal/elf
/// ears ramp smoothly to full physics by 9.5 cm.
const HUMAN_EAR_MIN_M: f32 = 0.062;
const ANIMAL_EAR_FULL_M: f32 = 0.095;

/// Feedforward low-pass time constants and angular safety limits (zero feedback lag).
const VEL_FILTER_TAU: f32 = 0.028;
const ACC_FILTER_TAU: f32 = 0.022;
const GAIT_FILTER_TAU: f32 = 0.032;
const MAX_ROOT_SPEED: f32 = 4.5;
const MAX_WIND_SPEED: f32 = 3.5;
const MAX_ANG_VEL: f32 = 12.0;
/// Maximum angular slew (rad) per `1/120 s` substep when curling onto a new obstacle,
/// preventing instant visual snapping or "broken" kinks on direct head-on blockages.
const MAX_CONTACT_SLEW_RAD: f32 = 0.052;
/// Soft proximity margin (m) outside external obstacles where smooth cat-tail wrapping begins.
const SOFT_WRAP_MARGIN: f32 = 0.044;

/// Capacity of per-chain external world surfaces and avatar limb/finger capsules.
pub const MAX_APPENDAGE_SURFACES: usize = 10;
pub const MAX_APPENDAGE_CAPSULES: usize = 32;

/// Capsule flags for root-attachment and rest-aware self-body clearance.
pub const CAP_FLAG_SKIP_LINK0: u8 = 1 << 0;
pub const CAP_FLAG_SELF_HEAD: u8 = 1 << 1;
pub const CAP_FLAG_SELF_BODY: u8 = 1 << 2;

/// One solid world object or terrain surface near an ear or tail chain.
#[derive(Clone, Copy, Debug, Default)]
pub struct AppendageSurface {
    pub point: Vec3,
    pub normal: Vec3,
    pub velocity: Vec3,
    /// `> 0.0` for curved primitives (spheres/cylinders): center = `point - normal * shape_radius`.
    /// `== 0.0` for flat / triangle-mesh / terrain surfaces bounded tangentially by `patch_extent`.
    pub shape_radius: f32,
    /// Tangential half-extent around `point` (`f32::INFINITY` for terrain).
    pub patch_extent: f32,
    pub active: bool,
}

/// One world-space anatomical limb, torso, head, hand, or Bento finger capsule
/// (from the wearer or any nearby avatar) that physically pushes ears or tails.
#[derive(Clone, Copy, Debug, Default)]
pub struct AppendageCapsule {
    pub a: Vec3,
    pub b: Vec3,
    pub vel_a: Vec3,
    pub vel_b: Vec3,
    pub radius: f32,
    pub flags: u8,
    pub active: bool,
}

/// Per-frame world object, terrain, self-limb/finger, and nearby-avatar contacts
/// gathered for an avatar's active ear and tail chains.
#[derive(Clone, Copy, Debug, Default)]
pub struct AppendageContacts {
    /// Also disables the sole-height mesh floor estimate while seated.
    pub skip_tail_objects: bool,
    pub ear_surfaces: [AppendageSurface; MAX_APPENDAGE_SURFACES],
    pub tail_surfaces: [AppendageSurface; MAX_APPENDAGE_SURFACES],
    pub ear_capsules: [AppendageCapsule; MAX_APPENDAGE_CAPSULES],
    pub tail_capsules: [AppendageCapsule; MAX_APPENDAGE_CAPSULES],
}

/// Previous-frame simulated world-space link tips, used by contact gathering so
/// chains bent around walls, chairs, or limbs never lose track of their collider.
#[derive(Clone, Copy, Debug, Default)]
pub struct AppendageSimProbes {
    pub ear_l: [Option<Vec3>; 2],
    pub ear_r: [Option<Vec3>; 2],
    pub tail: [Option<Vec3>; 6],
}

#[inline]
pub(super) fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Smoothly maps ear mesh length (m) into `[0, 1]` activation so human ears
/// rigged to `mFaceEar1/2` stay still while animal/elf ears bounce naturally.
#[inline]
pub fn ear_length_activation(total_length_m: f32) -> f32 {
    smoothstep(HUMAN_EAR_MIN_M, ANIMAL_EAR_FULL_M, total_length_m)
}

/// Resolved Bento ear and tail joint indices for an avatar skeleton.
#[derive(Clone, Copy, Debug)]
pub struct AppendageRig {
    pub pelvis: usize,
    pub head: Option<usize>,
    pub ear_parent: Option<usize>,
    pub ear_l: Option<[usize; 2]>,
    pub ear_r: Option<[usize; 2]>,
    pub tail_parent: usize,
    pub tail: Option<[usize; 6]>,
    pub hip_l: Option<usize>,
    pub knee_l: Option<usize>,
    pub hip_r: Option<usize>,
    pub knee_r: Option<usize>,
    pub ankle_l: Option<usize>,
    pub ankle_r: Option<usize>,
}

impl AppendageRig {
    pub fn new(rig: &Rig) -> Option<Self> {
        let joint = |n: &str| rig.names.get(n).copied();
        let pelvis = joint("mPelvis")?;
        let head = joint("mHead");
        let ear_parent = joint("mFaceRoot").or(head);
        let ear_l = match (joint("mFaceEar1Left"), joint("mFaceEar2Left")) {
            (Some(a), Some(b)) => Some([a, b]),
            _ => None,
        };
        let ear_r = match (joint("mFaceEar1Right"), joint("mFaceEar2Right")) {
            (Some(a), Some(b)) => Some([a, b]),
            _ => None,
        };
        let tail = match (
            joint("mTail1"),
            joint("mTail2"),
            joint("mTail3"),
            joint("mTail4"),
            joint("mTail5"),
            joint("mTail6"),
        ) {
            (Some(j1), Some(j2), Some(j3), Some(j4), Some(j5), Some(j6)) => Some([j1, j2, j3, j4, j5, j6]),
            _ => None,
        };
        Some(Self {
            pelvis,
            head,
            ear_parent,
            ear_l,
            ear_r,
            tail_parent: pelvis,
            tail,
            hip_l: joint("mHipLeft"),
            knee_l: joint("mKneeLeft"),
            hip_r: joint("mHipRight"),
            knee_r: joint("mKneeRight"),
            ankle_l: joint("mAnkleLeft"),
            ankle_r: joint("mAnkleRight"),
        })
    }
}

/// Measured rest geometry of one rigged appendage chain (`N = 2` ears, `N = 6` tail).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChainGeometry<const N: usize> {
    /// Highest active rigged link count (`0` = no visible mesh weighted to this chain).
    pub active_links: usize,
    /// Total measured Euclidean mesh length from root pivot to farthest mesh tip (m).
    pub total_length: f32,
    /// Bone-axis vector from link `i`'s pivot toward link `i + 1` (or tip), in link `i`'s local frame (m).
    pub link_vecs: [Vec3; N],
    /// Per-link Euclidean length (m).
    pub link_lens: [f32; N],
    /// `true` once measured from streamed `GpuGeom::joint_bounds` rather than `SkinInfo` fallback.
    pub from_mesh_bounds: bool,
}

impl<const N: usize> Default for ChainGeometry<N> {
    fn default() -> Self {
        Self {
            active_links: 0,
            total_length: 0.0,
            link_vecs: [Vec3::X; N],
            link_lens: [0.05; N],
            from_mesh_bounds: false,
        }
    }
}

/// Cached per-avatar ear and tail mesh lengths measured on skeleton rebuild.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AppendageGeometry {
    pub ear_l: ChainGeometry<2>,
    pub ear_r: ChainGeometry<2>,
    pub tail: ChainGeometry<6>,
    /// `true` while any worn ear/tail mesh has `SkinInfo` but is still streaming geometry.
    pub pending_mesh: bool,
}

impl AppendageGeometry {
    /// Whether any Bento ear (longer than a human ear) or Bento tail is actively worn.
    pub fn has_any(&self) -> bool {
        let ear_on = |e: &ChainGeometry<2>| {
            e.active_links > 0 && ear_length_activation(e.total_length) > 1e-3 && (e.from_mesh_bounds || e.total_length > 0.085)
        };
        ear_on(&self.ear_l) || ear_on(&self.ear_r) || (self.tail.active_links > 0 && self.tail.total_length >= 0.04)
    }

    /// Measure actual worn ear and tail mesh lengths from visible rigged meshes'
    /// `joint_bounds` (with `SkinInfo` + `JointOverrides` fallback while LODs stream).
    pub fn measure<'a>(
        arig: &AppendageRig,
        rig: &Rig,
        base: &SkeletonBase,
        meshes: impl Iterator<Item = (&'a SkinInfo, Option<&'a [JointBounds]>)>,
    ) -> Self {
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);

        struct Accum<const N: usize> {
            joints: [usize; N],
            has_mesh: [bool; N],
            has_bounds: [bool; N],
            best_tip_local: [Vec3; N],
            best_tip_len2: [f32; N],
            max_root_reach: f32,
            root_pos: Vec3,
        }
        impl<const N: usize> Accum<N> {
            fn new(joints: [usize; N], neutral: &[Mat4]) -> Self {
                let root_pos = neutral.get(joints[0]).map_or(Vec3::ZERO, |m| m.w_axis.truncate());
                Self {
                    joints,
                    has_mesh: [false; N],
                    has_bounds: [false; N],
                    best_tip_local: [Vec3::ZERO; N],
                    best_tip_len2: [0.0; N],
                    max_root_reach: 0.0,
                    root_pos,
                }
            }

            fn index_of(&self, joint: usize) -> Option<usize> {
                self.joints.iter().position(|&j| j == joint)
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

            fn finalize(&self, neutral: &[Mat4], default_tip: Vec3) -> ChainGeometry<N> {
                let active_links = self.has_mesh.iter().rposition(|&h| h).map_or(0, |i| i + 1);
                if active_links == 0 {
                    return ChainGeometry::default();
                }
                let mut link_vecs = [default_tip; N];
                let mut link_lens = [default_tip.length().max(0.03); N];
                let mut sum_len = 0.0f32;
                let any_bounds = self.has_bounds.iter().any(|&b| b);

                for i in 0..N {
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
                    } else if i + 1 < N {
                        // Fallback while bounds stream: use next skeleton child offset if non-zero.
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
                    let len = vec_local.length().clamp(0.025, 0.85);
                    link_vecs[i] = vec_local.normalize_or(default_tip.normalize_or(Vec3::Z)) * len;
                    link_lens[i] = len;
                    if i < active_links {
                        sum_len += len;
                    }
                }
                let total_length = sum_len.max(self.max_root_reach).clamp(0.02, 3.0);
                ChainGeometry {
                    active_links,
                    total_length,
                    link_vecs,
                    link_lens,
                    from_mesh_bounds: any_bounds,
                }
            }
        }

        let mut acc_ear_l = arig.ear_l.map(|j| Accum::new(j, &neutral));
        let mut acc_ear_r = arig.ear_r.map(|j| Accum::new(j, &neutral));
        let mut acc_tail = arig.tail.map(|j| Accum::new(j, &neutral));
        let mut pending_mesh = false;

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
                    } else if let Some(acc) = acc_ear_r.as_mut()
                        && let Some(slot) = acc.index_of(joint)
                    {
                        acc.add_bound(slot, ib, jw, b);
                    } else if let Some(acc) = acc_tail.as_mut()
                        && let Some(slot) = acc.index_of(joint)
                    {
                        acc.add_bound(slot, ib, jw, b);
                    }
                }
            } else {
                let mut touches_appendage = false;
                for name in &skin.joint_names {
                    let Some(&joint) = rig.names.get(name) else {
                        continue;
                    };
                    if let Some(acc) = acc_ear_l.as_mut()
                        && let Some(slot) = acc.index_of(joint)
                    {
                        acc.has_mesh[slot] = true;
                        touches_appendage = true;
                    } else if let Some(acc) = acc_ear_r.as_mut()
                        && let Some(slot) = acc.index_of(joint)
                    {
                        acc.has_mesh[slot] = true;
                        touches_appendage = true;
                    } else if let Some(acc) = acc_tail.as_mut()
                        && let Some(slot) = acc.index_of(joint)
                    {
                        acc.has_mesh[slot] = true;
                        touches_appendage = true;
                    }
                }
                if touches_appendage {
                    pending_mesh = true;
                }
            }
        }

        let ear_l = acc_ear_l.map(|a| a.finalize(&neutral, DEFAULT_EAR_TIP)).unwrap_or_default();
        let ear_r = acc_ear_r.map(|a| a.finalize(&neutral, DEFAULT_EAR_TIP)).unwrap_or_default();
        let tail = acc_tail.map(|a| a.finalize(&neutral, DEFAULT_TAIL_TIP)).unwrap_or_default();

        Self {
            ear_l,
            ear_r,
            tail,
            pending_mesh,
        }
    }
}

/// Per-frame animated local pose of one appendage chain extracted from `palette`.
#[derive(Clone, Copy, Debug)]
pub struct ChainPose<const N: usize> {
    pub valid: bool,
    pub parent_pos: Vec3,
    pub parent_rot: Quat,
    pub local_pos: [Vec3; N],
    pub local_rot: [Quat; N],
}

impl<const N: usize> Default for ChainPose<N> {
    fn default() -> Self {
        Self {
            valid: false,
            parent_pos: Vec3::ZERO,
            parent_rot: Quat::IDENTITY,
            local_pos: [Vec3::ZERO; N],
            local_rot: [Quat::IDENTITY; N],
        }
    }
}

impl<const N: usize> ChainPose<N> {
    fn extract(parent: usize, joints: [usize; N], palette: &[[[f32; 4]; 4]]) -> Self {
        let Some(pm) = palette.get(parent).map(Mat4::from_cols_array_2d) else {
            return Self::default();
        };
        let (_, pr, pt) = pm.to_scale_rotation_translation();
        if !(pt.is_finite() && pr.is_finite()) {
            return Self::default();
        }
        let parent_rot = pr.normalize();
        let mut local_pos = [Vec3::ZERO; N];
        let mut local_rot = [Quat::IDENTITY; N];
        let mut prev_pos = pt;
        let mut prev_rot = parent_rot;

        for (i, &j) in joints.iter().enumerate() {
            let Some(jm) = palette.get(j).map(Mat4::from_cols_array_2d) else {
                return Self::default();
            };
            let (_, r, t) = jm.to_scale_rotation_translation();
            if !(t.is_finite() && r.is_finite()) {
                return Self::default();
            }
            let r = r.normalize();
            let inv_prev = prev_rot.inverse();
            local_pos[i] = inv_prev * (t - prev_pos);
            local_rot[i] = (inv_prev * r).normalize();
            prev_pos = t;
            prev_rot = r;
        }

        Self {
            valid: true,
            parent_pos: pt,
            parent_rot,
            local_pos,
            local_rot,
        }
    }

    fn lerp(&self, other: &Self, f: f32) -> Self {
        if !(self.valid && other.valid) {
            return if other.valid { *other } else { *self };
        }
        Self {
            valid: true,
            parent_pos: self.parent_pos.lerp(other.parent_pos, f),
            parent_rot: self.parent_rot.slerp(other.parent_rot, f).normalize(),
            local_pos: std::array::from_fn(|i| self.local_pos[i].lerp(other.local_pos[i], f)),
            local_rot: std::array::from_fn(|i| self.local_rot[i].slerp(other.local_rot[i], f).normalize()),
        }
    }
}

/// World-anchored per-frame kinematic snapshot for all ear and tail chains.
#[derive(Clone, Copy, Debug)]
pub struct AppendagePose {
    /// Exact skeleton-space -> world-space rigid transform (`avatar_skeleton_to_world`).
    pub skel_pos: Vec3,
    pub skel_rot: Quat,
    pub skel_scale: Vec3,
    /// Optional floor height in world metres (soles when standing upright, or terrain height).
    pub floor_z_world: Option<f32>,
    /// Cranium sphere center in world space for fallback ear head clearance.
    pub head_center_w: Option<Vec3>,
    /// Pelvis center and upper thigh capsules in world space for fallback tail body clearance.
    pub pelvis_w: Vec3,
    pub thigh_l_w: Option<[Vec3; 2]>,
    pub thigh_r_w: Option<[Vec3; 2]>,
    /// Pelvis-local forward thigh pitch `[left, right]` (`[-1, 1]`) for rhythmic walking bob & sway.
    pub thigh_fwd: [f32; 2],
    pub ear_l: ChainPose<2>,
    pub ear_r: ChainPose<2>,
    pub tail: ChainPose<6>,
}

impl Default for AppendagePose {
    fn default() -> Self {
        Self {
            skel_pos: Vec3::ZERO,
            skel_rot: Quat::IDENTITY,
            skel_scale: Vec3::ONE,
            floor_z_world: None,
            head_center_w: None,
            pelvis_w: Vec3::ZERO,
            thigh_l_w: None,
            thigh_r_w: None,
            thigh_fwd: [0.0; 2],
            ear_l: ChainPose::default(),
            ear_r: ChainPose::default(),
            tail: ChainPose::default(),
        }
    }
}

impl AppendagePose {
    pub fn from_palette(
        arig: &AppendageRig,
        geom: &AppendageGeometry,
        skel_to_world: Mat4,
        palette: &[[[f32; 4]; 4]],
        ground_z: Option<f32>,
        contacts: &AppendageContacts,
    ) -> Self {
        if !geom.has_any() {
            return Self::default();
        }
        let (s_raw, r_raw, t_raw) = skel_to_world.to_scale_rotation_translation();
        let skel_pos = if t_raw.is_finite() { t_raw } else { Vec3::ZERO };
        let skel_rot = if r_raw.is_finite() { r_raw.normalize() } else { Quat::IDENTITY };
        let skel_scale = if s_raw.is_finite() && s_raw.abs().min_element() > 1e-4 {
            s_raw
        } else {
            Vec3::ONE
        };
        let to_world = |p_skel: Vec3| skel_pos + skel_rot * (p_skel * skel_scale);

        let pt_w = |j: usize| -> Option<Vec3> {
            let m = palette.get(j)?;
            let p = Vec3::new(m[3][0], m[3][1], m[3][2]);
            p.is_finite().then(|| to_world(p))
        };

        let ear_l = match (arig.ear_parent, arig.ear_l) {
            (Some(p), Some(js)) if geom.ear_l.active_links > 0 => ChainPose::extract(p, js, palette),
            _ => ChainPose::default(),
        };
        let ear_r = match (arig.ear_parent, arig.ear_r) {
            (Some(p), Some(js)) if geom.ear_r.active_links > 0 => ChainPose::extract(p, js, palette),
            _ => ChainPose::default(),
        };
        let tail = match arig.tail {
            Some(js) if geom.tail.active_links > 0 => ChainPose::extract(arig.tail_parent, js, palette),
            _ => ChainPose::default(),
        };

        let head_center_w = arig.head.and_then(|h| {
            let m = Mat4::from_cols_array_2d(palette.get(h)?);
            let p = m.transform_point3(Vec3::new(0.015, 0.0, 0.055));
            p.is_finite().then(|| to_world(p))
        });

        let pelvis_w = pt_w(arig.pelvis).unwrap_or(skel_pos);
        let thigh_l_w = match (arig.hip_l.and_then(pt_w), arig.knee_l.and_then(pt_w)) {
            (Some(a), Some(b)) => Some([a, b]),
            _ => None,
        };
        let thigh_r_w = match (arig.hip_r.and_then(pt_w), arig.knee_r.and_then(pt_w)) {
            (Some(a), Some(b)) => Some([a, b]),
            _ => None,
        };
        let pelvis_fwd_w = palette
            .get(arig.pelvis)
            .map(|m| {
                let (_, pr, _) = Mat4::from_cols_array_2d(m).to_scale_rotation_translation();
                let pr = if pr.is_finite() { pr.normalize() } else { Quat::IDENTITY };
                (skel_rot * pr * Vec3::X).normalize_or(skel_rot * Vec3::X)
            })
            .unwrap_or_else(|| skel_rot * Vec3::X);
        let thigh_pitch = |seg: Option<[Vec3; 2]>| -> f32 {
            seg.and_then(|[a, b]| (b - a).try_normalize())
                .map_or(0.0, |d| d.dot(pelvis_fwd_w).clamp(-1.0, 1.0))
        };
        let thigh_fwd = [thigh_pitch(thigh_l_w), thigh_pitch(thigh_r_w)];

        // Derive a safe floor height: when upright, use the avatar's lower sole
        // so tails glide cleanly on skyboxes and mesh floors as well as terrain.
        let upright = (skel_rot * Vec3::Z).z > 0.72;
        // Raised feet must not leave an invisible seat when object contact is off.
        let sole_z = if upright && !contacts.skip_tail_objects {
            match (arig.ankle_l.and_then(pt_w), arig.ankle_r.and_then(pt_w)) {
                (Some(a), Some(b)) => Some(a.z.min(b.z) - 0.055),
                (Some(a), None) | (None, Some(a)) => Some(a.z - 0.055),
                (None, None) => None,
            }
        } else {
            None
        };
        let floor_z_world = match (ground_z.filter(|z| z.is_finite()), sole_z) {
            (Some(g), Some(s)) => Some(g.max(s)),
            (Some(g), None) => Some(g),
            (None, Some(s)) => Some(s),
            (None, None) => None,
        };

        Self {
            skel_pos,
            skel_rot,
            skel_scale,
            floor_z_world,
            head_center_w,
            pelvis_w,
            thigh_l_w,
            thigh_r_w,
            thigh_fwd,
            ear_l,
            ear_r,
            tail,
        }
    }

    pub fn lerp(&self, other: &Self, f: f32) -> Self {
        let lerp_opt_v3 = |a: Option<Vec3>, b: Option<Vec3>| match (a, b) {
            (Some(u), Some(v)) => Some(u.lerp(v, f)),
            (_, Some(v)) => Some(v),
            (Some(u), None) => Some(u),
            (None, None) => None,
        };
        let lerp_opt_seg = |a: Option<[Vec3; 2]>, b: Option<[Vec3; 2]>| match (a, b) {
            (Some(u), Some(v)) => Some([u[0].lerp(v[0], f), u[1].lerp(v[1], f)]),
            (_, Some(v)) => Some(v),
            (Some(u), None) => Some(u),
            (None, None) => None,
        };
        Self {
            skel_pos: self.skel_pos.lerp(other.skel_pos, f),
            skel_rot: self.skel_rot.slerp(other.skel_rot, f).normalize(),
            skel_scale: self.skel_scale.lerp(other.skel_scale, f),
            floor_z_world: match (self.floor_z_world, other.floor_z_world) {
                (Some(a), Some(b)) => Some(a + (b - a) * f),
                (_, Some(b)) => Some(b),
                (Some(a), None) => Some(a),
                (None, None) => None,
            },
            head_center_w: lerp_opt_v3(self.head_center_w, other.head_center_w),
            pelvis_w: self.pelvis_w.lerp(other.pelvis_w, f),
            thigh_l_w: lerp_opt_seg(self.thigh_l_w, other.thigh_l_w),
            thigh_r_w: lerp_opt_seg(self.thigh_r_w, other.thigh_r_w),
            thigh_fwd: [
                self.thigh_fwd[0] + (other.thigh_fwd[0] - self.thigh_fwd[0]) * f,
                self.thigh_fwd[1] + (other.thigh_fwd[1] - self.thigh_fwd[1]) * f,
            ],
            ear_l: self.ear_l.lerp(&other.ear_l, f),
            ear_r: self.ear_r.lerp(&other.ear_r, f),
            tail: self.tail.lerp(&other.tail, f),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct LinkTuning {
    pub(super) omega: f32,
    pub(super) zeta: f32,
    pub(super) gravity: f32,
    pub(super) wind_drag: f32,
    pub(super) drive_gain: f32,
    pub(super) max_accel: f32,
    pub(super) couple_gain: f32,
    pub(super) max_angle_rad: f32,
    pub(super) col_max_angle_rad: f32,
    pub(super) link_radius: f32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct CollisionHit {
    pub(super) pos: Vec3,
    pub(super) normal: Vec3,
    pub(super) wrap_dir: Vec3,
    pub(super) vel_kick: Vec3,
    pub(super) pushed: f32,
    /// `0..=1` opposing-constraint pinch metric (`1 - |ΣF| / Σ|F|`).
    pub(super) pinch: f32,
    pub(super) damp: f32,
}

#[derive(Clone, Debug)]
pub(super) struct ChainState<const N: usize> {
    initialized: bool,
    geom_links: usize,
    geom_len: f32,
    prev_skel_pos: Vec3,
    smooth_root_vel: Vec3,
    /// Pure animated-pose feedforward kinematics (zero physics feedback -> unconditionally stable).
    prev_mid_w: [Vec3; N],
    vel_mid_w: [Vec3; N],
    acc_mid_w: [Vec3; N],
    /// Local 2-DOF swing rotation vector (orthogonal to `bone_dir_local`) and angular velocity (rad, rad/s).
    theta: [Vec3; N],
    ang_vel: [Vec3; N],
    /// Sticky coherent wrap direction & smooth contact state so chains curl gracefully around
    /// characters/objects/floors like a cat's tail and uncurl smoothly off them without snapping.
    wrap_hint: [Vec3; N],
    contact_blend: [f32; N],
    /// Smoothly filtered transpose-Jacobian (`J^T F`) escape force propagated backward from
    /// downstream blocked/seated links so `mTail1`/`mTail2` route cleanly out from under the butt.
    upstream_escape_w: [Vec3; N],
    /// Lyapunov anti-spaz monitor: detects conflicting contact reversals / extreme tight pinches
    /// and smoothly engages an overdamped velvet brake so chains can NEVER panic or vibrate.
    prev_contact_dth: [Vec3; N],
    chatter_energy: [f32; N],
    /// World-space simulated tips for contact-gathering probes.
    tip_pos_w: [Vec3; N],
    prev_delta: [Quat; N],
    cur_delta: [Quat; N],
}

impl<const N: usize> Default for ChainState<N> {
    fn default() -> Self {
        Self {
            initialized: false,
            geom_links: 0,
            geom_len: 0.0,
            prev_skel_pos: Vec3::ZERO,
            smooth_root_vel: Vec3::ZERO,
            prev_mid_w: [Vec3::ZERO; N],
            vel_mid_w: [Vec3::ZERO; N],
            acc_mid_w: [Vec3::ZERO; N],
            theta: [Vec3::ZERO; N],
            ang_vel: [Vec3::ZERO; N],
            wrap_hint: [Vec3::ZERO; N],
            contact_blend: [0.0; N],
            upstream_escape_w: [Vec3::ZERO; N],
            prev_contact_dth: [Vec3::ZERO; N],
            chatter_energy: [0.0; N],
            tip_pos_w: [Vec3::ZERO; N],
            prev_delta: [Quat::IDENTITY; N],
            cur_delta: [Quat::IDENTITY; N],
        }
    }
}

/// Optional hair-specific aerodynamic & contact-friction extensions for [`ChainState::step`].
/// Ears and tails pass [`ChainStepExtras::default()`], leaving their behavior 100% unchanged.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ChainStepExtras<'a> {
    /// Per-link reaction in units of gravity. Missing entries are freely suspended.
    pub gravity_support_w: &'a [Vec3],
    /// Fraction of each link's rotational acceleration to suppress for hair.
    pub rotation_filter: &'a [f32],
    /// Ambient world-space wind velocity (m/s) including outdoor breezes & per-strand gust eddies.
    pub ambient_wind_w: Vec3,
    /// Blend (`0..1`) from legacy isotropic root air drag to anisotropic cross-strand air cushioning.
    pub anisotropic_drag: f32,
    /// Coulomb tangential sliding friction & soft stiction (`0..1`) while resting on shoulders/body/bedding.
    pub surface_friction: f32,
}

impl<const N: usize> ChainState<N> {
    pub(super) fn reset(&mut self) {
        self.initialized = false;
        self.smooth_root_vel = Vec3::ZERO;
        self.vel_mid_w = [Vec3::ZERO; N];
        self.acc_mid_w = [Vec3::ZERO; N];
        self.theta = [Vec3::ZERO; N];
        self.ang_vel = [Vec3::ZERO; N];
        self.wrap_hint = [Vec3::ZERO; N];
        self.contact_blend = [0.0; N];
        self.upstream_escape_w = [Vec3::ZERO; N];
        self.prev_contact_dth = [Vec3::ZERO; N];
        self.chatter_energy = [0.0; N];
        self.prev_delta = [Quat::IDENTITY; N];
        self.cur_delta = [Quat::IDENTITY; N];
    }

    pub(super) fn is_initialized(&self) -> bool {
        self.initialized
    }

    pub(super) fn sim_tips(&self) -> [Option<Vec3>; N] {
        if !self.initialized {
            return [None; N];
        }
        std::array::from_fn(|i| (i < self.geom_links && self.tip_pos_w[i].is_finite()).then_some(self.tip_pos_w[i]))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn step(
        &mut self,
        geom: &ChainGeometry<N>,
        pose: &ChainPose<N>,
        skel_pos: Vec3,
        skel_rot: Quat,
        skel_scale: Vec3,
        tuning: &[LinkTuning; N],
        amplitude: f32,
        extra_accel_w: Vec3,
        default_wrap_side_w: Vec3,
        seated_factor: f32,
        floor_z: Option<f32>,
        extras: ChainStepExtras<'_>,
        mut collide: impl FnMut(usize, Vec3, Vec3, Vec3, Vec3, f32, f32, Vec3, Vec3) -> CollisionHit,
        h: f32,
    ) {
        let active = geom.active_links.min(N);
        if active == 0 || !pose.valid || amplitude <= 1e-4 {
            self.reset();
            return;
        }
        // Re-seed smoothly if the avatar swapped ears/tail for a very different length.
        if self.initialized && (self.geom_links != active || (self.geom_len - geom.total_length).abs() > 0.12) {
            self.initialized = false;
        }

        let avg_scale = ((skel_scale.x.abs() + skel_scale.y.abs() + skel_scale.z.abs()) / 3.0).clamp(0.25, 4.0);
        let parent_pos_w = skel_pos + skel_rot * (pose.parent_pos * skel_scale);
        let parent_rot_w = (skel_rot * pose.parent_rot).normalize();
        if !(parent_pos_w.is_finite() && parent_rot_w.is_finite()) {
            self.reset();
            return;
        }

        // First walk the pure animated chain (zero physics feedback) to compute each link's
        // center-of-mass world position for smooth, jitter-free feedforward inertial driving.
        let mut anim_mid_w = [Vec3::ZERO; N];
        let mut anim_tip_w = [Vec3::ZERO; N];
        {
            let mut ap = parent_pos_w;
            let mut ar = parent_rot_w;
            let root = parent_pos_w + parent_rot_w * (pose.local_pos[0] * avg_scale);
            for i in 0..N {
                ap += ar * (pose.local_pos[i] * avg_scale);
                ar = (ar * pose.local_rot[i]).normalize();
                let b_len = (geom.link_lens[i] * avg_scale).max(0.02);
                let b_dir = (ar * geom.link_vecs[i]).normalize_or(Vec3::NEG_X);
                let middle = ap + b_dir * (0.55 * b_len);
                // Changing the gravity target turns a guide even when the
                // scalp is still. Shorten its inertial lever while retaining
                // all motion of the root. Other chains use the full lever.
                anim_mid_w[i] = match extras.rotation_filter.get(i) {
                    Some(&fraction) => middle.lerp(root, fraction),
                    None => middle,
                };
                anim_tip_w[i] = ap + b_dir * b_len;
            }
        }

        if !self.initialized {
            self.prev_skel_pos = skel_pos;
            self.smooth_root_vel = Vec3::ZERO;
            self.prev_mid_w = anim_mid_w;
            self.vel_mid_w = [Vec3::ZERO; N];
            self.acc_mid_w = [Vec3::ZERO; N];
            self.theta = [Vec3::ZERO; N];
            self.ang_vel = [Vec3::ZERO; N];
            self.wrap_hint = [Vec3::ZERO; N];
            self.contact_blend = [0.0; N];
            self.upstream_escape_w = [Vec3::ZERO; N];
            self.prev_contact_dth = [Vec3::ZERO; N];
            self.chatter_energy = [0.0; N];
            self.tip_pos_w = anim_tip_w;
            self.prev_delta = [Quat::IDENTITY; N];
            self.cur_delta = [Quat::IDENTITY; N];
            self.geom_links = active;
            self.geom_len = geom.total_length;
            self.initialized = true;
            return;
        }

        let inv_h = 1.0 / h.max(1e-4);
        let d_root = skel_pos - self.prev_skel_pos;
        self.prev_skel_pos = skel_pos;
        let snap_jump = !d_root.is_finite() || d_root.length_squared() > 0.25 * 0.25;

        let vel_alpha = 1.0 - (-h / VEL_FILTER_TAU).exp();
        let acc_alpha = 1.0 - (-h / ACC_FILTER_TAU).exp();
        let contact_rise = 1.0 - (-h / 0.045).exp();
        let contact_decay = 1.0 - (-h / 0.22).exp();
        let wrap_decay = (-h / 0.32).exp();
        let chatter_rise = 1.0 - (-h / 0.035).exp();
        let chatter_decay = 1.0 - (-h / 0.22).exp();
        let escape_alpha = 1.0 - (-h / 0.085).exp();

        let raw_root_vel = if snap_jump {
            Vec3::ZERO
        } else {
            (d_root * inv_h).clamp_length_max(MAX_ROOT_SPEED)
        };
        self.smooth_root_vel = self.smooth_root_vel.lerp(raw_root_vel, vel_alpha);
        let v_air = self.smooth_root_vel.clamp_length_max(MAX_WIND_SPEED);

        // Pre-compute deepest animated reach below floor so very long tails begin curving
        // smoothly upstream instead of kinking sharply at a single joint against the ground.
        let deep_floor_deficit = floor_z.map_or(0.0, |fz| {
            let lowest_tip = anim_tip_w[..active].iter().map(|p| p.z).fold(f32::INFINITY, f32::min);
            (fz + 0.08 - lowest_tip).max(0.0)
        });

        let mut sim_parent_pos = parent_pos_w;
        let mut sim_parent_rot = parent_rot_w;
        // Feedforward exact analytical parent-physics acceleration (d'Alembert coupling -> silky S-waves!).
        let mut parent_phys_accel_w = Vec3::ZERO;
        // Coherent chain-wide wrap side propagated root -> tip so all 6 bones curl around the SAME side!
        let mut chain_wrap_hint = Vec3::ZERO;
        // Forward pinch-calming envelope so links trailing out of a vice-grip also stay velvet-calm.
        let mut chain_ce = 0.0f32;
        // Per-link collision feedback recorded on the forward pass for `J^T F` backward root routing!
        let mut link_escape_raw = [Vec3::ZERO; N];
        let fwd_w = (skel_rot * Vec3::X).normalize_or(Vec3::X);

        for i in 0..N {
            self.prev_delta[i] = self.cur_delta[i];
            let pivot_w = sim_parent_pos + sim_parent_rot * (pose.local_pos[i] * avg_scale);
            let target_rot_w = (sim_parent_rot * pose.local_rot[i]).normalize();

            // Update pure-animation feedforward velocity & acceleration even on inactive links.
            let dm = anim_mid_w[i] - self.prev_mid_w[i];
            self.prev_mid_w[i] = anim_mid_w[i];
            let is_hair_chain = extras.anisotropic_drag > 0.5;
            let snap_dist = if is_hair_chain { 0.085 } else { 0.35 };
            if snap_jump || !dm.is_finite() || dm.length_squared() > snap_dist * snap_dist {
                self.vel_mid_w[i] = Vec3::ZERO;
                self.acc_mid_w[i] = Vec3::ZERO;
            } else {
                let mut raw_v = (dm * inv_h).clamp_length_max(8.0);
                let prev_v = self.vel_mid_w[i];
                if is_hair_chain {
                    // Prevent 2-8 cm SL animation loop wrap seams from injecting 3 G whiplash kicks
                    // while letting real continuous head turns ramp up smoothly within ~25 ms.
                    raw_v = prev_v + (raw_v - prev_v).clamp_length_max(0.75);
                }
                let new_v = prev_v.lerp(raw_v, vel_alpha);
                self.vel_mid_w[i] = new_v;
                let max_raw_a = if is_hair_chain { 16.0 } else { 28.0 };
                let raw_a = ((new_v - prev_v) * inv_h).clamp_length_max(max_raw_a);
                self.acc_mid_w[i] = self.acc_mid_w[i].lerp(raw_a, acc_alpha);
            }

            if i >= active {
                self.theta[i] = Vec3::ZERO;
                self.ang_vel[i] = Vec3::ZERO;
                self.wrap_hint[i] = Vec3::ZERO;
                self.contact_blend[i] = 0.0;
                self.upstream_escape_w[i] = Vec3::ZERO;
                self.prev_contact_dth[i] = Vec3::ZERO;
                self.chatter_energy[i] = 0.0;
                self.cur_delta[i] = Quat::IDENTITY;
                self.tip_pos_w[i] = anim_tip_w[i];
                sim_parent_pos = pivot_w;
                sim_parent_rot = target_rot_w;
                parent_phys_accel_w = Vec3::ZERO;
                chain_ce = 0.0;
                continue;
            }

            let bone_vec_local = geom.link_vecs[i];
            let bone_len = (geom.link_lens[i] * avg_scale).max(0.02);
            let bone_dir_local = bone_vec_local.normalize_or(Vec3::NEG_X);
            let target_dir_w = (target_rot_w * bone_dir_local).normalize_or(Vec3::NEG_X);
            let target_tip_w = pivot_w + target_dir_w * bone_len;

            let t = tuning[i];
            let cb = self.contact_blend[i];
            let ce = self.chatter_energy[i].max(chain_ce * 0.93);
            let esc_w = self.upstream_escape_w[i];
            let esc_blend = (esc_w.length() / 4.5).clamp(0.0, 1.0);

            // Smoothly bounded non-inertial driving acceleration:
            //   1. `-acc_mid_w` from avatar movement, turns, jumps & playing Bento animations
            //   2. `extra_accel_w` from rhythmic femoral walking bob & contralateral hip sway
            //   3. `-parent_phys_accel_w * couple_gain` for traveling S-waves down the chain
            //   4. Gentle gravity drape + smooth root-only aerodynamic breeze
            //   5. Smooth `J^T F` backward escape force routing root joints out from tight seats/pinches!
            let inert_atten = 1.0 - 0.65 * ce;
            let a_inert_raw = (-(self.acc_mid_w[i] * t.drive_gain + parent_phys_accel_w * t.couple_gain) + extra_accel_w * t.drive_gain)
                * (amplitude * inert_atten);
            let a_inert_mag = a_inert_raw.length();
            let a_inert_w = if a_inert_mag > 1e-5 {
                a_inert_raw * ((t.max_accel * (a_inert_mag / t.max_accel).tanh()) / a_inert_mag)
            } else {
                Vec3::ZERO
            };
            // Gently suppress gravity on ears/tails while resting on a seat/surface so they drape
            // effortlessly, while keeping 80% gravity active on hair so head turns never freeze
            // locks sideways against the back or shoulders!
            let grav_contact_keep = if is_hair_chain {
                1.0 - 0.20 * cb
            } else {
                1.0 - 0.72 * cb.max(esc_blend)
            };
            let reaction = extras.gravity_support_w.get(i).copied().unwrap_or(Vec3::ZERO);
            let a_grav_w = (Vec3::NEG_Z + reaction) * (t.gravity * amplitude * grav_contact_keep);
            let a_wind_w = if extras.anisotropic_drag > 1e-4 {
                // Anisotropic hair aerodynamics: cross-strand airflow cushions fast head turns &
                // catches coastal/outdoor wind ~3.5x stronger than parallel axial flow!
                let cur_q_w = (target_rot_w * Quat::from_scaled_axis(self.theta[i]).normalize()).normalize();
                let cur_dir_w = (cur_q_w * bone_dir_local).normalize_or(target_dir_w);
                let v_link_w = (self.vel_mid_w[i] + target_rot_w * self.ang_vel[i].cross(bone_dir_local * (0.65 * bone_len)))
                    .clamp_length_max(MAX_WIND_SPEED);
                let v_rel_w = (extras.ambient_wind_w - v_link_w).clamp_length_max(MAX_WIND_SPEED);
                let v_par = cur_dir_w * v_rel_w.dot(cur_dir_w);
                let v_perp = v_rel_w - v_par;
                let speed = v_rel_w.length();
                let drag_c = t.wind_drag * amplitude * (0.32 + 0.09 * speed) * (1.0 - 0.55 * cb);
                let a_aniso = ((v_perp * 1.15 + v_par * 0.30) * drag_c).clamp_length_max(14.0);
                let a_iso = -v_air * (t.wind_drag * amplitude * (0.35 + 0.08 * v_air.length()) * (1.0 - 0.50 * cb));
                a_iso.lerp(a_aniso, extras.anisotropic_drag.clamp(0.0, 1.0))
            } else {
                -v_air * (t.wind_drag * amplitude * (0.35 + 0.08 * v_air.length()) * (1.0 - 0.50 * cb))
            };

            // Distributed upstream floor-sweep loft: when a very long tail dips toward the ground,
            // smoothly encourage upper/mid links to arc outward horizontally so the whole chain
            // sweeps gracefully along the floor instead of kinking sharply at one distal joint.
            let a_floor_loft_w = if deep_floor_deficit > 0.02
                && let Some(fz) = floor_z
            {
                let height_above = (target_tip_w.z - fz).max(0.0);
                let prox = (1.0 - height_above / 0.85).clamp(0.0, 1.0);
                let down_slope = (-target_dir_w.z).clamp(0.0, 1.0);
                let loft_mag = (deep_floor_deficit * 11.0).clamp(0.0, 7.0) * prox * (0.45 + 0.55 * down_slope);
                let out_horiz = Vec3::new(target_dir_w.x, target_dir_w.y, 0.0)
                    .try_normalize()
                    .unwrap_or_else(|| (skel_rot * Vec3::NEG_X).normalize_or(Vec3::NEG_X));
                (Vec3::Z * 0.78 + out_horiz * 0.62) * loft_mag
            } else {
                Vec3::ZERO
            };

            let a_total_w = a_inert_w + a_grav_w + a_wind_w + a_floor_loft_w + esc_w * amplitude;

            // Project linear acceleration into link `i`'s animated local frame and compute
            // exact right-hand-rule angular torque `bone_dir_local × a_local / eff_len`.
            let inv_target_rot = target_rot_w.inverse();
            let a_local = inv_target_rot * a_total_w;
            let eff_len = 0.13 * (bone_len / 0.13).clamp(0.55, 2.5).powf(0.30);
            let alpha_ext = bone_dir_local.cross(a_local) / eff_len;

            // Keep state strictly orthogonal to `bone_dir_local` (pure 2-DOF swing, zero twist drift).
            let mut th = self.theta[i];
            th -= bone_dir_local * th.dot(bone_dir_local);
            let mut w = self.ang_vel[i];
            w -= bone_dir_local * w.dot(bone_dir_local);

            // Progressive Fung hyperelastic stiffening ONLY in free air; smoothly relax toward
            // `1.0` during obstacle contact or seated root routing, and engage overdamped velvet
            // honey damping (`zeta -> 1.25`) if opposing pinch chatter is detected!
            let relax_state = cb.max(esc_blend);
            let base_max = (t.max_angle_rad * amplitude).max(1e-4);
            let ang_ratio = (th.length() / base_max).clamp(0.0, 2.5);
            let fung_mul = 1.0 + 3.0 * ang_ratio * ang_ratio;
            let stiff_mul = 1.0 + (fung_mul - 1.0) * (1.0 - relax_state);
            let omega_eff = t.omega * stiff_mul.sqrt();
            let contact_zeta_boost = if is_hair_chain { 0.12 } else { 0.24 };
            let zeta_eff = (t.zeta + contact_zeta_boost * relax_state + 0.60 * ce).clamp(0.35, 1.30);
            let k = omega_eff * omega_eff;
            let c = 2.0 * zeta_eff * omega_eff;

            // Cap spring restoring torque while uncurling from deep obstacle wraps so release is silky.
            // Keep hair restoring torque strong enough that head-turn deflections settle cleanly down.
            let fric_hold = 1.0 - 0.10 * extras.surface_friction.clamp(0.0, 1.0) * cb;
            let spring_restore = (-k * fric_hold * th).clamp_length_max(k * base_max * 1.45);

            // Unconditionally A-stable linearly-implicit symplectic Euler step in 2-DOF swing space!
            let denom = 1.0 + c * h + k * (h * h);
            let mut w_new = ((w + h * (spring_restore + alpha_ext)) / denom).clamp_length_max(MAX_ANG_VEL);
            w_new -= bone_dir_local * w_new.dot(bone_dir_local);
            let mut th_pred = th + w_new * h;
            th_pred -= bone_dir_local * th_pred.dot(bone_dir_local);

            let floor_loft_blend = if deep_floor_deficit > 0.02
                && let Some(fz) = floor_z
            {
                let h_above = (target_tip_w.z - fz).max(0.0);
                (1.0 - h_above / 0.85).clamp(0.0, 1.0) * (deep_floor_deficit / 0.25).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let relax_blend = cb.max(floor_loft_blend * 0.70).max(esc_blend * 0.90);
            let active_ceiling = base_max * 1.15 + (t.col_max_angle_rad - base_max * 1.15).max(0.0) * relax_blend;
            if th_pred.length_squared() > active_ceiling * active_ceiling {
                th_pred = th_pred.normalize_or_zero() * active_ceiling;
            }

            let q_pred_local = Quat::from_scaled_axis(th_pred).normalize();
            let dir_pred_w = (target_rot_w * (q_pred_local * bone_dir_local)).normalize_or(target_dir_w);
            let x_free = pivot_w + dir_pred_w * bone_len;
            let v_tip_pred_w = target_rot_w * w_new.cross(bone_dir_local * bone_len) + self.vel_mid_w[i];

            // Combine own sticky wrap memory with upstream chain wrap direction so the whole
            // tail curls coherently to the SAME side around a person, chair, or hip!
            let active_wrap_hint = if self.wrap_hint[i].length_squared() > 0.04 {
                (self.wrap_hint[i] * 0.72 + chain_wrap_hint * 0.28).normalize_or(default_wrap_side_w)
            } else if chain_wrap_hint.length_squared() > 0.04 {
                chain_wrap_hint
            } else {
                Vec3::ZERO
            };

            // Simultaneous order-invariant Jacobi potential-field collision with pinch nullspace escape!
            let hit = collide(
                i,
                pivot_w,
                x_free,
                target_tip_w,
                v_tip_pred_w,
                t.link_radius * avg_scale,
                bone_len,
                target_dir_w,
                active_wrap_hint,
            );

            let (th_final, mut w_final, in_contact) = if hit.pushed > 1e-5 {
                let col_dir_w = (hit.pos - pivot_w).normalize_or(target_dir_w);
                let col_dir_local = (inv_target_rot * col_dir_w).normalize_or(bone_dir_local);
                let q_col_local = Quat::from_rotation_arc(bone_dir_local, col_dir_local);
                let (c_axis, c_ang) = q_col_local.to_axis_angle();
                let mut th_c = if c_ang.is_finite() && c_ang > 1e-5 && c_axis.is_finite() {
                    c_axis.normalize_or_zero() * c_ang.min(t.col_max_angle_rad)
                } else {
                    Vec3::ZERO
                };
                th_c -= bone_dir_local * th_c.dot(bone_dir_local);

                // Lyapunov anti-spaz detector: catch opposing pinches or angular direction reversals
                // (normalized cosine check above 0.011 deg so the brake never blinds itself!).
                let d_th = th_c - th;
                let d_len = d_th.length();
                let prev_len = self.prev_contact_dth[i].length();
                let reversed = d_len > 2e-4 && prev_len > 2e-4 && d_th.dot(self.prev_contact_dth[i]) < -0.25 * d_len * prev_len;
                // A 90-degree chair seat+backrest corner has `pinch ≈ 0.29` and should glide
                // smoothly out via nullspace escape; only genuinely opposing crushes (> ~135 deg,
                // `pinch > 0.58`) or actual direction reversals engage the deep velvet brake!
                let raw_pinch_ce = if hit.pinch > 0.58 {
                    ((hit.pinch - 0.55) * 3.0).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let target_ce = if seated_factor > 0.25 {
                    raw_pinch_ce.min(0.45)
                } else {
                    raw_pinch_ce
                };
                if reversed {
                    self.chatter_energy[i] = (self.chatter_energy[i] + 0.35).min(1.0);
                } else if target_ce > self.chatter_energy[i] {
                    self.chatter_energy[i] += (target_ce - self.chatter_energy[i]) * chatter_rise;
                } else {
                    self.chatter_energy[i] += (target_ce - self.chatter_energy[i]) * chatter_decay;
                }
                let ce_now = self.chatter_energy[i].max(chain_ce * 0.93);

                // Slew-rate limit tightens smoothly (quadratic ease-out across the 34x range)
                // from `3.0 deg/step` down to `0.13 deg/step` under chatter/pinch!
                let base_slew = MAX_CONTACT_SLEW_RAD * (1.0 + (hit.pushed / 0.12).clamp(0.0, 0.45));
                let max_step = 0.0022 + (base_slew - 0.0022) * (1.0 - ce_now).powi(2);
                let mut th_slewed = if d_th.length_squared() > max_step * max_step {
                    th + d_th.normalize_or_zero() * max_step
                } else {
                    th_c
                };
                th_slewed -= bone_dir_local * th_slewed.dot(bone_dir_local);
                self.prev_contact_dth[i] = th_slewed - th;

                // Cancel ONLY inward penetration velocity against the contact normal and add
                // bounded moving-collider swipe torque — zero artificial `pen / h` bounce!
                let mut v_tip_l = w_new.cross(bone_dir_local * bone_len);
                if let Some(n_w) = hit.normal.try_normalize() {
                    let n_l = (inv_target_rot * n_w).normalize_or(Vec3::Z);
                    let vn_in = v_tip_l.dot(n_l);
                    if vn_in < 0.0 {
                        v_tip_l -= n_l * vn_in;
                    }
                    if extras.surface_friction > 1e-4 {
                        // Time-step-invariant Coulomb sliding friction on shoulders, clothing,
                        // and bedding: gently damps slide without freezing strands sideways!
                        let pressure = (hit.pushed / 0.015).clamp(0.15, 1.0);
                        let v_tang = v_tip_l - n_l * v_tip_l.dot(n_l);
                        let tang_speed = v_tang.length();
                        let stiction_boost = 1.0 + 0.30 * (1.0 - (tang_speed / 0.18).clamp(0.0, 1.0));
                        let mu = (1.0 - (-extras.surface_friction * pressure * stiction_boost * 14.0 * h).exp()).clamp(0.0, 0.24);
                        v_tip_l -= v_tang * mu;
                    }
                }
                v_tip_l += inv_target_rot * (hit.vel_kick * (1.0 - 0.88 * ce_now));
                let mut w_c = bone_dir_local.cross(v_tip_l) / bone_len;
                w_c -= bone_dir_local * w_c.dot(bone_dir_local);
                w_c = (w_c * hit.damp * (1.0 - 0.80 * ce_now)).clamp_length_max(MAX_ANG_VEL * 0.65);

                // Update sticky wrap side so the chain stays locked to this smooth arc until release!
                if let Some(wd) = hit.wrap_dir.try_normalize() {
                    let next_hint = if self.wrap_hint[i].length_squared() > 0.04 {
                        (self.wrap_hint[i] * 0.82 + wd * 0.18).normalize_or(wd)
                    } else {
                        wd
                    };
                    self.wrap_hint[i] = next_hint;
                    chain_wrap_hint = next_hint;
                }
                self.contact_blend[i] = self.contact_blend[i] + (1.0 - self.contact_blend[i]) * contact_rise;

                // Record smooth virtual escape force to propagate backward (`J^T F`) to upstream joints!
                let urgency = (hit.pushed / 0.032).clamp(0.0, 1.0) * (0.55 + 0.75 * hit.pinch);
                let hip_side = if self.wrap_hint[i].length_squared() > 0.04 {
                    self.wrap_hint[i].normalize()
                } else if chain_wrap_hint.length_squared() > 0.04 {
                    chain_wrap_hint.normalize()
                } else {
                    default_wrap_side_w
                };
                let seat_sweep = (hip_side * 0.82 + Vec3::Z * 0.36 + fwd_w * 0.28).normalize_or(hip_side);
                let contact_dir = hit
                    .wrap_dir
                    .try_normalize()
                    .or_else(|| hit.normal.try_normalize())
                    .unwrap_or(hip_side);
                let escape_dir = contact_dir.lerp(seat_sweep, seated_factor).normalize_or(seat_sweep);
                let escape_calm = if seated_factor > 0.25 { 1.0 } else { 1.0 - 0.65 * ce_now };
                if is_hair_chain {
                    // Hair drapes naturally onto shoulders, breasts, and pillows via direct geometric
                    // projection; never pump tail-style upward `+Z` root escape (`seat_sweep`), which
                    // caused resting ponytails on pillows to kick into the air every few seconds!
                    if hit.pinch > 0.35 {
                        let horiz_dir = Vec3::new(contact_dir.x, contact_dir.y, contact_dir.z.min(0.0))
                            .try_normalize()
                            .unwrap_or(default_wrap_side_w);
                        let pinch_urg = ((hit.pinch - 0.35) / 0.45).clamp(0.0, 1.0) * (hit.pushed / 0.030).clamp(0.0, 1.0);
                        link_escape_raw[i] = horiz_dir * (pinch_urg * 1.35 * (1.0 - 0.85 * ce_now));
                    }
                } else {
                    link_escape_raw[i] = escape_dir * (urgency * (3.2 + 5.8 * seated_factor) * escape_calm);
                }

                (th_slewed, w_c, true)
            } else {
                // Detect 2-substep contact<->free boundary micro-reversals while still near a collider!
                let d_free = th_pred - th;
                let df_len = d_free.length();
                let prev_len = self.prev_contact_dth[i].length();
                let boundary_rev = self.contact_blend[i] > 0.12
                    && df_len > 2e-4
                    && prev_len > 2e-4
                    && d_free.dot(self.prev_contact_dth[i]) < -0.25 * df_len * prev_len;
                if boundary_rev {
                    self.chatter_energy[i] = (self.chatter_energy[i] + 0.35).min(1.0);
                } else {
                    self.chatter_energy[i] *= 1.0 - chatter_decay;
                }
                let ce_free = self.chatter_energy[i].max(chain_ce * 0.93);
                let th_out = if ce_free > 0.25 {
                    let max_step = 0.0022 + (MAX_CONTACT_SLEW_RAD - 0.0022) * (1.0 - ce_free).powi(2);
                    if d_free.length_squared() > max_step * max_step {
                        th + d_free.normalize_or_zero() * max_step
                    } else {
                        th_pred
                    }
                } else {
                    th_pred
                };
                if self.contact_blend[i] > 0.08 {
                    self.prev_contact_dth[i] = th_out - th;
                } else {
                    self.prev_contact_dth[i] = Vec3::ZERO;
                }
                let active_wrap_decay = if is_hair_chain { (-h / 0.16).exp() } else { wrap_decay };
                self.contact_blend[i] *= 1.0 - contact_decay;
                self.wrap_hint[i] *= active_wrap_decay;
                if self.wrap_hint[i].length_squared() < 0.02 * 0.02 {
                    self.wrap_hint[i] = Vec3::ZERO;
                } else if chain_wrap_hint.length_squared() < 0.04 {
                    chain_wrap_hint = self.wrap_hint[i];
                }
                (th_out, w_new * (1.0 - 0.65 * ce_free), false)
            };

            // Exact analytical angular acceleration of link `i` for feedforward wave transfer to `i + 1`
            // (damped cleanly during obstacle contact & silenced during tight-pinch chatter).
            let ce_eff = self.chatter_energy[i].max(chain_ce * 0.93);
            chain_ce = ce_eff;
            let raw_alpha_local = ((w_final - w) * inv_h).clamp_length_max(40.0);
            let alpha_atten = if in_contact { 0.25 } else { 1.0 } * (1.0 - 0.90 * ce_eff);
            let alpha_local = raw_alpha_local * alpha_atten;
            let q_delta = Quat::from_scaled_axis(th_final).normalize();
            let q_delta = if q_delta.is_finite() { q_delta } else { Quat::IDENTITY };
            let final_rot_w = (target_rot_w * q_delta).normalize();
            let final_vec_w = final_rot_w * (bone_dir_local * bone_len);
            let alpha_w = target_rot_w * alpha_local;
            parent_phys_accel_w = (parent_phys_accel_w * 0.62 + alpha_w.cross(final_vec_w)).clamp_length_max(14.0);

            w_final -= bone_dir_local * w_final.dot(bone_dir_local);
            self.theta[i] = th_final;
            self.ang_vel[i] = w_final;
            self.cur_delta[i] = q_delta;
            self.tip_pos_w[i] = pivot_w + final_vec_w;

            sim_parent_pos = pivot_w;
            sim_parent_rot = final_rot_w;
        }

        // Backward transpose-Jacobian (`J^T F`) routing pass: propagate downstream pinch &
        // seated-contact escape pressure smoothly back up to root links (`mTail1`/`mTail2`,
        // `mFaceEar1`) so the whole chain sweeps cleanly out from under the butt around the hip!
        let mut back_accum = Vec3::ZERO;
        let mut back_ce = 0.0f32;
        for i in (0..active).rev() {
            let target_esc = back_accum.clamp_length_max(8.5);
            self.upstream_escape_w[i] = self.upstream_escape_w[i].lerp(target_esc, escape_alpha);
            if back_ce > self.chatter_energy[i] {
                self.chatter_energy[i] += (back_ce - self.chatter_energy[i]) * chatter_rise;
            }
            back_accum = (back_accum * 0.74 + link_escape_raw[i]).clamp_length_max(9.5);
            back_ce = self.chatter_energy[i].max(back_ce * 0.92);
        }
        // When seated and ANY distal link is compressed against a chair/ground/backrest, also
        // share the sticky escape wrap side directly onto `mTail1` so root & tip move in unison!
        if seated_factor > 0.25 && chain_wrap_hint.length_squared() > 0.04 && self.wrap_hint[0].length_squared() < 0.04 {
            self.wrap_hint[0] = chain_wrap_hint;
        }
    }

    pub(super) fn interpolated_deltas(&self, alpha: f32, strength: f32) -> [Quat; N] {
        let s = strength.clamp(0.0, 1.0);
        if !self.initialized || s <= 1e-4 {
            return [Quat::IDENTITY; N];
        }
        std::array::from_fn(|i| {
            let q = self.prev_delta[i].slerp(self.cur_delta[i], alpha).normalize();
            Quat::IDENTITY.slerp(q, s).normalize()
        })
    }
}

/// Per-avatar multi-bone chain physics state for Bento ears and Bento tail.
#[derive(Clone, Debug, Default)]
pub struct AppendagePhysics {
    ear_l: ChainState<2>,
    ear_r: ChainState<2>,
    tail: ChainState<6>,
    /// Smooth femoral gait tracker for rhythmic walking bob & subtle hip-sway waves.
    gait_init: bool,
    prev_thigh_fwd: [f32; 2],
    gait_sep_vel: f32,
    gait_bob_acc: f32,
    gait_sway_vel: f32,
}

impl AppendagePhysics {
    pub fn reset(&mut self) {
        self.ear_l.reset();
        self.ear_r.reset();
        self.tail.reset();
        self.gait_init = false;
        self.gait_sep_vel = 0.0;
        self.gait_bob_acc = 0.0;
        self.gait_sway_vel = 0.0;
    }

    pub fn sim_probes(&self) -> AppendageSimProbes {
        AppendageSimProbes {
            ear_l: self.ear_l.sim_tips(),
            ear_r: self.ear_r.sim_tips(),
            tail: self.tail.sim_tips(),
        }
    }

    /// Advance ear and tail multi-bone chains by one fixed `120 Hz` substep `h`.
    pub fn substep(&mut self, geom: &AppendageGeometry, pose: &AppendagePose, contacts: &AppendageContacts, h: f32) {
        // Compute smooth rhythmic femoral walking bob (2x step frequency vertical bounce) and
        // contralateral hip sway (1x stride frequency lateral wave) — strictly zero when still!
        let inv_h = 1.0 / h.max(1e-4);
        let gait_alpha = 1.0 - (-h / GAIT_FILTER_TAU).exp();
        if !self.gait_init {
            self.prev_thigh_fwd = pose.thigh_fwd;
            self.gait_sep_vel = 0.0;
            self.gait_bob_acc = 0.0;
            self.gait_sway_vel = 0.0;
            self.gait_init = true;
        } else {
            let prev_sep = (self.prev_thigh_fwd[0] - self.prev_thigh_fwd[1]).abs();
            let cur_sep = (pose.thigh_fwd[0] - pose.thigh_fwd[1]).abs();
            let raw_sep_vel = ((cur_sep - prev_sep) * inv_h).clamp(-6.0, 6.0);
            let old_sep_vel = self.gait_sep_vel;
            self.gait_sep_vel += (raw_sep_vel - old_sep_vel) * gait_alpha;
            // Inverted-pendulum vertical footstep bob peaks smoothly on each stride transition.
            let raw_bob = ((self.gait_sep_vel - old_sep_vel) * inv_h * 0.42).clamp(-6.0, 6.0);
            self.gait_bob_acc += (raw_bob - self.gait_bob_acc) * gait_alpha;

            let prev_diff = self.prev_thigh_fwd[0] - self.prev_thigh_fwd[1];
            let cur_diff = pose.thigh_fwd[0] - pose.thigh_fwd[1];
            let raw_sway = ((cur_diff - prev_diff) * inv_h).clamp(-6.0, 6.0);
            self.gait_sway_vel += (raw_sway - self.gait_sway_vel) * gait_alpha;
            self.prev_thigh_fwd = pose.thigh_fwd;
        }
        let lat_w = (pose.skel_rot * Vec3::Y).normalize_or(Vec3::Y);
        let ear_gait_w =
            Vec3::new(0.0, 0.0, (self.gait_bob_acc * 1.65).clamp(-6.0, 6.0)) + lat_w * (self.gait_sway_vel * 0.55).clamp(-2.0, 2.0);
        let tail_gait_w =
            Vec3::new(0.0, 0.0, (self.gait_bob_acc * 1.05).clamp(-3.8, 3.8)) + lat_w * (self.gait_sway_vel * 0.72).clamp(-2.4, 2.4);

        // 1. Left & Right Bento Ears (length-scaled from ~7 cm cat ears up to ~45 cm lop/bunny ears).
        let head_c = pose.head_center_w;
        let has_ear_head_cap = contacts
            .ear_capsules
            .iter()
            .any(|c| c.active && (c.flags & CAP_FLAG_SELF_HEAD) != 0);
        let back_w = (pose.skel_rot * Vec3::NEG_X).normalize_or(Vec3::NEG_X);
        for (ear_state, ear_geom, ear_pose, side_sign) in [
            (&mut self.ear_l, &geom.ear_l, &pose.ear_l, 1.0f32),
            (&mut self.ear_r, &geom.ear_r, &pose.ear_r, -1.0f32),
        ] {
            let amp = ear_length_activation(ear_geom.total_length);
            if ear_geom.active_links > 0 && amp > 1e-3 && (ear_geom.from_mesh_bounds || ear_geom.total_length > 0.085) && ear_pose.valid {
                let tuning = ear_tuning(ear_geom.total_length);
                let ear_default_side = (lat_w * side_sign * 0.82 + back_w * 0.57).normalize_or(lat_w * side_sign);
                ear_state.step(
                    ear_geom,
                    ear_pose,
                    pose.skel_pos,
                    pose.skel_rot,
                    pose.skel_scale,
                    &tuning,
                    amp,
                    ear_gait_w,
                    ear_default_side,
                    0.0,
                    None,
                    ChainStepExtras::default(),
                    |link_idx, pivot_w, x_pred, target_tip_w, tip_vel, link_r, bone_len, target_dir_w, wrap_hint| {
                        resolve_chain_collisions(
                            link_idx,
                            pivot_w,
                            x_pred,
                            target_tip_w,
                            tip_vel,
                            link_r,
                            bone_len,
                            target_dir_w,
                            wrap_hint,
                            ear_default_side,
                            &contacts.ear_surfaces,
                            &contacts.ear_capsules,
                            if has_ear_head_cap { None } else { head_c },
                            0.062,
                            None,
                            None,
                            None,
                            None,
                            SOFT_WRAP_MARGIN,
                        )
                    },
                    h,
                );
            } else {
                ear_state.reset();
            }
        }

        // 2. 6-Joint Bento Tail (`mTail1..mTail6`, length-scaled from bobtails to 2 m dragon tails).
        if geom.tail.active_links > 0 && geom.tail.total_length >= 0.04 && pose.tail.valid {
            let tuning = tail_tuning(geom.tail.total_length, geom.tail.active_links);
            let floor_z = pose.floor_z_world;
            let has_tail_caps = contacts.tail_capsules.iter().any(|c| c.active);
            let pelvis_fallback = (!has_tail_caps).then_some(pose.pelvis_w);
            let thigh_l_fallback = if has_tail_caps { None } else { pose.thigh_l_w };
            let thigh_r_fallback = if has_tail_caps { None } else { pose.thigh_r_w };
            // Smoothly detect seated / ground-sit posture from thigh flexion, low pelvis, or
            // a horizontal chair/bench surface right under the butt so the tail proactively
            // routes out around the hip instead of pinching between the butt and seat/backrest.
            let thigh_sit = smoothstep(0.32, 0.72, 0.5 * (pose.thigh_fwd[0] + pose.thigh_fwd[1]));
            let low_pelvis = floor_z.map_or(0.0, |fz| smoothstep(0.48, 0.25, pose.pelvis_w.z - fz));
            let seat_under = contacts.tail_surfaces.iter().any(|s| {
                s.active && s.normal.z > 0.60 && {
                    let dz = pose.pelvis_w.z - s.point.z;
                    (-0.10..=0.30).contains(&dz)
                }
            });
            let seated_factor = (thigh_sit * 0.80 + low_pelvis)
                .clamp(0.0, 1.0)
                .max(if seat_under { 0.90 } else { 0.0 });
            // Natural cat-tail curl preference when dead-center against an obstacle or seated:
            // sweep smoothly around the side of the hip & slightly onto the seat plane.
            let tail_default_side = if seated_factor > 0.25 {
                (lat_w * 0.88 - back_w * 0.25 + Vec3::Z * 0.35).normalize_or(lat_w)
            } else {
                (lat_w * 0.85 + back_w * 0.45 + Vec3::Z * 0.25).normalize_or(lat_w)
            };
            self.tail.step(
                &geom.tail,
                &pose.tail,
                pose.skel_pos,
                pose.skel_rot,
                pose.skel_scale,
                &tuning,
                1.0,
                tail_gait_w,
                tail_default_side,
                seated_factor,
                floor_z,
                ChainStepExtras::default(),
                |link_idx, pivot_w, x_pred, target_tip_w, tip_vel, link_r, bone_len, target_dir_w, wrap_hint| {
                    resolve_chain_collisions(
                        link_idx,
                        pivot_w,
                        x_pred,
                        target_tip_w,
                        tip_vel,
                        link_r,
                        bone_len,
                        target_dir_w,
                        wrap_hint,
                        tail_default_side,
                        &contacts.tail_surfaces,
                        &contacts.tail_capsules,
                        None,
                        0.0,
                        pelvis_fallback,
                        thigh_l_fallback,
                        thigh_r_fallback,
                        floor_z,
                        SOFT_WRAP_MARGIN,
                    )
                },
                h,
            );
        } else {
            self.tail.reset();
        }
    }

    /// Compose interpolated ear and tail chain physics rotations forward onto `palette`,
    /// preserving all playing animations, bone lengths, and joint scales.
    pub fn apply(&self, arig: &AppendageRig, geom: &AppendageGeometry, alpha: f32, ears: f32, tail: f32, palette: &mut [[[f32; 4]; 4]]) {
        if let (Some(parent), Some(joints)) = (arig.ear_parent, arig.ear_l)
            && ears > 1e-4
            && geom.ear_l.active_links > 0
            && self.ear_l.initialized
        {
            let deltas = self.ear_l.interpolated_deltas(alpha, ears);
            apply_chain_to_palette(parent, joints, &deltas, palette);
        }
        if let (Some(parent), Some(joints)) = (arig.ear_parent, arig.ear_r)
            && ears > 1e-4
            && geom.ear_r.active_links > 0
            && self.ear_r.initialized
        {
            let deltas = self.ear_r.interpolated_deltas(alpha, ears);
            apply_chain_to_palette(parent, joints, &deltas, palette);
        }
        if let Some(joints) = arig.tail
            && tail > 1e-4
            && geom.tail.active_links > 0
            && self.tail.initialized
        {
            let deltas = self.tail.interpolated_deltas(alpha, tail);
            apply_chain_to_palette(arig.tail_parent, joints, &deltas, palette);
        }
    }

    #[cfg(test)]
    pub fn tail_deltas(&self, alpha: f32) -> [Quat; 6] {
        self.tail.interpolated_deltas(alpha, 1.0)
    }

    #[cfg(test)]
    pub fn ear_l_deltas(&self, alpha: f32) -> [Quat; 2] {
        self.ear_l.interpolated_deltas(alpha, 1.0)
    }
}

/// Length-scaled biomechanical cantilever parameters for a 2-bone Bento ear chain.
fn ear_tuning(total_length_m: f32) -> [LinkTuning; 2] {
    let l = total_length_m.clamp(0.06, 0.60);
    let l_norm = ((l - 0.08) / 0.32).clamp(0.0, 1.0);
    // Playful, visibly bouncy cartilage-and-fur response: ~3.1 Hz for short cat ears, ~1.8 Hz for long bunny ears.
    let freq_base = 3.1 / (l / 0.10).clamp(0.75, 4.5).powf(0.45);
    let omega0 = TAU * freq_base;
    let omega1 = omega0 * (0.74 - 0.08 * l_norm);
    [
        LinkTuning {
            omega: omega0,
            zeta: 0.34 - 0.04 * l_norm,
            gravity: 0.10 + 0.32 * l_norm,
            wind_drag: 0.24 + 0.30 * l_norm,
            drive_gain: 0.88 + 0.45 * l_norm,
            max_accel: 9.5 + 4.5 * l_norm,
            couple_gain: 0.0,
            max_angle_rad: (13.5 + 13.5 * l_norm).to_radians(),
            col_max_angle_rad: 45.0_f32.to_radians(),
            link_radius: 0.018 + 0.006 * l_norm,
        },
        LinkTuning {
            omega: omega1,
            zeta: 0.26 - 0.04 * l_norm,
            gravity: 0.16 + 0.50 * l_norm,
            wind_drag: 0.34 + 0.42 * l_norm,
            drive_gain: 1.25 + 0.60 * l_norm,
            max_accel: 11.5 + 5.2 * l_norm,
            couple_gain: 0.72,
            max_angle_rad: (21.0 + 19.0 * l_norm).to_radians(),
            col_max_angle_rad: 55.0_f32.to_radians(),
            link_radius: 0.014 + 0.005 * l_norm,
        },
    ]
}

/// Length-scaled progressive muscular-root-to-supple-tip tuning for a 6-bone Bento tail chain.
fn tail_tuning(total_length_m: f32, active_links: usize) -> [LinkTuning; 6] {
    let l = total_length_m.clamp(0.10, 2.60);
    let l_norm = ((l - 0.18) / 1.15).clamp(0.0, 1.0);
    // Calm, organic sway frequency: ~2.6 Hz bobtail -> ~1.75 Hz fox tail -> ~1.30 Hz dragon tail.
    let freq_root = 2.6 / (l / 0.25).clamp(0.70, 7.5).powf(0.40);
    let denom = active_links.saturating_sub(1).max(1) as f32;

    std::array::from_fn(|i| {
        let s = (i as f32 / denom).clamp(0.0, 1.0);
        // Stiffness tapers smoothly from muscular root (1.12x) to supple trailing tip (0.68x)
        // with lively yet silky viscoelastic damping (0.40..0.56) so walking steps bob and ripple
        // organically down all 6 joints while obstacle wraps stay smooth (<= 48 deg per bone).
        let freq_i = freq_root * (1.12 - 0.44 * s.powf(0.85));
        let zeta_i = (0.56 - 0.14 * s) * (1.0 - 0.06 * l_norm);
        let gravity_i = (0.08 + 0.34 * l_norm) * (0.40 + 0.60 * s);
        let wind_i = (0.20 + 0.38 * l_norm) * (0.45 + 0.55 * s);
        let max_deg = (9.5 + 11.0 * s) * (0.75 + 0.35 * l_norm);
        LinkTuning {
            omega: TAU * freq_i,
            zeta: zeta_i.clamp(0.39, 0.58),
            gravity: gravity_i,
            wind_drag: wind_i,
            drive_gain: (0.46 + 0.48 * s) * (0.88 + 0.22 * l_norm),
            max_accel: (6.5 + 4.0 * s) * (0.90 + 0.20 * l_norm),
            couple_gain: if i == 0 { 0.0 } else { 0.44 + 0.20 * s },
            max_angle_rad: max_deg.to_radians(),
            col_max_angle_rad: (44.0 + 14.0 * s).to_radians(),
            link_radius: (0.030 - 0.011 * s) * (0.85 + 0.25 * l_norm),
        }
    })
}

/// Convert a raw contact normal `n` into a smooth wrapping arc direction when a bone
/// approaches a character, object, or floor head-on (`(-bone_dir).dot(n) > 0.12`),
/// so the chain curls smoothly around the obstacle instead of compressing into its pivot
/// or flipping left-right across dead center.
fn wrap_push_dir(
    n: Vec3,
    bone_dir: Vec3,
    wrap_hint: Vec3,
    fallback_side: Vec3,
    tip_vel: Vec3,
    rel_offset: Vec3,
    is_capsule: bool,
) -> (Vec3, Vec3) {
    let head_on = (-bone_dir).dot(n).clamp(0.0, 1.0);
    if head_on <= 0.12 {
        return (n, Vec3::ZERO);
    }
    let proj_t = |v: Vec3| -> Option<Vec3> {
        let t = v - n * v.dot(n);
        (t.length_squared() > 0.02 * 0.02).then(|| t.normalize())
    };
    let wrap_t = if !is_capsule && n.z > 0.65 {
        // Horizontal floor / ground: sweep cleanly outward horizontally along the bone's flow!
        let horiz = bone_dir - n * bone_dir.dot(n);
        if horiz.length_squared() > 0.04 {
            horiz.normalize()
        } else {
            proj_t(wrap_hint).or_else(|| proj_t(fallback_side)).unwrap_or(Vec3::NEG_X)
        }
    } else {
        // Vertical / oblique obstacle (character, wall, chair, sphere): coherent sticky side wrap!
        proj_t(wrap_hint)
            .or_else(|| {
                let bone_t = bone_dir - n * bone_dir.dot(n);
                let off_t = rel_offset - n * rel_offset.dot(n);
                let vel_t = tip_vel - n * tip_vel.dot(n);
                proj_t(bone_t * 1.4 + off_t * 2.5 + vel_t * 0.25)
            })
            .unwrap_or_else(|| {
                let side = n.cross(Vec3::Z);
                let s = if side.length_squared() > 0.04 {
                    let s_unit = side.normalize();
                    if s_unit.dot(fallback_side) < 0.0 { -s_unit } else { s_unit }
                } else {
                    fallback_side - n * fallback_side.dot(n)
                };
                (s + Vec3::Z * 0.18).normalize_or(Vec3::Y)
            })
    };
    let curl = smoothstep(0.12, 0.85, head_on);
    let push = (n * (1.0 - 0.34 * curl) + wrap_t * (0.85 * curl)).normalize_or(n);
    (push, wrap_t * curl)
}

/// Exact closest points between finite segments `p0..p1` (`u` in `[0,1]`) and `q0..q1` (`v` in `[0,1]`).
#[inline]
fn closest_points_segments(p0: Vec3, p1: Vec3, q0: Vec3, q1: Vec3) -> (f32, f32, Vec3, Vec3) {
    let d1 = p1 - p0;
    let d2 = q1 - q0;
    let r = p0 - q0;
    let a = d1.length_squared();
    let e = d2.length_squared();
    let f = d2.dot(r);
    let (u, v) = if a <= 1e-8 && e <= 1e-8 {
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
    (u, v, p0 + d1 * u, q0 + d2 * v)
}

/// Simultaneous order-invariant Jacobi potential-field collision solver for one chain link
/// `[pivot_w -> x_pred]` against solid world objects, terrain, self limbs/10 Bento fingers,
/// and peer avatars. Detects tight opposing pinches (`pinch = 1 - |ΣF| / Σ|F|`) and redirects
/// cancelled pinch energy smoothly along the open orthogonal nullspace escape direction!
#[allow(clippy::too_many_arguments)]
pub(super) fn resolve_chain_collisions(
    link_idx: usize,
    pivot_w: Vec3,
    x_pred: Vec3,
    target_tip_w: Vec3,
    tip_vel: Vec3,
    link_r: f32,
    bone_len: f32,
    target_dir_w: Vec3,
    wrap_hint: Vec3,
    fallback_side: Vec3,
    surfaces: &[AppendageSurface],
    capsules: &[AppendageCapsule],
    fallback_head: Option<Vec3>,
    fallback_head_r: f32,
    fallback_pelvis: Option<Vec3>,
    fallback_thigh_l: Option<[Vec3; 2]>,
    fallback_thigh_r: Option<[Vec3; 2]>,
    floor_z: Option<f32>,
    contact_margin: f32,
) -> CollisionHit {
    let margin_scale = contact_margin / SOFT_WRAP_MARGIN;
    let mut x = x_pred;
    let mut normal_acc = Vec3::ZERO;
    let mut wrap_acc = Vec3::ZERO;
    let mut vel_kick = Vec3::ZERO;
    let mut pushed = 0.0f32;
    let mut max_pinch = 0.0f32;
    let mut damp = 1.0f32;
    let anim_start = pivot_w.lerp(target_tip_w, 0.18);
    // Soft per-pass relaxation prevents 1-frame contact snapping while 3 passes achieve
    // ~88% clearance per 8.3 ms substep (99%+ within 16 ms).
    const RELAX: f32 = 0.50;

    for pass in 0..3 {
        // Order-invariant simultaneous Jacobi accumulation within each relaxation pass so
        // frame-to-frame contact ranking changes NEVER cause obstacle-order popping!
        let mut dx_net = Vec3::ZERO;
        let mut dx_abs = 0.0f32;
        let mut hit_count = 0u32;
        let mut floor_min_z: Option<f32> = None;
        let bone_dir = (x - pivot_w).normalize_or(target_dir_w);

        let mut add_push = |push_dir: Vec3, mag: f32, n: Vec3, wd: Vec3, col_damp: f32| {
            let v = push_dir * mag;
            dx_net += v;
            dx_abs += mag;
            hit_count += 1;
            normal_acc += n * mag;
            wrap_acc += wd * mag;
            pushed = pushed.max(mag);
            damp = damp.min(col_damp);
        };

        // A. Solid world objects (prims, meshes, spheres, walls, chairs, floors) & terrain.
        for s in surfaces {
            if !s.active {
                continue;
            }
            for (u, lev) in [(1.0f32, 1.0f32), (0.55f32, 1.30f32)] {
                let q = pivot_w.lerp(x, u);
                if s.shape_radius > 1e-4 {
                    let center = s.point - s.normal * s.shape_radius;
                    let diff = q - center;
                    let min_d = s.shape_radius + link_r;
                    let soft_d = min_d + contact_margin;
                    let d2 = diff.length_squared();
                    if d2 < soft_d * soft_d {
                        let d = d2.sqrt();
                        let n = if d > 1e-5 { diff / d } else { s.normal };
                        let (push_dir, wd) = wrap_push_dir(n, bone_dir, wrap_hint, fallback_side, tip_vel, q - center, false);
                        let eff_pen = if d < min_d {
                            (min_d - d) + 0.008 * margin_scale
                        } else {
                            let sp = ((soft_d - d) / contact_margin).clamp(0.0, 1.0);
                            0.012 * margin_scale * sp * sp * (3.0 - 2.0 * sp)
                        };
                        add_push(push_dir, eff_pen * lev, n, wd, if d < min_d { 0.84 } else { 0.94 });
                        if pass == 0 && d < min_d {
                            let vn = (s.velocity - tip_vel).dot(n);
                            if vn > 0.0 {
                                vel_kick += n * (vn * 0.35);
                            }
                        }
                    }
                } else {
                    let is_hair = contact_margin < 0.015;
                    if is_hair && u < 0.99 && (pivot_w - s.point).dot(s.normal) < -0.010 {
                        // When a bed pose buries the scalp root slightly inside a pillow, do not
                        // jackknife the 0.55 midpoint with 1.3x leverage against the buried root.
                        continue;
                    }
                    let delta = q - s.point;
                    let signed_d = delta.dot(s.normal);
                    let soft_r = link_r + contact_margin;
                    let max_catch_depth = if is_hair { 0.040 } else { 0.32 };
                    if signed_d < soft_r && signed_d > -(link_r + max_catch_depth) {
                        let tang_sq = (delta - s.normal * signed_d).length_squared();
                        let limit = if s.patch_extent.is_finite() {
                            s.patch_extent + link_r + if is_hair { 0.05 } else { 0.08 }
                        } else {
                            f32::INFINITY
                        };
                        if !limit.is_finite() || tang_sq <= limit * limit {
                            // On a flat surface, `s.point` is whichever probe found the plane first;
                            // using `q - s.point` on hair pushed upper links toward `+Z` above lower probes!
                            let rel_off = if is_hair { fallback_side * 0.12 } else { delta };
                            let (push_dir, wd) = wrap_push_dir(s.normal, bone_dir, wrap_hint, fallback_side, tip_vel, rel_off, false);
                            let raw_pen = if signed_d < link_r {
                                (link_r - signed_d) + 0.006 * margin_scale
                            } else {
                                let sp = ((soft_r - signed_d) / contact_margin).clamp(0.0, 1.0);
                                0.010 * margin_scale * sp * sp * (3.0 - 2.0 * sp)
                            };
                            let eff_pen = if is_hair { raw_pen.min(0.035) } else { raw_pen };
                            add_push(push_dir, eff_pen * lev, s.normal, wd, if signed_d < link_r { 0.84 } else { 0.94 });
                            if pass == 0 && signed_d < link_r {
                                let vn = (s.velocity - tip_vel).dot(s.normal);
                                if vn > 0.0 {
                                    vel_kick += s.normal * (vn * 0.35);
                                }
                            }
                        }
                    }
                }
            }
        }

        // B. Self & nearby peer avatar capsules (head, torso, arms, hands, 10 Bento fingers, legs).
        let seg_start = pivot_w.lerp(x, 0.18);
        for cap in capsules {
            if !cap.active {
                continue;
            }
            if link_idx == 0 && (cap.flags & CAP_FLAG_SKIP_LINK0) != 0 {
                continue;
            }
            let is_self_body = (cap.flags & CAP_FLAG_SELF_BODY) != 0;
            let eff_r = if (cap.flags & CAP_FLAG_SELF_HEAD) != 0 {
                cap.radius * if link_idx == 0 { 0.62 } else { 0.78 }
            } else {
                cap.radius
            };
            let mut min_d = eff_r + link_r;
            if is_self_body {
                let (_, _, anim_p, anim_c) = closest_points_segments(anim_start, target_tip_w, cap.a, cap.b);
                let d_anim = anim_p.distance(anim_c);
                min_d = min_d.min((d_anim - 0.005).max(0.0));
                if min_d <= 1e-4 {
                    continue;
                }
            }
            let soft_d = if is_self_body { min_d } else { min_d + contact_margin };
            let (u_seg, t_cap, cp_link, cp_cap) = closest_points_segments(seg_start, x, cap.a, cap.b);
            let diff = cp_link - cp_cap;
            let d2 = diff.length_squared();
            if d2 < soft_d * soft_d {
                let d = d2.sqrt();
                let n = if d > 1e-5 { diff / d } else { (x - pivot_w).normalize_or(Vec3::Z) };
                let (push_dir, wd) = wrap_push_dir(n, bone_dir, wrap_hint, fallback_side, tip_vel, x - cp_cap, true);
                let eff_pen = if d < min_d {
                    (min_d - d) + if is_self_body { 0.0 } else { 0.008 * margin_scale }
                } else {
                    let sp = ((soft_d - d) / contact_margin).clamp(0.0, 1.0);
                    0.012 * margin_scale * sp * sp * (3.0 - 2.0 * sp)
                };
                let u_bone = 0.18 + 0.82 * u_seg;
                let lev = (1.0 / u_bone.max(0.45)).min(1.40);
                add_push(push_dir, eff_pen * lev, n, wd, if d < min_d { 0.82 } else { 0.94 });
                if pass == 0 && !is_self_body && d < min_d {
                    let v_cap = cap.vel_a.lerp(cap.vel_b, t_cap);
                    let vn = (v_cap - tip_vel).dot(n);
                    if vn > 0.0 {
                        vel_kick += n * (vn * 0.40);
                    }
                }
            }
        }

        // C. Lightweight fallback clearances when full contact sets aren't supplied.
        if let Some(hc) = fallback_head {
            let r_safe = fallback_head_r.min((target_tip_w.distance(hc) - 0.005).max(0.0));
            if r_safe > 1e-4 {
                let (p1, d1) = push_outside_sphere(x, Some(hc), r_safe);
                if d1 < 1.0 {
                    let dp = p1 - x;
                    let pen = dp.length();
                    if pen > 1e-5 {
                        add_push(dp / pen, pen, dp / pen, Vec3::ZERO, d1);
                    }
                }
            }
        }
        if link_idx >= 1 {
            if let Some(pw) = fallback_pelvis {
                let r_safe = 0.105f32.min((target_tip_w.distance(pw) - 0.005).max(0.0));
                if r_safe > 1e-4 {
                    let (p1, d1) = push_outside_sphere(x, Some(pw), r_safe);
                    if d1 < 1.0 {
                        let dp = p1 - x;
                        let pen = dp.length();
                        if pen > 1e-5 {
                            add_push(dp / pen, pen, dp / pen, Vec3::ZERO, d1);
                        }
                    }
                }
            }
            if let Some([a, b]) = fallback_thigh_l {
                let (_, _, ap, ac) = closest_points_segments(anim_start, target_tip_w, a, b);
                let r_safe = 0.068f32.min((ap.distance(ac) - 0.005).max(0.0));
                if r_safe > 1e-4 {
                    let (p2, d2) = push_outside_capsule(x, a, b, r_safe);
                    if d2 < 1.0 {
                        let dp = p2 - x;
                        let pen = dp.length();
                        if pen > 1e-5 {
                            add_push(dp / pen, pen, dp / pen, Vec3::ZERO, d2);
                        }
                    }
                }
            }
            if let Some([a, b]) = fallback_thigh_r {
                let (_, _, ap, ac) = closest_points_segments(anim_start, target_tip_w, a, b);
                let r_safe = 0.068f32.min((ap.distance(ac) - 0.005).max(0.0));
                if r_safe > 1e-4 {
                    let (p3, d3) = push_outside_capsule(x, a, b, r_safe);
                    if d3 < 1.0 {
                        let dp = p3 - x;
                        let pen = dp.length();
                        if pen > 1e-5 {
                            add_push(dp / pen, pen, dp / pen, Vec3::ZERO, d3);
                        }
                    }
                }
            }
        }
        if let Some(fz) = floor_z {
            let min_z = fz + link_r.max(0.026 * margin_scale);
            let soft_z = min_z + contact_margin;
            if x.z < soft_z {
                let (push_dir, wd) = wrap_push_dir(Vec3::Z, bone_dir, wrap_hint, fallback_side, tip_vel, Vec3::ZERO, false);
                let eff_pen = if x.z < min_z {
                    floor_min_z = Some(min_z);
                    (min_z - x.z) + 0.005 * margin_scale
                } else {
                    let sp = ((soft_z - x.z) / contact_margin).clamp(0.0, 1.0);
                    0.010 * margin_scale * sp * sp * (3.0 - 2.0 * sp)
                };
                add_push(push_dir, eff_pen, Vec3::Z, wd, if x.z < min_z { 0.84 } else { 0.94 });
            }
        }

        if hit_count == 0 {
            break;
        }

        // Detect opposing pinch (`1 - |ΣF| / Σ|F|`): when opposing obstacles cancel out,
        // redirect the cancelled pinch energy smoothly along the open orthogonal escape path!
        let net_len = dx_net.length();
        let pinch = if dx_abs > 1e-4 && hit_count >= 2 {
            (1.0 - net_len / dx_abs).clamp(0.0, 1.0)
        } else {
            0.0
        };
        max_pinch = max_pinch.max(pinch);

        // Order-invariant Jacobi blend (prevents over-shooting when several faces overlap).
        let blend_div = 1.0 + 0.35 * (hit_count - 1) as f32;
        let mut step_dx = (dx_net / blend_div) * RELAX;
        if pinch > 0.20 {
            let esc = if wrap_hint.length_squared() > 0.04 {
                wrap_hint.normalize()
            } else {
                fallback_side.normalize_or(Vec3::Y)
            };
            let esc_mag = (dx_abs * pinch * 0.55).min(0.042) * RELAX;
            step_dx += esc * esc_mag;
            wrap_acc += esc * esc_mag;
        }
        x += step_dx;
        if let Some(min_z) = floor_min_z
            && x.z < min_z
        {
            x.z += (min_z - x.z) * RELAX;
        }
        x = pivot_w + (x - pivot_w).normalize_or(target_dir_w) * bone_len;
    }

    CollisionHit {
        pos: x,
        normal: normal_acc,
        wrap_dir: wrap_acc,
        vel_kick: vel_kick.clamp_length_max(2.5),
        pushed,
        pinch: max_pinch,
        damp,
    }
}

#[inline]
fn push_outside_sphere(p: Vec3, center: Option<Vec3>, radius: f32) -> (Vec3, f32) {
    let Some(c) = center else {
        return (p, 1.0);
    };
    let diff = p - c;
    let d2 = diff.length_squared();
    if d2 < radius * radius && d2 > 1e-8 {
        let d = d2.sqrt();
        (c + diff * (radius / d), 0.90)
    } else {
        (p, 1.0)
    }
}

#[inline]
fn push_outside_capsule(p: Vec3, a: Vec3, b: Vec3, radius: f32) -> (Vec3, f32) {
    let ab = b - a;
    let len2 = ab.length_squared();
    let t = if len2 > 1e-8 {
        ((p - a).dot(ab) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let closest = a + ab * t;
    let diff = p - closest;
    let d2 = diff.length_squared();
    if d2 < radius * radius && d2 > 1e-8 {
        let d = d2.sqrt();
        (closest + diff * (radius / d), 0.90)
    } else {
        (p, 1.0)
    }
}

/// Apply local physics swing deltas forward along `parent -> joints[0] -> ... -> joints[N-1]`
/// in skeleton-space `palette`, preserving exact animated offsets, rotations, and scales.
fn apply_chain_to_palette<const N: usize>(parent: usize, joints: [usize; N], deltas: &[Quat; N], palette: &mut [[[f32; 4]; 4]]) {
    if deltas.iter().all(|q| q.w.abs() > 0.9999995) {
        return;
    }
    let Some(pm) = palette.get(parent).map(Mat4::from_cols_array_2d) else {
        return;
    };
    let (_, pr, pt) = pm.to_scale_rotation_translation();
    if !(pt.is_finite() && pr.is_finite()) {
        return;
    }
    let parent_rot = pr.normalize();

    // First extract exact animated local SRTs before mutating any parent matrix.
    let mut anim_pos = [Vec3::ZERO; N];
    let mut anim_rot = [Quat::IDENTITY; N];
    let mut own_scale = [Vec3::ONE; N];
    let mut prev_pos = pt;
    let mut prev_rot = parent_rot;

    for (i, &j) in joints.iter().enumerate() {
        let Some(jm) = palette.get(j).map(Mat4::from_cols_array_2d) else {
            return;
        };
        let (s, r, t) = jm.to_scale_rotation_translation();
        if !(s.is_finite() && r.is_finite() && t.is_finite()) {
            return;
        }
        let r = r.normalize();
        let inv_prev = prev_rot.inverse();
        anim_pos[i] = inv_prev * (t - prev_pos);
        anim_rot[i] = (inv_prev * r).normalize();
        own_scale[i] = s;
        prev_pos = t;
        prev_rot = r;
    }

    // Rebuild forward from parent -> tip so every child rides rigidly on its parent's pivot.
    let mut cur_pos = pt;
    let mut cur_rot = parent_rot;
    for (i, &j) in joints.iter().enumerate() {
        cur_pos += cur_rot * anim_pos[i];
        cur_rot = (cur_rot * anim_rot[i] * deltas[i]).normalize();
        palette[j] = Mat4::from_scale_rotation_translation(own_scale[i], cur_rot, cur_pos).to_cols_array_2d();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use crate::scene::body_physics::{BodyPhysics, Mode, Params, PhysicsRig};
    use crate::scene::enhanced_physics::ExternalContacts;
    use std::f32::consts::FRAC_PI_2;
    use std::time::{Duration, Instant};

    fn default_base(rig: &Rig) -> SkeletonBase {
        SkeletonBase {
            local_pos: rig.local_pos.clone(),
            scale: rig.scale.clone(),
        }
    }

    fn skel_to_world_from_root(root: (Vec3, Quat), pelvis_default: Vec3) -> Mat4 {
        Mat4::from_rotation_translation(root.1, root.0) * Mat4::from_translation(-pelvis_default)
    }

    fn make_skin_and_bounds(rig: &Rig, base: &SkeletonBase, joints_extents: &[(&str, Vec3)]) -> (SkinInfo, Vec<JointBounds>) {
        let neutral = rig.world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale);
        let mut joint_names = Vec::new();
        let mut inverse_bind = Vec::new();
        let mut bounds = Vec::new();
        for (i, &(name, tip_local)) in joints_extents.iter().enumerate() {
            let j = *rig.names.get(name).expect(name);
            let m = neutral[j];
            joint_names.push(name.to_string());
            inverse_bind.push(m.inverse());
            let p0 = m.transform_point3(Vec3::ZERO);
            let p1 = m.transform_point3(tip_local);
            bounds.push(JointBounds {
                joint: i as u8,
                min: p0.min(p1) - Vec3::splat(0.004),
                max: p0.max(p1) + Vec3::splat(0.004),
            });
        }
        let skin = SkinInfo {
            joint_names,
            inverse_bind,
            ..Default::default()
        };
        (skin, bounds)
    }

    fn make_fox_tail(rig: &Rig, base: &SkeletonBase) -> (SkinInfo, Vec<JointBounds>) {
        make_skin_and_bounds(
            rig,
            base,
            &[
                ("mTail1", Vec3::new(-0.18, 0.0, 0.0)),
                ("mTail2", Vec3::new(-0.16, 0.0, 0.0)),
                ("mTail3", Vec3::new(-0.14, 0.0, 0.0)),
                ("mTail4", Vec3::new(-0.11, 0.0, 0.0)),
                ("mTail5", Vec3::new(-0.09, 0.0, 0.0)),
                ("mTail6", Vec3::new(-0.18, 0.0, 0.0)),
            ],
        )
    }

    #[test]
    fn mesh_length_measurement_gates_human_ears_and_scales_animal_ears_and_tails() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let arig = AppendageRig::new(rig).expect("Bento appendage rig");
        let base = default_base(rig);

        // 1. Human ear (~4 cm) rigged to mFaceEar1/2Left -> detected, but below human-ear gate -> inactive!
        let (human_skin, human_bounds) = make_skin_and_bounds(
            rig,
            &base,
            &[
                ("mFaceEar1Left", Vec3::new(-0.006, 0.006, 0.012)),
                ("mFaceEar2Left", Vec3::new(0.0, 0.0, 0.010)),
            ],
        );
        let human = AppendageGeometry::measure(&arig, rig, &base, std::iter::once((&human_skin, Some(human_bounds.as_slice()))));
        assert_eq!(human.ear_l.active_links, 2);
        assert!(
            human.ear_l.total_length < HUMAN_EAR_MIN_M,
            "human ear length={} should be < {HUMAN_EAR_MIN_M}",
            human.ear_l.total_length
        );
        assert!(!human.has_any(), "human ears <= 6.2 cm must stay completely rigid");

        // 2. Long bunny ear (~34 cm) -> full activation, tip length & direction measured from mesh bounds!
        let (bunny_skin, bunny_bounds) = make_skin_and_bounds(
            rig,
            &base,
            &[
                ("mFaceEar1Left", Vec3::new(0.0, 0.02, 0.10)),
                ("mFaceEar2Left", Vec3::new(0.0, 0.04, 0.28)),
            ],
        );
        let bunny = AppendageGeometry::measure(&arig, rig, &base, std::iter::once((&bunny_skin, Some(bunny_bounds.as_slice()))));
        assert!(bunny.has_any());
        assert!(
            bunny.ear_l.total_length > 0.30,
            "bunny ear measured length={}",
            bunny.ear_l.total_length
        );
        assert!(ear_length_activation(bunny.ear_l.total_length) > 0.99);

        // 3. 6-bone fox tail (~0.90 m) -> all 6 links active, total length measured from bounds!
        let (tail_skin, tail_bounds) = make_fox_tail(rig, &base);
        let tail = AppendageGeometry::measure(&arig, rig, &base, std::iter::once((&tail_skin, Some(tail_bounds.as_slice()))));
        assert!(tail.has_any());
        assert_eq!(tail.tail.active_links, 6);
        assert!(
            tail.tail.total_length > 0.85 && tail.tail.total_length < 1.10,
            "fox tail measured length={}",
            tail.tail.total_length
        );
    }

    #[test]
    fn tail_propagates_coupled_wave_and_blends_cleanly_with_wag_animation() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let arig = AppendageRig::new(rig).expect("appendage rig");
        let base = default_base(rig);
        let (tail_skin, tail_bounds) = make_fox_tail(rig, &base);
        let geom = AppendageGeometry::measure(&arig, rig, &base, std::iter::once((&tail_skin, Some(tail_bounds.as_slice()))));
        let tail_joints = arig.tail.expect("tail");
        let mut phys = AppendagePhysics::default();
        let contacts = AppendageContacts::default();
        let h = 1.0 / 120.0;

        let mut peak_base = 0.0f32;
        let mut peak_tip = 0.0f32;
        let mut last_pal = Vec::new();
        let mut anim_pal_ref = Vec::new();

        // Avatar turns smoothly right (`-Z` yaw) while a Bento wag animation plays on `mTail1..2`!
        for k in 0..180 {
            let t = k as f32 * h;
            let yaw = if t < 0.45 { -0.85 * smoothstep(0.0, 0.45, t) } else { -0.85 };
            let wag = 0.25 * (t * TAU * 1.8).sin();
            let mut rots = rig.local_rot.clone();
            rots[tail_joints[0]] = Quat::from_rotation_z(wag);
            rots[tail_joints[1]] = Quat::from_rotation_z(0.6 * wag);
            let pal: Vec<[[f32; 4]; 4]> = rig
                .world_with(&rots, Vec3::ZERO, &base.local_pos, &base.scale)
                .into_iter()
                .map(|m| m.to_cols_array_2d())
                .collect();
            let skel_to_world = skel_to_world_from_root((Vec3::new(0.0, 0.0, 1.05), Quat::from_rotation_z(yaw)), lib.pelvis);
            let pose = AppendagePose::from_palette(&arig, &geom, skel_to_world, &pal, Some(0.0), &AppendageContacts::default());
            phys.substep(&geom, &pose, &contacts, h);

            let deltas = phys.tail_deltas(1.0);
            peak_base = peak_base.max(deltas[0].to_axis_angle().1);
            peak_tip = peak_tip.max(deltas[5].to_axis_angle().1);
            if k == 48 {
                anim_pal_ref = pal.clone();
                let mut blended = pal;
                phys.apply(&arig, &geom, 1.0, 1.0, 1.0, &mut blended);
                last_pal = blended;
            }
        }

        // Tip must exhibit significantly larger coupled wave deflection than the muscular base!
        assert!(
            peak_base > 0.02 && peak_tip > peak_base * 1.4,
            "tail wave must amplify smoothly from base to tip: peak_base={peak_base:.3}, peak_tip={peak_tip:.3}"
        );

        // Exact bone lengths between all 6 tail pivots must remain strictly preserved (zero tearing)!
        for i in 0..5 {
            let p_a = Vec3::new(
                last_pal[tail_joints[i]][3][0],
                last_pal[tail_joints[i]][3][1],
                last_pal[tail_joints[i]][3][2],
            );
            let p_b = Vec3::new(
                last_pal[tail_joints[i + 1]][3][0],
                last_pal[tail_joints[i + 1]][3][1],
                last_pal[tail_joints[i + 1]][3][2],
            );
            let r_a = Vec3::new(
                anim_pal_ref[tail_joints[i]][3][0],
                anim_pal_ref[tail_joints[i]][3][1],
                anim_pal_ref[tail_joints[i]][3][2],
            );
            let r_b = Vec3::new(
                anim_pal_ref[tail_joints[i + 1]][3][0],
                anim_pal_ref[tail_joints[i + 1]][3][1],
                anim_pal_ref[tail_joints[i + 1]][3][2],
            );
            assert!(
                (p_a.distance(p_b) - r_a.distance(r_b)).abs() < 1e-4,
                "tail bone {i}->{next} length must stay strictly rigid",
                next = i + 1
            );
        }

        // At strength == 0.0, palette must remain 100% identical to original animation!
        let mut zero_pal = anim_pal_ref.clone();
        phys.apply(&arig, &geom, 1.0, 0.0, 0.0, &mut zero_pal);
        assert_eq!(zero_pal, anim_pal_ref);
    }

    #[test]
    fn stationary_wag_animation_propagates_coupled_follow_through_to_tip() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let arig = AppendageRig::new(rig).expect("appendage rig");
        let base = default_base(rig);
        let (tail_skin, tail_bounds) = make_fox_tail(rig, &base);
        let geom = AppendageGeometry::measure(&arig, rig, &base, std::iter::once((&tail_skin, Some(tail_bounds.as_slice()))));
        let tail_joints = arig.tail.expect("tail");
        let mut phys = AppendagePhysics::default();
        let contacts = AppendageContacts::default();
        let h = 1.0 / 120.0;
        let skel_to_world = skel_to_world_from_root((Vec3::new(0.0, 0.0, 1.05), Quat::IDENTITY), lib.pelvis);

        let mut peak_mid = 0.0f32;
        let mut peak_tip = 0.0f32;
        // Avatar stands completely still while a Bento wag drives ONLY mTail1..mTail2.
        for k in 0..160 {
            let t = k as f32 * h;
            let wag = 0.40 * (t * TAU * 2.2).sin();
            let mut rots = rig.local_rot.clone();
            rots[tail_joints[0]] = Quat::from_rotation_z(wag);
            rots[tail_joints[1]] = Quat::from_rotation_z(0.5 * wag);
            let pal: Vec<[[f32; 4]; 4]> = rig
                .world_with(&rots, Vec3::ZERO, &base.local_pos, &base.scale)
                .into_iter()
                .map(|m| m.to_cols_array_2d())
                .collect();
            let pose = AppendagePose::from_palette(&arig, &geom, skel_to_world, &pal, Some(0.0), &AppendageContacts::default());
            phys.substep(&geom, &pose, &contacts, h);
            let d = phys.tail_deltas(1.0);
            peak_mid = peak_mid.max(d[2].to_axis_angle().1);
            peak_tip = peak_tip.max(d[5].to_axis_angle().1);
        }
        assert!(
            peak_mid > 0.015 && peak_tip > peak_mid,
            "stationary Bento wag must induce coupled secondary follow-through down unkeyed distal joints: mid={peak_mid:.3}, tip={peak_tip:.3}"
        );
    }

    #[test]
    fn longer_ears_have_slower_heavier_sway_than_short_cat_ears() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let arig = AppendageRig::new(rig).expect("appendage rig");
        let base = default_base(rig);
        let contacts = AppendageContacts::default();

        let run_ear = |tip_z: f32| -> (f32, f32) {
            let (skin, bounds) = make_skin_and_bounds(
                rig,
                &base,
                &[
                    ("mFaceEar1Left", Vec3::new(0.0, 0.015, tip_z * 0.35)),
                    ("mFaceEar2Left", Vec3::new(0.0, 0.025, tip_z)),
                ],
            );
            let geom = AppendageGeometry::measure(&arig, rig, &base, std::iter::once((&skin, Some(bounds.as_slice()))));
            let mut phys = AppendagePhysics::default();
            let h = 1.0 / 120.0;
            let mut peak_base = 0.0f32;
            let mut peak_tip = 0.0f32;
            let head = arig.head.expect("head");
            for k in 0..140 {
                let t = k as f32 * h;
                let pitch = 0.35 * (t * TAU * 2.5).sin() * (-t * 2.0).exp();
                let dz = if t < 0.25 { 0.14 * (t / 0.25 * FRAC_PI_2 * 2.0).sin() } else { 0.0 };
                let mut rots = rig.local_rot.clone();
                rots[head] = Quat::from_rotation_y(pitch);
                let pal: Vec<[[f32; 4]; 4]> = rig
                    .world_with(&rots, Vec3::ZERO, &base.local_pos, &base.scale)
                    .into_iter()
                    .map(|m| m.to_cols_array_2d())
                    .collect();
                let skel_to_world = skel_to_world_from_root((Vec3::new(0.0, 0.0, 1.05 + dz), Quat::IDENTITY), lib.pelvis);
                let pose = AppendagePose::from_palette(&arig, &geom, skel_to_world, &pal, Some(0.0), &AppendageContacts::default());
                phys.substep(&geom, &pose, &contacts, h);
                let d = phys.ear_l_deltas(1.0);
                peak_base = peak_base.max(d[0].to_axis_angle().1);
                peak_tip = peak_tip.max(d[1].to_axis_angle().1);
            }
            (peak_base, peak_tip)
        };

        let (cat_base, cat_tip) = run_ear(0.085); // ~11 cm cat ear
        let (bunny_base, bunny_tip) = run_ear(0.32); // ~35 cm bunny ear
        assert!(cat_tip > 0.015, "cat ear tip visibly bounces: {cat_tip}");
        assert!(
            bunny_base > cat_base && bunny_tip > cat_tip * 1.4,
            "long bunny ears swing deeper than short cat ears: cat=({cat_base:.3}, {cat_tip:.3}), bunny=({bunny_base:.3}, {bunny_tip:.3})"
        );
    }

    #[test]
    fn world_objects_and_moving_fingers_physically_deflect_ears_and_tail() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let arig = AppendageRig::new(rig).expect("appendage rig");
        let base = default_base(rig);

        let (tail_skin, tail_bounds) = make_fox_tail(rig, &base);
        let (ear_skin, ear_bounds) = make_skin_and_bounds(
            rig,
            &base,
            &[
                ("mFaceEar1Left", Vec3::new(0.0, 0.02, 0.10)),
                ("mFaceEar2Left", Vec3::new(0.0, 0.04, 0.28)),
            ],
        );
        let geom = AppendageGeometry::measure(
            &arig,
            rig,
            &base,
            [(&tail_skin, Some(tail_bounds.as_slice())), (&ear_skin, Some(ear_bounds.as_slice()))].into_iter(),
        );
        let tail_joints = arig.tail.expect("tail");
        let ear_joints = arig.ear_l.expect("ear_l");
        let pal_base: Vec<[[f32; 4]; 4]> = rig
            .world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect();
        let skel_to_world = skel_to_world_from_root((Vec3::new(0.0, 0.0, 1.05), Quat::IDENTITY), lib.pelvis);
        let pose = AppendagePose::from_palette(&arig, &geom, skel_to_world, &pal_base, Some(0.0), &AppendageContacts::default());

        // 1. Place a solid vertical wall right behind mTail2 (blocking -X) AND a finger swiping +Y across the bunny ear!
        let mtail3_w = skel_to_world.transform_point3(Vec3::new(
            pal_base[tail_joints[2]][3][0],
            pal_base[tail_joints[2]][3][1],
            pal_base[tail_joints[2]][3][2],
        ));
        let ear2_pivot_w = skel_to_world.transform_point3(Vec3::new(
            pal_base[ear_joints[1]][3][0],
            pal_base[ear_joints[1]][3][1],
            pal_base[ear_joints[1]][3][2],
        ));
        let ear2_mid_w = ear2_pivot_w + Vec3::new(0.0, 0.02, 0.14);

        let mut contacts = AppendageContacts::default();
        // Solid wall at x = mtail3_w.x + 0.06 pushing tail forward (+X) & slightly upward!
        contacts.tail_surfaces[0] = AppendageSurface {
            point: Vec3::new(mtail3_w.x + 0.06, mtail3_w.y, mtail3_w.z),
            normal: Vec3::new(0.92, 0.0, 0.39).normalize(),
            velocity: Vec3::ZERO,
            shape_radius: 0.0,
            patch_extent: 2.0,
            active: true,
        };
        // Bento finger capsule swiping sideways (+Y) right across the bunny ear shaft!
        contacts.ear_capsules[0] = AppendageCapsule {
            a: ear2_mid_w + Vec3::new(-0.04, -0.02, 0.0),
            b: ear2_mid_w + Vec3::new(0.04, -0.02, 0.0),
            vel_a: Vec3::new(0.0, 1.8, 0.0),
            vel_b: Vec3::new(0.0, 1.8, 0.0),
            radius: 0.014,
            flags: 0,
            active: true,
        };

        let mut phys = AppendagePhysics::default();
        let h = 1.0 / 120.0;
        for _ in 0..45 {
            phys.substep(&geom, &pose, &contacts, h);
        }

        let mut pal = pal_base.clone();
        phys.apply(&arig, &geom, 1.0, 1.0, 1.0, &mut pal);

        // Verify tail tip was pushed clearly in front of the wall (+X / +Z) and did not stay buried!
        let tip_after_w =
            skel_to_world.transform_point3(Mat4::from_cols_array_2d(&pal[tail_joints[5]]).transform_point3(geom.tail.link_vecs[5]));
        let tip_before_w =
            skel_to_world.transform_point3(Mat4::from_cols_array_2d(&pal_base[tail_joints[5]]).transform_point3(geom.tail.link_vecs[5]));
        assert!(
            tip_after_w.x > tip_before_w.x + 0.08 && tip_after_w.z > tip_before_w.z + 0.05,
            "solid wall must physically push the multi-bone tail forward & up: before={tip_before_w:?}, after={tip_after_w:?}"
        );

        // Verify the Bento finger swiping the bunny ear visibly deflected the ear in +Y!
        let ear_tip_before =
            skel_to_world.transform_point3(Mat4::from_cols_array_2d(&pal_base[ear_joints[1]]).transform_point3(geom.ear_l.link_vecs[1]));
        let ear_tip_after =
            skel_to_world.transform_point3(Mat4::from_cols_array_2d(&pal[ear_joints[1]]).transform_point3(geom.ear_l.link_vecs[1]));
        assert!(
            ear_tip_after.y > ear_tip_before.y + 0.020,
            "swiping finger capsule must deflect bunny ear in +Y: before={ear_tip_before:?}, after={ear_tip_after:?}"
        );
    }

    #[test]
    fn long_drooping_tail_respects_floor_clearance_and_appendages_only_works_without_physics_wearable() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let physics_rig = PhysicsRig::new(&lib.shape_params, rig).expect("physics rig");
        let arig = physics_rig.enhanced().and_then(|e| e.appendages).expect("appendage rig");
        let base = default_base(rig);

        // Long 1.3 m drooping tail curving smoothly downward toward the floor.
        let (tail_skin, tail_bounds) = make_skin_and_bounds(
            rig,
            &base,
            &[
                ("mTail1", Vec3::new(-0.20, 0.0, 0.0)),
                ("mTail2", Vec3::new(-0.20, 0.0, 0.0)),
                ("mTail3", Vec3::new(-0.20, 0.0, 0.0)),
                ("mTail4", Vec3::new(-0.20, 0.0, 0.0)),
                ("mTail5", Vec3::new(-0.20, 0.0, 0.0)),
                ("mTail6", Vec3::new(-0.24, 0.0, -0.04)),
            ],
        );
        let geom = AppendageGeometry::measure(&arig, rig, &base, std::iter::once((&tail_skin, Some(tail_bounds.as_slice()))));
        let tail_joints = arig.tail.expect("tail");
        let params = Params::appendages_only(true); // Male avatar with NO WT_PHYSICS wearable!
        let t0 = Instant::now();
        let mut body = BodyPhysics::new(t0);
        let contacts = AppendageContacts::default();

        // Curve mTail1..mTail3 smoothly downward (-Y pitch tilts -X backward tail down toward -Z)
        // so distal links dip deep below floor_z = 0.65 without clearance.
        let mut rots = rig.local_rot.clone();
        rots[tail_joints[0]] = Quat::from_rotation_y(-0.58);
        rots[tail_joints[1]] = Quat::from_rotation_y(-0.25);
        rots[tail_joints[2]] = Quat::from_rotation_y(-0.18);
        let pal_base: Vec<[[f32; 4]; 4]> = rig
            .world_with(&rots, Vec3::ZERO, &base.local_pos, &base.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect();
        let root = (Vec3::new(0.0, 0.0, 1.05), Quat::IDENTITY);
        let skel_to_world = skel_to_world_from_root(root, lib.pelvis);

        for step in 0..40u64 {
            let now = t0 + Duration::from_millis(step * 16);
            body.update_frame_with_appendages(
                Mode::Enhanced,
                1.0,
                &physics_rig,
                rig,
                &base,
                &params,
                now,
                root,
                skel_to_world,
                &pal_base,
                ExternalContacts::default(),
                &geom,
                &contacts,
                &crate::scene::hair_physics::HairGeometry::default(),
                &crate::scene::hair_physics::HairContacts::default(),
                Some(0.65),
                Vec3::ZERO,
            );
        }

        // Body soft-tissue offsets must remain completely empty for `appendages_only`.
        let mut offsets = Vec::new();
        body.offsets(&physics_rig, &params, &mut offsets);
        assert!(offsets.is_empty(), "appendages_only must not emit body soft-tissue offsets");

        // Tail tip must be lifted cleanly toward/above the floor clearance plane!
        let mut pal = pal_base.clone();
        body.apply_appendages(&physics_rig, &geom, &mut pal);
        let tip_before =
            skel_to_world.transform_point3(Mat4::from_cols_array_2d(&pal_base[tail_joints[5]]).transform_point3(geom.tail.link_vecs[5]));
        let tip_after =
            skel_to_world.transform_point3(Mat4::from_cols_array_2d(&pal[tail_joints[5]]).transform_point3(geom.tail.link_vecs[5]));
        assert!(
            tip_before.z < 0.55 && tip_after.z > tip_before.z + 0.08 && tip_after.z > 0.62,
            "drooping tail must lift for floor clearance: before_z={:.3}, after_z={:.3}",
            tip_before.z,
            tip_after.z
        );
    }

    #[test]
    fn anti_jitter_and_smooth_response_under_noisy_movement_and_self_body_contact() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let arig = AppendageRig::new(rig).expect("appendage rig");
        let base = default_base(rig);

        let (tail_skin, tail_bounds) = make_fox_tail(rig, &base);
        let (ear_skin, ear_bounds) = make_skin_and_bounds(
            rig,
            &base,
            &[
                ("mFaceEar1Left", Vec3::new(0.0, 0.02, 0.10)),
                ("mFaceEar2Left", Vec3::new(0.0, 0.04, 0.28)),
            ],
        );
        let geom = AppendageGeometry::measure(
            &arig,
            rig,
            &base,
            [(&tail_skin, Some(tail_bounds.as_slice())), (&ear_skin, Some(ear_bounds.as_slice()))].into_iter(),
        );
        let pal_base: Vec<[[f32; 4]; 4]> = rig
            .world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect();
        let h = 1.0 / 120.0;

        // 1. Standing still with overlapping self-head and self-torso capsules must be 100% chatter-free!
        let skel_still = skel_to_world_from_root((Vec3::new(0.0, 0.0, 1.05), Quat::IDENTITY), lib.pelvis);
        let pose_still = AppendagePose::from_palette(&arig, &geom, skel_still, &pal_base, Some(0.0), &AppendageContacts::default());
        let head_c = pose_still.head_center_w.expect("head");
        let mut self_contacts = AppendageContacts::default();
        self_contacts.ear_capsules[0] = AppendageCapsule {
            a: head_c - Vec3::Z * 0.03,
            b: head_c + Vec3::Z * 0.05,
            vel_a: Vec3::ZERO,
            vel_b: Vec3::ZERO,
            radius: 0.095, // Deliberately large skull capsule overlapping the ear roots!
            flags: CAP_FLAG_SELF_HEAD | CAP_FLAG_SELF_BODY,
            active: true,
        };
        self_contacts.tail_capsules[0] = AppendageCapsule {
            a: pose_still.pelvis_w,
            b: pose_still.pelvis_w + Vec3::Z * 0.35,
            vel_a: Vec3::ZERO,
            vel_b: Vec3::ZERO,
            radius: 0.12,
            flags: CAP_FLAG_SKIP_LINK0 | CAP_FLAG_SELF_BODY,
            active: true,
        };
        let mut phys_still = AppendagePhysics::default();
        let mut prev_ear = Quat::IDENTITY;
        let mut prev_tail = Quat::IDENTITY;
        let mut max_still_ear_step_deg = 0.0f32;
        let mut max_still_tail_step_deg = 0.0f32;
        for k in 0..180 {
            phys_still.substep(&geom, &pose_still, &self_contacts, h);
            let e = phys_still.ear_l_deltas(1.0)[1];
            let tl = phys_still.tail_deltas(1.0)[5];
            if k > 80 {
                max_still_ear_step_deg = max_still_ear_step_deg.max(prev_ear.angle_between(e).to_degrees());
                max_still_tail_step_deg = max_still_tail_step_deg.max(prev_tail.angle_between(tl).to_degrees());
            }
            prev_ear = e;
            prev_tail = tl;
        }
        assert!(
            max_still_ear_step_deg < 0.08 && max_still_tail_step_deg < 0.08,
            "standing still near self skull/torso must have zero collision chatter: ear={max_still_ear_step_deg:.3} deg, tail={max_still_tail_step_deg:.3} deg"
        );

        // 2. Noisy SL-like 45 Hz stepped walking + quick yaw turn + hard stop must stay smooth and settle rapidly!
        let mut phys_move = AppendagePhysics::default();
        let empty_contacts = AppendageContacts::default();
        let mut prev_e = Quat::IDENTITY;
        let mut prev_t = Quat::IDENTITY;
        let mut max_step_ear_deg = 0.0f32;
        let mut max_step_tail_deg = 0.0f32;
        let mut peak_tail_deg = 0.0f32;
        let mut end_tail_step_deg = 0.0f32;
        for k in 0..300 {
            // Quantize root motion to 40 Hz packets (every 3 substeps) with a brisk start/turn/stop!
            let pkt = (k / 3) * 3;
            let t = pkt as f32 * h;
            let x = if t < 0.6 { 3.2 * t } else { 3.2 * 0.6 };
            let yaw = if t < 0.6 { 1.4 * smoothstep(0.0, 0.6, t) } else { 1.4 };
            // Add realistic 4 mm SL UDP micro-jitter during motion.
            let jitter = if t < 0.6 {
                Vec3::new(
                    0.004 * (k as f32 * 1.7).sin(),
                    0.004 * (k as f32 * 2.3).cos(),
                    0.003 * (k as f32 * 3.1).sin(),
                )
            } else {
                Vec3::ZERO
            };
            let skel_m = skel_to_world_from_root((Vec3::new(x, 0.0, 1.05) + jitter, Quat::from_rotation_z(yaw)), lib.pelvis);
            let pose_m = AppendagePose::from_palette(&arig, &geom, skel_m, &pal_base, Some(0.0), &AppendageContacts::default());
            phys_move.substep(&geom, &pose_m, &empty_contacts, h);

            let e = phys_move.ear_l_deltas(1.0)[1];
            let tl = phys_move.tail_deltas(1.0)[5];
            let step_e = prev_e.angle_between(e).to_degrees();
            let step_t = prev_t.angle_between(tl).to_degrees();
            if k > 2 {
                max_step_ear_deg = max_step_ear_deg.max(step_e);
                max_step_tail_deg = max_step_tail_deg.max(step_t);
            }
            peak_tail_deg = peak_tail_deg.max(tl.to_axis_angle().1.to_degrees());
            if k > 240 {
                end_tail_step_deg = end_tail_step_deg.max(step_t);
            }
            prev_e = e;
            prev_t = tl;
        }
        assert!(
            peak_tail_deg > 1.5 && peak_tail_deg < 24.0,
            "tail should sway visibly yet stay controlled during brisk run/turn: peak={peak_tail_deg:.2} deg"
        );
        assert!(
            max_step_ear_deg < 2.2 && max_step_tail_deg < 2.2,
            "step-to-step angular rate must remain silky smooth even with 40 Hz packet jitter: ear={max_step_ear_deg:.2}, tail={max_step_tail_deg:.2} deg/step"
        );
        assert!(
            end_tail_step_deg < 0.12,
            "tail must settle smoothly after stopping without prolonged ringing: end_step={end_tail_step_deg:.3} deg/step"
        );
    }

    #[test]
    fn direct_head_on_blockage_wraps_tail_smoothly_like_a_cat_and_uncurls_without_snapping() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let arig = AppendageRig::new(rig).expect("appendage rig");
        let base = default_base(rig);

        // Long 1.35 m cat/fox tail pointing straight backward (-X).
        let (tail_skin, tail_bounds) = make_skin_and_bounds(
            rig,
            &base,
            &[
                ("mTail1", Vec3::new(-0.22, 0.0, 0.0)),
                ("mTail2", Vec3::new(-0.22, 0.0, 0.0)),
                ("mTail3", Vec3::new(-0.22, 0.0, 0.0)),
                ("mTail4", Vec3::new(-0.22, 0.0, 0.0)),
                ("mTail5", Vec3::new(-0.22, 0.0, 0.0)),
                ("mTail6", Vec3::new(-0.25, 0.0, 0.0)),
            ],
        );
        let geom = AppendageGeometry::measure(&arig, rig, &base, std::iter::once((&tail_skin, Some(tail_bounds.as_slice()))));
        let tail_joints = arig.tail.expect("tail");
        let pal_base: Vec<[[f32; 4]; 4]> = rig
            .world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect();
        let skel_to_world = skel_to_world_from_root((Vec3::new(0.0, 0.0, 1.05), Quat::IDENTITY), lib.pelvis);
        let pose = AppendagePose::from_palette(&arig, &geom, skel_to_world, &pal_base, Some(0.0), &AppendageContacts::default());
        let mtail3_w = skel_to_world.transform_point3(Vec3::new(
            pal_base[tail_joints[2]][3][0],
            pal_base[tail_joints[2]][3][1],
            pal_base[tail_joints[2]][3][2],
        ));

        let mut phys = AppendagePhysics::default();
        let h = 1.0 / 120.0;
        let mut prev_deltas = [Quat::IDENTITY; 6];
        let mut max_step_deg = 0.0f32;
        let mut max_joint_deg = 0.0f32;
        let mut tip_y_while_wrapped = 0.0f32;
        let mut sign_flips = 0usize;
        let mut prev_y_sign = 0.0f32;

        // Phase 1 (0..120): Another character's vertical torso/leg capsule walks directly head-on into the tail!
        // Phase 2 (120..220): Character slides off to the side and clears the tail -> smooth uncurl!
        for k in 0..220 {
            let mut contacts = AppendageContacts::default();
            if k < 120 {
                // Dead-center (y = 0.0) vertical character capsule sliding forward into the tail!
                let approach_x = mtail3_w.x - 0.35 + (k as f32 / 120.0) * 0.42;
                contacts.tail_capsules[0] = AppendageCapsule {
                    a: Vec3::new(approach_x, 0.0, 0.35),
                    b: Vec3::new(approach_x, 0.0, 1.55),
                    vel_a: Vec3::new(0.4, 0.0, 0.0),
                    vel_b: Vec3::new(0.4, 0.0, 0.0),
                    radius: 0.12,
                    flags: 0,
                    active: true,
                };
            }
            phys.substep(&geom, &pose, &contacts, h);
            let deltas = phys.tail_deltas(1.0);
            for i in 0..6 {
                let ang = deltas[i].to_axis_angle().1.to_degrees();
                max_joint_deg = max_joint_deg.max(ang);
                if k > 1 {
                    max_step_deg = max_step_deg.max(prev_deltas[i].angle_between(deltas[i]).to_degrees());
                }
            }
            prev_deltas = deltas;

            if (40..120).contains(&k) {
                let mut pal = pal_base.clone();
                phys.apply(&arig, &geom, 1.0, 1.0, 1.0, &mut pal);
                let tip_w =
                    skel_to_world.transform_point3(Mat4::from_cols_array_2d(&pal[tail_joints[5]]).transform_point3(geom.tail.link_vecs[5]));
                if tip_w.y.abs() > 0.04 {
                    let sgn = tip_w.y.signum();
                    if prev_y_sign != 0.0 && sgn != prev_y_sign {
                        sign_flips += 1;
                    }
                    prev_y_sign = sgn;
                    tip_y_while_wrapped = tip_y_while_wrapped.max(tip_w.y.abs());
                }
            }
        }

        assert!(
            tip_y_while_wrapped > 0.14,
            "head-on character blockage must smoothly curl tail sideways around the character: max_y={tip_y_while_wrapped:.3} m"
        );
        assert_eq!(
            sign_flips, 0,
            "head-on tail wrap must stay coherently on one side without left/right flipping"
        );
        assert!(
            max_joint_deg <= 60.0,
            "no individual tail joint should kink sharply past 60 deg: max_joint={max_joint_deg:.1} deg"
        );
        assert!(
            max_step_deg < 6.0,
            "contact entry, wrap, and release must stay smooth without catapult snaps: max_step={max_step_deg:.2} deg/step"
        );
    }

    #[test]
    fn walking_stride_drives_rhythmic_bob_and_traveling_wave_down_tail_and_ears() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let arig = AppendageRig::new(rig).expect("appendage rig");
        let base = default_base(rig);

        let (tail_skin, tail_bounds) = make_fox_tail(rig, &base);
        let (ear_skin, ear_bounds) = make_skin_and_bounds(
            rig,
            &base,
            &[
                ("mFaceEar1Left", Vec3::new(0.0, 0.02, 0.10)),
                ("mFaceEar2Left", Vec3::new(0.0, 0.04, 0.26)),
            ],
        );
        let geom = AppendageGeometry::measure(
            &arig,
            rig,
            &base,
            [(&tail_skin, Some(tail_bounds.as_slice())), (&ear_skin, Some(ear_bounds.as_slice()))].into_iter(),
        );
        let hip_l = arig.hip_l.expect("hip_l");
        let hip_r = arig.hip_r.expect("hip_r");
        let mut phys = AppendagePhysics::default();
        let contacts = AppendageContacts::default();
        let h = 1.0 / 120.0;

        let mut peak_ear_tip_deg = 0.0f32;
        let mut peak_tail_base_deg = 0.0f32;
        let mut peak_tail_tip_deg = 0.0f32;
        let mut max_step_deg = 0.0f32;
        let mut prev_tail_tip = Quat::IDENTITY;

        // Flat constant-velocity SL walk (3.0 m/s) with realistic 1.9 Hz leg stride!
        for k in 0..240 {
            let t = k as f32 * h;
            let stride = 0.42 * (t * TAU * 0.95).sin();
            let mut rots = rig.local_rot.clone();
            rots[hip_l] = Quat::from_rotation_y(-stride);
            rots[hip_r] = Quat::from_rotation_y(stride);
            let pal: Vec<[[f32; 4]; 4]> = rig
                .world_with(&rots, Vec3::ZERO, &base.local_pos, &base.scale)
                .into_iter()
                .map(|m| m.to_cols_array_2d())
                .collect();
            let skel_m = skel_to_world_from_root((Vec3::new(3.0 * t, 0.0, 1.05), Quat::IDENTITY), lib.pelvis);
            let pose = AppendagePose::from_palette(&arig, &geom, skel_m, &pal, Some(0.0), &AppendageContacts::default());
            phys.substep(&geom, &pose, &contacts, h);

            if k > 45 {
                let ear_tip = phys.ear_l_deltas(1.0)[1].to_axis_angle().1.to_degrees();
                let t_base = phys.tail_deltas(1.0)[0].to_axis_angle().1.to_degrees();
                let t_tip_q = phys.tail_deltas(1.0)[5];
                let t_tip = t_tip_q.to_axis_angle().1.to_degrees();
                peak_ear_tip_deg = peak_ear_tip_deg.max(ear_tip);
                peak_tail_base_deg = peak_tail_base_deg.max(t_base);
                peak_tail_tip_deg = peak_tail_tip_deg.max(t_tip);
                max_step_deg = max_step_deg.max(prev_tail_tip.angle_between(t_tip_q).to_degrees());
                prev_tail_tip = t_tip_q;
            } else {
                prev_tail_tip = phys.tail_deltas(1.0)[5];
            }
        }

        assert!(
            peak_ear_tip_deg > 2.0 && peak_tail_base_deg > 1.5 && peak_tail_tip_deg > peak_tail_base_deg * 1.4,
            "walking stride must create visible rhythmic bob & chain wave: ear_tip={peak_ear_tip_deg:.2}, tail_base={peak_tail_base_deg:.2}, tail_tip={peak_tail_tip_deg:.2} deg"
        );
        assert!(
            max_step_deg < 2.2,
            "walking bob must remain silky smooth: max_step={max_step_deg:.2} deg/step"
        );
    }

    #[test]
    fn sitting_in_tight_chair_routes_tail_out_from_behind_butt_without_spazzing() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let arig = AppendageRig::new(rig).expect("appendage rig");
        let base = default_base(rig);

        let (tail_skin, tail_bounds) = make_fox_tail(rig, &base);
        let geom = AppendageGeometry::measure(&arig, rig, &base, std::iter::once((&tail_skin, Some(tail_bounds.as_slice()))));
        let tail_joints = arig.tail.expect("tail");
        let hip_l = arig.hip_l.expect("hip_l");
        let hip_r = arig.hip_r.expect("hip_r");

        // Sitting posture: both thighs pitched forward (+90 deg) and tail drooping behind the butt!
        let mut rots = rig.local_rot.clone();
        rots[hip_l] = Quat::from_rotation_y(-1.35);
        rots[hip_r] = Quat::from_rotation_y(-1.35);
        rots[tail_joints[0]] = Quat::from_rotation_y(-0.45);
        let pal_base: Vec<[[f32; 4]; 4]> = rig
            .world_with(&rots, Vec3::ZERO, &base.local_pos, &base.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect();
        let seat_z = 0.50;
        let skel_to_world = skel_to_world_from_root((Vec3::new(0.0, 0.0, seat_z + 0.14), Quat::IDENTITY), lib.pelvis);
        let pose = AppendagePose::from_palette(&arig, &geom, skel_to_world, &pal_base, Some(0.0), &AppendageContacts::default());

        // Tight armchair pocket: horizontal seat right under butt + vertical backrest right behind butt
        // + own torso in front!
        let mut contacts = AppendageContacts::default();
        contacts.tail_surfaces[0] = AppendageSurface {
            point: Vec3::new(0.0, 0.0, seat_z),
            normal: Vec3::Z,
            velocity: Vec3::ZERO,
            shape_radius: 0.0,
            patch_extent: 1.5,
            active: true,
        };
        contacts.tail_surfaces[1] = AppendageSurface {
            point: Vec3::new(-0.18, 0.0, seat_z + 0.30),
            normal: Vec3::X,
            velocity: Vec3::ZERO,
            shape_radius: 0.0,
            patch_extent: 1.5,
            active: true,
        };
        contacts.tail_capsules[0] = AppendageCapsule {
            a: pose.pelvis_w,
            b: pose.pelvis_w + Vec3::Z * 0.40,
            vel_a: Vec3::ZERO,
            vel_b: Vec3::ZERO,
            radius: 0.11,
            flags: CAP_FLAG_SKIP_LINK0 | CAP_FLAG_SELF_BODY,
            active: true,
        };

        let mut phys = AppendagePhysics::default();
        let h = 1.0 / 120.0;
        let mut prev_deltas = [Quat::IDENTITY; 6];
        let mut entry_max_step = 0.0f32;
        let mut settled_max_step = 0.0f32;

        for k in 0..260 {
            phys.substep(&geom, &pose, &contacts, h);
            let deltas = phys.tail_deltas(1.0);
            for i in 0..6 {
                if k > 1 {
                    let s = prev_deltas[i].angle_between(deltas[i]).to_degrees();
                    entry_max_step = entry_max_step.max(s);
                    if k > 180 {
                        settled_max_step = settled_max_step.max(s);
                    }
                }
            }
            prev_deltas = deltas;
        }

        let mut pal = pal_base.clone();
        phys.apply(&arig, &geom, 1.0, 1.0, 1.0, &mut pal);
        let tip_after =
            skel_to_world.transform_point3(Mat4::from_cols_array_2d(&pal[tail_joints[5]]).transform_point3(geom.tail.link_vecs[5]));
        let root_swing_deg = phys.tail_deltas(1.0)[0].to_axis_angle().1.to_degrees();

        assert!(
            root_swing_deg > 10.0 && tip_after.y.abs() > 0.18 && tip_after.z >= seat_z - 0.01,
            "seated tail must route out from behind the butt around the hip and stay above the seat: root={root_swing_deg:.1} deg, tip={tip_after:?}"
        );
        assert!(
            entry_max_step < 5.0 && settled_max_step < 0.18,
            "tight chair sit must stay silky smooth without spazzing: entry={entry_max_step:.2}, settled={settled_max_step:.3} deg/step"
        );
    }

    #[test]
    fn extreme_opposing_pinch_on_ears_and_tail_stays_calm_via_anti_spaz_brake() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let arig = AppendageRig::new(rig).expect("appendage rig");
        let base = default_base(rig);

        let (tail_skin, tail_bounds) = make_fox_tail(rig, &base);
        let (ear_skin, ear_bounds) = make_skin_and_bounds(
            rig,
            &base,
            &[
                ("mFaceEar1Left", Vec3::new(0.0, 0.02, 0.10)),
                ("mFaceEar2Left", Vec3::new(0.0, 0.04, 0.28)),
            ],
        );
        let geom = AppendageGeometry::measure(
            &arig,
            rig,
            &base,
            [(&tail_skin, Some(tail_bounds.as_slice())), (&ear_skin, Some(ear_bounds.as_slice()))].into_iter(),
        );
        let tail_joints = arig.tail.expect("tail");
        let ear_joints = arig.ear_l.expect("ear_l");
        let pal_base: Vec<[[f32; 4]; 4]> = rig
            .world_with(&rig.local_rot, Vec3::ZERO, &base.local_pos, &base.scale)
            .into_iter()
            .map(|m| m.to_cols_array_2d())
            .collect();
        let skel_to_world = skel_to_world_from_root((Vec3::new(0.0, 0.0, 1.05), Quat::IDENTITY), lib.pelvis);
        let pose = AppendagePose::from_palette(&arig, &geom, skel_to_world, &pal_base, Some(0.0), &AppendageContacts::default());

        let ear_mid = skel_to_world
            .transform_point3(Mat4::from_cols_array_2d(&pal_base[ear_joints[1]]).transform_point3(geom.ear_l.link_vecs[1] * 0.5));
        let tail_mid = skel_to_world.transform_point3(Vec3::new(
            pal_base[tail_joints[3]][3][0],
            pal_base[tail_joints[3]][3][1],
            pal_base[tail_joints[3]][3][2],
        ));

        // Extreme impossible vice-grip: two opposing walls crushing the ear from +Y and -Y,
        // and two opposing walls + floor crushing the tail from +X, -X, +Y, and -Y!
        let mut contacts = AppendageContacts::default();
        contacts.ear_surfaces[0] = AppendageSurface {
            point: ear_mid + Vec3::new(0.0, -0.008, 0.0),
            normal: Vec3::Y,
            velocity: Vec3::ZERO,
            shape_radius: 0.0,
            patch_extent: 1.0,
            active: true,
        };
        contacts.ear_surfaces[1] = AppendageSurface {
            point: ear_mid + Vec3::new(0.0, 0.008, 0.0),
            normal: Vec3::NEG_Y,
            velocity: Vec3::ZERO,
            shape_radius: 0.0,
            patch_extent: 1.0,
            active: true,
        };
        contacts.tail_surfaces[0] = AppendageSurface {
            point: tail_mid + Vec3::new(-0.01, 0.0, 0.0),
            normal: Vec3::X,
            velocity: Vec3::ZERO,
            shape_radius: 0.0,
            patch_extent: 1.0,
            active: true,
        };
        contacts.tail_surfaces[1] = AppendageSurface {
            point: tail_mid + Vec3::new(0.01, 0.0, 0.0),
            normal: Vec3::NEG_X,
            velocity: Vec3::ZERO,
            shape_radius: 0.0,
            patch_extent: 1.0,
            active: true,
        };
        contacts.tail_surfaces[2] = AppendageSurface {
            point: tail_mid + Vec3::new(0.0, 0.0, -0.01),
            normal: Vec3::Z,
            velocity: Vec3::ZERO,
            shape_radius: 0.0,
            patch_extent: 1.0,
            active: true,
        };

        let mut phys = AppendagePhysics::default();
        let h = 1.0 / 120.0;
        let mut prev_ear = [Quat::IDENTITY; 2];
        let mut prev_tail = [Quat::IDENTITY; 6];
        let mut late_ear_step = 0.0f32;
        let mut late_tail_step = 0.0f32;
        let mut late_tail_per_link = [0.0f32; 6];

        for k in 0..240 {
            phys.substep(&geom, &pose, &contacts, h);
            let ed = phys.ear_l_deltas(1.0);
            let td = phys.tail_deltas(1.0);
            if k > 150 {
                for i in 0..2 {
                    late_ear_step = late_ear_step.max(prev_ear[i].angle_between(ed[i]).to_degrees());
                }
                for i in 0..6 {
                    let s = prev_tail[i].angle_between(td[i]).to_degrees();
                    late_tail_per_link[i] = late_tail_per_link[i].max(s);
                    late_tail_step = late_tail_step.max(s);
                }
            }
            prev_ear = ed;
            prev_tail = td;
        }
        assert!(
            late_ear_step < 0.25 && late_tail_step < 0.25,
            "extreme opposing pinch must stay completely calm without panic/spaz: ear={late_ear_step:.3}, tail={late_tail_step:.3} deg/step, per_link={late_tail_per_link:.3?}, ce={:.2?}, cb={:.2?}",
            phys.tail.chatter_energy,
            phys.tail.contact_blend
        );
    }
}
