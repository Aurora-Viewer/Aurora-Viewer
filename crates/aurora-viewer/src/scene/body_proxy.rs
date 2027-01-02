//! A collision copy of the local wearer's visible skinned body.
//!
//! The decode worker reduces each material panel, keeping its weighted
//! vertices. Resolve the palette and the visible topology on outfit changes.
//! Pose it once, after the volume joints have moved. Both the hair projection
//! and the soft contact solver read this same pose. No GPU readback.
mod fingers;
use super::anim::Rig;
use super::appendage_physics::smoothstep;
use super::enhanced_physics::{BELLY_COM_ANTERIOR, BUTT_COM_POSTERIOR, EnhancedRig, PEC_COM_ANTERIOR, PoseContext};
use super::hair_chest::{SampledChestFace, SampledChestMesh, SampledChestVert, face_shown, is_body_map_trunk_joint};
use crate::frame_par::{self, Grain};
use aurora_assets::SkinInfo;
pub(super) use fingers::FingerContacts;
use glam::{Mat4, Quat, Vec2, Vec3};
use std::sync::Arc;

const MAX_TRIANGLES: usize = 24_576;
const MAX_VERTICES: usize = 16_384;
const GROUP: usize = 16;
const BRANCH: usize = 16;
const FIRST_FINGER: usize = 5;
const DIGITS: usize = 10;
const PARTS: usize = FIRST_FINGER + DIGITS;
const TRUNK: usize = 0;

// Keep the trunk separate from the four articulated chains. A folded arm
// must not turn into a second chest wall when the hair looks toward it.
#[derive(Clone, Copy, Debug)]
pub(super) enum Limb {
    Arm(usize),
    Leg(usize),
    Finger(usize, usize),
}

impl Limb {
    fn index(self) -> usize {
        match self {
            Self::Arm(i) => 1 + i,
            Self::Leg(i) => 3 + i,
            Self::Finger(hand, finger) => FIRST_FINGER + 5 * hand + finger,
        }
    }
    fn chain(self, pose: &PoseContext) -> Option<[Vec3; 4]> {
        match self {
            Self::Arm(0) => pose.arm_l_skel,
            Self::Arm(_) => pose.arm_r_skel,
            Self::Leg(0) => pose.leg_l_skel,
            Self::Leg(_) => pose.leg_r_skel,
            Self::Finger(hand, finger) => {
                let [base, mid, tip] = [pose.fingers_l_skel, pose.fingers_r_skel][hand]?[finger];
                Some([base, mid, tip, tip])
            }
        }
    }
}

pub(super) fn limb(name: &str) -> Option<Limb> {
    match name {
        "mShoulderLeft" | "L_UPPER_ARM" | "mElbowLeft" | "L_LOWER_ARM" | "mWristLeft" | "L_HAND" => Some(Limb::Arm(0)),
        "mShoulderRight" | "R_UPPER_ARM" | "mElbowRight" | "R_LOWER_ARM" | "mWristRight" | "R_HAND" => Some(Limb::Arm(1)),
        "mHipLeft" | "L_UPPER_LEG" | "mKneeLeft" | "L_LOWER_LEG" | "mAnkleLeft" | "L_FOOT" | "mFootLeft" | "mToeLeft" => Some(Limb::Leg(0)),
        "mHipRight" | "R_UPPER_LEG" | "mKneeRight" | "R_LOWER_LEG" | "mAnkleRight" | "R_FOOT" | "mFootRight" | "mToeRight" => {
            Some(Limb::Leg(1))
        }
        _ => fingers::identify(name),
    }
}

// A fixed two-level tree. Triangles arrive in spatial order. Only
// the boxes are refitted on a pose change, with no per-frame sorting.
#[derive(Clone, Copy, Debug)]
struct Bounds {
    lo: Vec3,
    hi: Vec3,
}

impl Bounds {
    const EMPTY: Self = Self {
        lo: Vec3::splat(f32::INFINITY),
        hi: Vec3::splat(f32::NEG_INFINITY),
    };
    // Slab interval along the probe, clipped to the closest hit so far.
    // A diagonal ray through a large axis-aligned box can otherwise spend
    // its whole budget on skin well to either side of the actual segment.
    #[inline]
    fn intersects(self, start: Vec3, inv_dir: Vec3, limit: f32) -> bool {
        let a = (self.lo - start) * inv_dir;
        let b = (self.hi - start) * inv_dir;
        a.min(b).max_element().max(0.0) <= b.max(a).min_element().min(limit)
    }
}

#[derive(Debug)]
struct Boxes {
    leaves: Vec<Bounds>,
    branches: Vec<Bounds>,
}

impl Boxes {
    fn fit(points: &[Vec3], triangles: &[[usize; 3]]) -> Self {
        let leaves: Vec<_> = triangles
            .chunks(GROUP)
            .map(|chunk| {
                let mut b = Bounds::EMPTY;
                for &i in chunk.iter().flatten() {
                    b.lo = b.lo.min(points[i]);
                    b.hi = b.hi.max(points[i]);
                }
                // Account for the triangle edge tolerance and parallel probes
                // exactly on the side of a box.
                b.lo -= Vec3::splat(1e-6);
                b.hi += Vec3::splat(1e-6);
                b
            })
            .collect();
        let branches = leaves
            .chunks(BRANCH)
            .map(|chunk| {
                chunk.iter().fold(Bounds::EMPTY, |a, b| Bounds {
                    lo: a.lo.min(b.lo),
                    hi: a.hi.max(b.hi),
                })
            })
            .collect();
        Self { leaves, branches }
    }
}

#[derive(Debug)]
struct Vertex {
    pos: Vec3,
    joints: [usize; 4],
    weights: [f32; 4],
    // Same trunk and proximal-thigh factors as soft_skin_factors in WGSL.
    soft: Vec2,
}

// Resolve the skin once per attachment. Allocate a palette slot only
// for joints actually reached from a visible, accepted triangle.
struct Joint {
    binding: (usize, Mat4),
    part: Option<usize>,
    soft: Vec2,
    slot: Option<usize>,
}

impl Joint {
    fn resolve(rig: &Rig, skin: &SkinInfo) -> Vec<Self> {
        use super::enhanced_physics::{HIP_JOINTS, TRUNK_JOINTS};
        skin.joint_names
            .iter()
            .zip(&skin.inverse_bind)
            .take(256)
            .map(|(name, &bind)| {
                let (index, inverse) = rig.skin_bind(name, bind);
                let name = name.as_str();
                let part = if is_body_map_trunk_joint(name) || matches!(name, "LEFT_PEC" | "RIGHT_PEC") {
                    Some(TRUNK)
                } else {
                    limb(name).map(Limb::index)
                };
                let trunk = TRUNK_JOINTS.contains(&name) && index < 208;
                let hip = trunk || HIP_JOINTS.contains(&name);
                Self {
                    binding: (index, inverse * skin.bind_shape),
                    part,
                    soft: Vec2::new(f32::from(trunk), f32::from(hip)),
                    slot: None,
                }
            })
            .collect()
    }
}

struct Influence {
    total: f32,
    parts: [f32; PARTS],
    soft: Vec2,
}

impl Influence {
    fn checked(v: &SampledChestVert, joints: &[Joint]) -> Option<Self> {
        if !Vec3::from_array(v.pos).is_finite() {
            return None;
        }
        let mut total = 0.0;
        let mut parts = [0.0; PARTS];
        let mut soft = Vec2::ZERO;
        for (&j, &w) in v.joints.iter().zip(&v.weights) {
            if w == 0.0 {
                continue;
            }
            let joint = joints.get(j as usize)?;
            if !(0.0..=1.001).contains(&w) || !joint.binding.1.is_finite() {
                return None;
            }
            total += w;
            soft += joint.soft * w;
            if let Some(part) = joint.part {
                parts[part] += w;
            }
        }
        if total < 1e-5 || parts.iter().sum::<f32>() < 0.6 * total {
            return None;
        }
        Some(Self {
            total,
            parts: parts.map(|w| w / total),
            soft: (soft / total).map(|v| smoothstep(0.35, 0.85, v)),
        })
    }
}

#[derive(Default, Debug)]
pub(super) struct BodyCage {
    pelvis: usize,
    neck: Option<usize>,
    binds: Vec<(usize, Mat4)>,
    vertices: Vec<Vertex>,
    triangles: [Vec<[usize; 3]>; PARTS],
    // Unique vertices of each digit. Contact sampling must not depend on
    // the number of triangles meeting at a seam.
    fingers: [Vec<usize>; DIGITS],
}

impl BodyCage {
    pub(super) fn collect<'a>(rig: &Rig, meshes: impl Iterator<Item = (&'a SkinInfo, &'a SampledChestMesh, u64)>) -> Option<Arc<Self>> {
        let mut mesh = Self {
            pelvis: rig.pelvis,
            neck: rig.names.get("mNeck").copied(),
            ..Self::default()
        };
        let mut sizes = [0usize; PARTS];
        for (skin, sampled, hidden) in meshes {
            if !skin.bind_shape.is_finite() {
                continue;
            }
            let mut joints = Joint::resolve(rig, skin);
            if !joints.iter().any(|j| j.part.is_some()) {
                continue;
            }
            for (fi, base) in sampled.faces.iter().enumerate().take(64) {
                if !face_shown(hidden, fi) {
                    continue;
                }
                let face = sampled.detail.get(fi).filter(|f| !f.triangles.is_empty()).unwrap_or(base);
                if !face.triangles.is_empty() {
                    mesh.append_panel(face, &mut joints, &mut sizes);
                }
            }
        }
        for (indices, triangles) in mesh.fingers.iter_mut().zip(&mesh.triangles[FIRST_FINGER..]) {
            indices.extend(triangles.iter().flatten().copied());
            indices.sort_unstable();
            indices.dedup();
        }
        let mut used = vec![false; mesh.vertices.len()];
        for &id in mesh.trunk().iter().flatten() {
            used[id] = true;
        }
        for (v, used) in mesh.vertices.iter_mut().zip(used) {
            if !used {
                v.soft = Vec2::ZERO;
            }
        }
        (!mesh.vertices.is_empty()).then(|| Arc::new(mesh))
    }

    // Assign whole triangles. Neighbouring groups share their original
    // vertices across the shoulder and hip boundaries.
    fn append_panel(&mut self, face: &SampledChestFace, joints: &mut [Joint], sizes: &mut [usize; PARTS]) {
        let info: Vec<_> = face.verts.iter().map(|v| Influence::checked(v, joints)).collect();
        let mut parts: [Vec<[usize; 3]>; PARTS] = Default::default();
        for &tri in &face.triangles {
            let tri = tri.map(usize::from);
            let [Some(a), Some(b), Some(c)] = tri.map(|i| info.get(i).and_then(Option::as_ref)) else {
                continue;
            };
            let strength = |part: usize| a.parts[part] + b.parts[part] + c.parts[part];
            let mut part = TRUNK;
            for j in 1..PARTS {
                if strength(j) > strength(part) {
                    part = j;
                }
            }
            parts[part].push(tri);
        }

        let mut ids = vec![None; face.verts.len()];
        let mut added = Vec::new();
        for (part, triangles) in parts.iter().enumerate() {
            // Never truncate through a panel. Separate limb budgets keep
            // detailed hands and feet from crowding out the neck.
            let (tcap, vcap) = match part {
                TRUNK => (MAX_TRIANGLES, MAX_VERTICES),
                FIRST_FINGER.. => (1024, 768),
                _ => (4096, 3072),
            };
            if triangles.is_empty() || self.triangles[part].len() + triangles.len() > tcap {
                continue;
            }
            added.clear();
            for &i in triangles.iter().flatten() {
                if ids[i].is_none() {
                    ids[i] = Some(self.vertices.len() + added.len());
                    added.push(i);
                }
            }
            if sizes[part] + added.len() > vcap {
                for &i in &added {
                    ids[i] = None;
                }
                continue;
            }
            sizes[part] += added.len();
            for &i in &added {
                let v = &face.verts[i];
                let influence = info[i].as_ref().expect("only validated vertices are assigned");
                let mut slots = [0; 4];
                for (k, &w) in v.weights.iter().enumerate() {
                    if w <= 0.0 {
                        continue;
                    }
                    let joint = &mut joints[v.joints[k] as usize];
                    slots[k] = *joint.slot.get_or_insert_with(|| {
                        self.binds.push(joint.binding);
                        self.binds.len() - 1
                    });
                }
                self.vertices.push(Vertex {
                    pos: Vec3::from_array(v.pos),
                    joints: slots,
                    weights: v.weights.map(|w| w / influence.total),
                    soft: influence.soft,
                });
            }
            self.triangles[part].extend(triangles.iter().map(|tri| tri.map(|i| ids[i].expect("assigned panel vertex"))));
        }
    }

    pub(super) fn trunk(&self) -> &[[usize; 3]] {
        &self.triangles[TRUNK]
    }

    pub(super) fn skin(self: &Arc<Self>, palette: &[[[f32; 4]; 4]], chest: Vec3, rotation: Quat) -> Option<PosedCage> {
        let to_chest = Mat4::from_rotation_translation(rotation, chest).inverse();
        if !to_chest.is_finite() {
            return None;
        }
        let mut poses = Vec::with_capacity(self.binds.len());
        for &(j, bind) in &self.binds {
            let matrix = to_chest * Mat4::from_cols_array_2d(palette.get(j)?) * bind;
            if !matrix.is_finite() {
                return None;
            }
            poses.push(matrix);
        }
        let points: Vec<_> = self
            .vertices
            .iter()
            .map(|v| {
                let mut point = Vec3::ZERO;
                for (&j, &w) in v.joints.iter().zip(&v.weights) {
                    if w > 0.0 {
                        point += poses[j].transform_point3(v.pos) * w;
                    }
                }
                point
            })
            .collect();
        let joint = |j: usize| {
            let m = Mat4::from_cols_array_2d(palette.get(j)?);
            let p = to_chest.transform_point3(m.w_axis.truncate());
            p.is_finite().then_some(p)
        };
        let pelvis = joint(self.pelvis)?;
        let neck = self.neck.and_then(joint).filter(|p| p.is_finite() && p.z > 0.075);
        // The fingers are pressure sources only. Fit boxes for the skin,
        // arms and legs that actually receive ray queries.
        let bounds = std::array::from_fn(|part| Boxes::fit(&points, &self.triangles[part]));
        Some(PosedCage {
            source: self.clone(),
            points,
            pelvis,
            neck,
            bounds,
            from_chest: Mat4::from_rotation_translation(rotation, chest),
            limbs: [None; PARTS - 1],
            centers: [Vec3::ZERO; 4],
            rotations: [Quat::IDENTITY; 4],
        })
    }
}

#[derive(Debug)]
pub(super) struct PosedCage {
    pub(super) source: Arc<BodyCage>,
    points: Vec<Vec3>,
    from_chest: Mat4,
    pub(super) neck: Option<Vec3>,
    pub(super) pelvis: Vec3,
    bounds: [Boxes; FIRST_FINGER],
    limbs: [Option<[Vec3; 4]>; PARTS - 1],
    centers: [Vec3; 4],
    rotations: [Quat; 4],
}

impl PosedCage {
    pub(super) fn new(source: &Arc<BodyCage>, rig: &EnhancedRig, palette: &[[[f32; 4]; 4]], pose: &PoseContext) -> Option<Self> {
        let mat = |j: usize| palette.get(j).map(Mat4::from_cols_array_2d);
        let (_, chest_rot, chest_pos) = mat(rig.bones[0])?.to_scale_rotation_translation();
        let chest_rot = chest_rot.normalize();
        let mut cage = source.skin(palette, chest_pos, chest_rot)?;
        let center = |j| Some(chest_rot.inverse() * (mat(j)?.w_axis.truncate() - chest_pos));
        let rot = |j| Some(chest_rot.inverse() * mat(j)?.to_scale_rotation_translation().1.normalize());
        cage.rotations = [Quat::IDENTITY, Quat::IDENTITY, rot(rig.bones[1])?, rot(rig.bones[2])?];
        cage.centers = [
            center(rig.pec_l)? + Vec3::X * PEC_COM_ANTERIOR,
            center(rig.pec_r)? + Vec3::X * PEC_COM_ANTERIOR,
            center(rig.belly)? + cage.rotations[2] * Vec3::X * BELLY_COM_ANTERIOR,
            center(rig.butt)? + cage.rotations[3] * Vec3::X * BUTT_COM_POSTERIOR,
        ];
        let (origin, orient) = pose.bone_skel[0];
        let fingers = (0..DIGITS).map(|i| Limb::Finger(i / 5, i % 5));
        for limb in [Limb::Arm(0), Limb::Arm(1), Limb::Leg(0), Limb::Leg(1)].into_iter().chain(fingers) {
            cage.limbs[limb.index() - 1] = limb.chain(pose).map(|points| points.map(|p| orient.inverse() * (p - origin)));
        }
        Some(cage)
    }

    /// The visible skin under pressure. Keep the unpressed positions and
    /// acceleration structure intact for the tissue solver.
    pub(super) fn visible_points(&self, palette: &[[[f32; 4]; 4]]) -> std::borrow::Cow<'_, [Vec3]> {
        if let Some(field) = super::soft_surface::SoftSurface::read(palette) {
            let mut dst = self.points.clone();
            let to_chest = glam::Mat3::from_mat4(self.from_chest).transpose();
            // Work on disjoint strips of skin. The caller can finish the
            // whole loop when the pool is busy with other avatars. A
            // stride alone costs much less than the full contact field.
            let mut slices: Vec<_> = dst.chunks_mut(128).zip(self.source.vertices.chunks(128)).collect();
            let grain = Grain {
                chunk: 1,
                per_helper: if field.has_pressure() { 14 } else { 56 },
            };
            frame_par::for_each_mut(&mut slices, grain, |(points, vertices)| {
                for (point, vertex) in points.iter_mut().zip(vertices.iter()) {
                    if vertex.soft.y <= 1e-4 {
                        continue;
                    }
                    let delta = field.offset(self.from_chest.transform_point3(*point), vertex.soft);
                    if delta != Vec3::ZERO && delta.is_finite() {
                        *point += to_chest * delta;
                    }
                }
            });
            std::borrow::Cow::Owned(dst)
        } else {
            std::borrow::Cow::Borrowed(&self.points)
        }
    }

    // Directions are parent-local. A rigid movement of the whole avatar
    // between the completed skin pose and the next solver step cancels.
    // Never pay for a triangle query for a distant limb. Ignore probes
    // toward the ribs, the opposite side of the trunk or through a cut.
    pub(super) fn radius(&self, target: usize, direction: Vec3, fallback: f32, radius: f32, reach: f32) -> f32 {
        let limit = (1.55 * radius).max(fallback + 0.040).min(0.195);
        let len = direction.length();
        if !len.is_finite() || len > limit + reach + 0.026 || len < 1e-5 {
            return fallback;
        }
        let unit = direction / len;
        let outward = if target == 3 { -unit.x } else { unit.x };
        let weight = smoothstep(-0.08, 0.22, outward);
        if weight <= 0.0 {
            return fallback;
        }
        let start = self.centers[target];
        let dir = self.rotations[target] * unit;
        let mut hit = self.hit(TRUNK, start, dir, limit);
        if target >= 2 && outward > 0.25 {
            // A fingertip fits a narrow fold. A forearm bridges it. Probe
            // either side of the segment footprint and subtract the drop
            // of its circular cross-section. Both samples have to see
            // actual skin before bridging a missing centre.
            let span = (0.63 * reach).clamp(0.0, 0.019);
            let edge = self.rotations[target] * unit.cross(Vec3::Z).normalize_or_zero() * span;
            let drop = reach - (reach * reach - span * span).max(0.0).sqrt();
            if let (Some(a), Some(b)) = (self.hit(TRUNK, start + edge, dir, limit), self.hit(TRUNK, start - edge, dir, limit)) {
                let support = a.max(b) - drop;
                let blend = smoothstep(0.25, 0.55, outward);
                let base = hit.unwrap_or(support);
                hit = Some(base + (support - base).max(0.0) * blend);
            }
        }
        let Some(hit) = hit else {
            return fallback;
        };
        let reliable = smoothstep(0.002, 0.009, hit) * (1.0 - smoothstep(limit - 0.020, limit, hit));
        fallback + (hit - fallback) * weight * reliable
    }

    // Sample facing skin on both sides of the midline. Only use pairs
    // with an interior hit on each side, rejecting the chest wall behind
    // them. A positive gap allows a little more roll. A touching pair
    // transfers the pressure to the lower side instead.
    pub(super) fn medial_gap(&self) -> Option<f32> {
        let [left, right, _, _] = self.centers;
        let between = right - left;
        let width = between.length();
        if !(0.055..0.26).contains(&width) {
            return None;
        }
        let dir = between / width;
        [0.08, 0.17, 0.26]
            .into_iter()
            .filter_map(|fraction| {
                let shift = Vec3::X * (fraction * width);
                let l = self.hit(TRUNK, left + shift, dir, width * 0.73)?;
                let r = self.hit(TRUNK, right + shift, -dir, width * 0.73)?;
                (l > 0.20 * width && r > 0.20 * width).then_some(width - l - r)
            })
            .min_by(f32::total_cmp)
    }

    /// Refine the *other* side of a near contact. Locate the closest
    /// point on the current bone and map that fraction onto the completed
    /// cage. This avoids pressure from last frame's arm during a fast turn.
    /// Each digit is queried separately. An unreliable or missing section
    /// falls back to its own tapered collision radius.
    pub(super) fn limb_radius(&self, limb: Limb, pose: &PoseContext, closest: Vec3, toward: Vec3, r: f32) -> f32 {
        let part = limb.index();
        if self.bounds.get(part).is_none_or(|b| b.branches.is_empty()) || toward.length_squared() > (0.195 + 1.6 * r + 0.026).powi(2) {
            return r;
        }
        let (Some(chain), Some(posed)) = (limb.chain(pose), self.limbs[part - 1]) else {
            return r;
        };
        let mut foot = None;
        let mut best = 0.012f32.powi(2);
        for i in 0..3 {
            let axis = chain[i + 1] - chain[i];
            let t = ((closest - chain[i]).dot(axis) / axis.length_squared().max(1e-8)).clamp(0.0, 1.0);
            let d = closest.distance_squared(chain[i] + t * axis);
            if d < best {
                best = d;
                foot = Some(posed[i].lerp(posed[i + 1], t));
            }
        }
        let Some(start) = foot else {
            return r;
        };
        let dir = pose.bone_skel[0].1.inverse() * toward.normalize_or_zero();
        let Some(hit) = self.hit(part, start, dir, 1.6 * r) else {
            return r;
        };
        let confidence = smoothstep(0.45, 0.72, hit / r) * (1.0 - smoothstep(1.36, 1.60, hit / r));
        r + (hit - r) * confidence
    }

    // A short two-sided segment against the surface. Contiguous groups
    // share a cheap broad phase. Bound work on overlapping/malformed skins.
    fn hit(&self, part: usize, start: Vec3, dir: Vec3, limit: f32) -> Option<f32> {
        if !(start.is_finite() && dir.is_finite()) {
            return None;
        }
        // Clamp the reciprocal so a zero direction never forms 0 * inf.
        let inv_dir = dir.recip().clamp(Vec3::splat(-1e12), Vec3::splat(1e12));
        let mut hit = limit;
        let mut remaining = 64usize;
        let boxes = self.bounds.get(part)?;
        let triangles = &self.source.triangles[part];
        for (b, branch) in boxes.branches.iter().enumerate() {
            if !branch.intersects(start, inv_dir, hit) {
                continue;
            }
            for leaf in b * BRANCH..((b + 1) * BRANCH).min(boxes.leaves.len()) {
                if !boxes.leaves[leaf].intersects(start, inv_dir, hit) {
                    continue;
                }
                let chunk = &triangles[leaf * GROUP..((leaf + 1) * GROUP).min(triangles.len())];
                remaining = remaining.checked_sub(1)?;
                for &[ia, ib, ic] in chunk {
                    let a = self.points[ia];
                    let ab = self.points[ib] - a;
                    let ac = self.points[ic] - a;
                    let h = dir.cross(ac);
                    let det = ab.dot(h);
                    if det.abs() < 1e-10 {
                        continue;
                    }
                    let s = start - a;
                    let u = s.dot(h) / det;
                    if !(-1e-5..=1.00001).contains(&u) {
                        continue;
                    }
                    let q = s.cross(ab);
                    let v = dir.dot(q) / det;
                    if v < -1e-5 || u + v > 1.00001 {
                        continue;
                    }
                    let d = ac.dot(q) / det;
                    if d > 0.002 {
                        hit = hit.min(d);
                    }
                }
            }
        }
        (hit < limit).then_some(hit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use aurora_assets::MeshFace;

    fn panel(x: f32, joint: u8) -> MeshFace {
        MeshFace {
            positions: vec![[x, -0.11, -0.14], [x, 0.11, -0.14], [x, 0.11, 0.14], [x, -0.11, 0.14]],
            indices: vec![0, 1, 2, 0, 2, 3],
            joints: vec![[joint, 0, 0, 0]; 4],
            weights: vec![[1.0, 0.0, 0.0, 0.0]; 4],
            normals: vec![],
            uvs: vec![],
            normalized_scale: None,
        }
    }

    fn skin() -> SkinInfo {
        SkinInfo {
            joint_names: ["mChest", "mShoulderLeft", "mKneeRight", "mHipLeft", "mElbowRight"]
                .map(String::from)
                .to_vec(),
            inverse_bind: vec![Mat4::IDENTITY; 5],
            bind_shape: Mat4::IDENTITY,
            ..Default::default()
        }
    }

    #[test]
    fn moving_an_arm_toward_the_body_does_not_move_the_torso_surface() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let skin = skin();
        let mesh = SampledChestMesh::decoded(&[panel(0.050, 0), panel(0.09, 1), panel(-0.105, 2)], true);
        let source = BodyCage::collect(rig, [(&skin, &mesh, 0)].into_iter()).unwrap();
        let mut palette = vec![Mat4::IDENTITY.to_cols_array_2d(); rig.len()];
        let mut pose = PoseContext {
            arm_l_skel: Some([
                Vec3::new(0.128, -0.1, 0.0),
                Vec3::new(0.128, 0.1, 0.0),
                Vec3::new(0.128, 0.3, 0.0),
                Vec3::new(0.128, 0.4, 0.0),
            ]),
            ..PoseContext::default()
        };
        let erig = EnhancedRig::new(rig).unwrap();
        for delta in [0.0, -0.059] {
            palette[rig.names["mShoulderLeft"]] = Mat4::from_translation(Vec3::X * delta).to_cols_array_2d();
            if delta != 0.0 {
                for p in pose.arm_l_skel.as_mut().unwrap() {
                    p.x += delta;
                }
            }
            let cage = PosedCage::new(&source, &erig, &palette, &pose).unwrap();
            let hit = cage.hit(TRUNK, Vec3::ZERO, Vec3::X, 0.19).unwrap();
            assert!((hit - 0.050).abs() < 1e-6);
            assert!(cage.hit(TRUNK, Vec3::ZERO, Vec3::NEG_X, 0.19).is_none());
            assert!(cage.hit(Limb::Leg(1).index(), Vec3::ZERO, Vec3::NEG_X, 0.19).is_some());
            let radius = cage.limb_radius(Limb::Arm(0), &pose, Vec3::X * (0.128 + delta), -Vec3::X * 0.1, 0.046);
            assert!((radius - 0.038).abs() < 1e-5, "arm radius {radius}");
        }
        let hidden = BodyCage::collect(rig, [(&skin, &mesh, 2)].into_iter()).unwrap();
        assert!(hidden.triangles[Limb::Arm(0).index()].is_empty());
        assert!(!Arc::ptr_eq(&source, &hidden));
    }

    #[test]
    fn tissue_depth_tracks_the_worn_surface_and_falls_back_when_the_ray_misses() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let skin = skin();
        let mesh = SampledChestMesh::decoded(&[panel(0.052, 0), panel(-0.062, 0)], true);
        let source = BodyCage::collect(rig, [(&skin, &mesh, 0)].into_iter()).unwrap();
        let mut palette = vec![Mat4::IDENTITY.to_cols_array_2d(); rig.len()];
        for (q, offset) in [
            (Quat::IDENTITY, Vec3::ZERO),
            (Quat::from_rotation_y(1.38), Vec3::new(0.3, 1.5, -0.4)),
        ] {
            palette[rig.names["mChest"]] = Mat4::from_rotation_translation(q, offset).to_cols_array_2d();
            let cage = source.skin(&palette, offset, q).unwrap();
            for target in 0..4 {
                let sign = if target == 3 { -1.0 } else { 1.0 };
                let r = cage.radius(target, Vec3::X * sign * 0.08, 0.029, 0.09, 0.045);
                let wanted = if target == 3 { 0.062 } else { 0.052 };
                assert!((r - wanted).abs() < 1e-5, "region {target} {r}");
                for invalid in [Vec3::ZERO, Vec3::NAN, Vec3::Y * 0.07, -Vec3::X * sign * 0.08, Vec3::X * sign * 0.65] {
                    assert_eq!(cage.radius(target, invalid, 0.029, 0.09, 0.04), 0.029);
                }
            }
        }
    }

    #[test]
    fn an_invalid_influence_cannot_capture_the_pelvis_or_poison_neighbouring_panels() {
        let lib = AvatarLibrary::load();
        let skin = skin();
        let mut invalid = panel(0.05, 255);
        invalid.positions[0][0] = f32::NAN;
        let mut bad_weight = panel(0.1, 0);
        bad_weight.weights.fill([f32::NAN; 4]);
        let mut cut = panel(0.03, 0);
        cut.indices = vec![0, 1, 400, 2];
        let src = SampledChestMesh::decoded(&[invalid, bad_weight, cut, panel(0.06, 0)], true);
        let result = BodyCage::collect(&lib.rig, [(&skin, &src, 0)].into_iter()).unwrap();
        assert_eq!(result.trunk().len(), 2);
        assert_eq!(result.binds.len(), 1);
        assert!(BodyCage::collect(&lib.rig, [(&skin, &src, 8)].into_iter()).is_none());
    }

    #[test]
    fn pressure_moves_the_hair_contact_skin_only_once_and_respects_part_strength() {
        use crate::scene::anim::{AVATAR_SOFT_DEFORM, PALETTE_JOINTS};
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let skin = skin();
        let mut face = panel(0.09, 0);
        for p in &mut face.positions {
            p[1] *= 0.2;
            p[2] *= 0.2;
        }
        let mesh = SampledChestMesh::decoded(&[face, panel(0.13, 1)], true);
        let source = BodyCage::collect(rig, [(&skin, &mesh, 0)].into_iter()).unwrap();
        let mut palette = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        let rotation = Quat::from_rotation_y(1.18);
        let origin = Vec3::new(0.45, 0.72, 0.299);
        let local = Mat4::from_rotation_translation(rotation, origin);
        palette[rig.names["mChest"]] = local.to_cols_array_2d();
        let pose = source.skin(&palette, origin, rotation).unwrap();
        assert!(matches!(pose.visible_points(&palette), std::borrow::Cow::Borrowed(_)));
        let data = &mut palette[AVATAR_SOFT_DEFORM..];
        data.fill([[0.0; 4]; 4]);
        let out = rotation * Vec3::X;
        data[0][0] = (origin + out * 0.08).extend(5.0).to_array();
        data[0][3][3] = aurora_render::AVATAR_SOFT_MARK;
        data[1][0] = origin.extend(0.025).to_array();
        data[1][3] = [0.0, 1.0, 1.0, 0.0];
        data[2][0] = out.extend(0.0).to_array();
        data[2][3] = [1.0; 4];
        data[4][0] = (origin + out * 0.075).extend(0.11).to_array();
        data[4][1] = (-out).extend(1.0).to_array();
        data[4][2][0] = 1.0;
        data[4][3] = [0.0, 15.0, 0.8, 0.016];
        let before = pose.points.clone();
        let pressed = pose.visible_points(&palette);
        assert_eq!(source.vertices.iter().filter(|v| v.soft.y > 0.0).count(), 4);
        for &i in source.trunk().iter().flatten() {
            assert!(pressed[i].x < before[i].x - 0.003 && pressed[i].x > before[i].x - 0.035);
        }
        for &i in source.triangles[Limb::Arm(0).index()].iter().flatten() {
            assert_eq!(before[i], pressed[i]);
        }
        assert_eq!(pose.visible_points(&palette), pressed);
        assert_eq!(pose.points, before);
        palette[AVATAR_SOFT_DEFORM + 3][2][1] = 1.0;
        assert_eq!(pose.visible_points(&palette).as_ref(), &before);
    }

    #[test]
    fn finger_patch_is_from_the_worn_surface_and_follows_its_own_joints() {
        use crate::scene::anim::{AVATAR_FINGER_CONTACTS, PALETTE_JOINTS};
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let erig = EnhancedRig::new(rig).unwrap();
        let mut skin = skin();
        skin.joint_names.push("mHandIndex3Left".into());
        skin.inverse_bind.push(Mat4::IDENTITY);
        let mut pad = panel(0., 5);
        pad.positions.clear();
        pad.indices.clear();
        // A 16 mm wide pad on a plane. Only its last joint is weighted.
        for j in 0..3u16 {
            for k in 0..8u16 {
                let t = f32::from(k) * std::f32::consts::FRAC_PI_4;
                pad.positions.push([0.136 + 0.008 * t.cos(), 0.008 * t.sin(), 0.008 * f32::from(j)]);
                if j > 0 {
                    let a = k + 8 * (j - 1);
                    let b = (k + 1) % 8 + 8 * (j - 1);
                    pad.indices.extend_from_slice(&[a, b, b + 8, a, b + 8, a + 8]);
                }
            }
        }
        pad.joints.resize(24, pad.joints[0]);
        pad.weights.resize(24, pad.weights[0]);
        let mesh = SampledChestMesh::decoded(&[panel(0.133, 0), pad], true);
        let source = BodyCage::collect(rig, [(&skin, &mesh, 0)].into_iter()).unwrap();
        let hidden = BodyCage::collect(rig, [(&skin, &mesh, 2)].into_iter()).unwrap();
        let mut palette = vec![Mat4::IDENTITY.to_cols_array_2d(); PALETTE_JOINTS];
        let mut fingers = FingerContacts::default();
        let source_clone = Arc::clone(&source);
        let mut sample = |source: &Arc<BodyCage>, dx: f32, enabled: bool| {
            let mut chains = [[Vec3::ZERO; 3]; 5];
            chains[1] = [-0.04, -0.014, 0.016].map(|z| Vec3::new(0.136 + dx, 0., z));
            let pose = PoseContext {
                fingers_l_skel: Some(chains),
                ..PoseContext::default()
            };
            palette[rig.names["mHandIndex3Left"]] = Mat4::from_translation(Vec3::X * dx).to_cols_array_2d();
            let cage = PosedCage::new(source, &erig, &palette, &pose).unwrap();
            assert!(!cage.has_digit(6));
            assert_eq!(cage.has_digit(1), Arc::ptr_eq(source, &source_clone));
            fingers.update(Some(&cage), [0.065; 4], [enabled, false, false, false], 0.05);
            let counts = fingers.pack(&mut palette, [2.; 4]);
            (counts, palette[AVATAR_FINGER_CONTACTS][1])
        };
        assert_eq!(sample(&hidden, 0., true).0, [0.; 2]);
        assert_eq!(sample(&source, 0.012, true).0, [0.; 2]);
        let (counts, first) = sample(&source, 0., true);
        assert_eq!(counts, [1., 0.]);
        assert!((first[0] - 0.133).abs() < 1e-5 && first[3] > 0.002);
        let (_, deeper) = sample(&source, -0.004, true);
        assert!(deeper[3] > first[3] && deeper[3] < 0.008);
        let (_, released) = sample(&source, 0.01, true);
        assert!(released[3] > 0. && released[3] < deeper[3]);
        assert_eq!(sample(&source, 0., false).0, [0.; 2]);
    }

    #[test]
    fn a_broad_limb_can_bridge_a_crease_only_when_supported_on_both_sides() {
        let lib = AvatarLibrary::load();
        let skin = skin();
        let palette = vec![Mat4::IDENTITY.to_cols_array_2d(); lib.rig.len()];
        for target in [2, 3] {
            let sign = if target == 2 { 1.0 } else { -1.0 };
            let mut left = panel(0.044 * sign, 0);
            let mut right = panel(0.046 * sign, 0);
            for p in &mut left.positions {
                p[1] = p[1].min(-0.007);
            }
            for p in &mut right.positions {
                p[1] = p[1].max(0.007);
            }
            let mesh = SampledChestMesh::decoded(&[left, right], true);
            let dir = 0.094 * sign * Vec3::X;
            for hidden in [0, 1, 2] {
                let source = BodyCage::collect(&lib.rig, [(&skin, &mesh, hidden)].into_iter()).unwrap();
                let cage = source.skin(&palette, Vec3::ZERO, Quat::IDENTITY).unwrap();
                for fallback in [0.028, 0.051] {
                    let radius = cage.radius(target, dir, fallback, 0.10, 0.042);
                    let wanted = if hidden == 0 {
                        0.046 - (0.042 - (0.042f32.powi(2) - 0.019f32.powi(2)).sqrt())
                    } else {
                        fallback
                    };
                    assert!((wanted - radius).abs() < 1e-6, "{target}/{hidden}: {radius}");
                    assert_eq!(cage.radius(target, dir, fallback, 0.10, 0.008), fallback);
                }
            }
        }
    }

    #[test]
    fn roll_support_measures_the_gap_between_two_facing_surfaces() {
        let lib = AvatarLibrary::load();
        let skin = skin();
        let palette = vec![Mat4::IDENTITY.to_cols_array_2d(); lib.rig.len()];
        for gap in [0.0, 0.004, 0.013, 0.038] {
            let sideways = |y: f32| {
                let mut f = panel(y, 0);
                for p in &mut f.positions {
                    p.swap(0, 1);
                }
                f
            };
            let mesh = SampledChestMesh::decoded(&[sideways(gap * 0.5), sideways(-gap * 0.5)], true);
            let source = BodyCage::collect(&lib.rig, [(&skin, &mesh, 0)].into_iter()).unwrap();
            let mut pose = source.skin(&palette, Vec3::ZERO, Quat::IDENTITY).unwrap();
            pose.centers[0] = 0.064 * Vec3::Y;
            pose.centers[1] = -pose.centers[0];
            assert!((pose.medial_gap().unwrap() - gap).abs() < 1e-5);
            pose.centers[1] = pose.centers[0];
            assert_eq!(pose.medial_gap(), None);
        }
    }

    #[test]
    fn a_late_or_replaced_pose_cannot_contaminate_the_contact_surface() {
        let lib = AvatarLibrary::load();
        let rig = &lib.rig;
        let skin = skin();
        let mesh = SampledChestMesh::decoded(&[panel(0.08, 0)], true);
        let source = BodyCage::collect(rig, [(&skin, &mesh, 0)].into_iter()).unwrap();
        let mut palette = vec![Mat4::IDENTITY.to_cols_array_2d(); rig.len()];
        assert!(source.skin(&[], Vec3::ZERO, Quat::IDENTITY).is_none());
        palette[rig.names["mChest"]][1][1] = f32::NAN;
        assert!(source.skin(&palette, Vec3::ZERO, Quat::IDENTITY).is_none());
        palette[rig.names["mChest"]] = Mat4::IDENTITY.to_cols_array_2d();
        palette[rig.pelvis][3][2] = f32::INFINITY;
        assert!(source.skin(&palette, Vec3::ZERO, Quat::IDENTITY).is_none());
    }

    #[test]
    fn oblique_queries_do_not_spend_their_budget_on_the_far_corner_of_the_box() {
        let lib = AvatarLibrary::load();
        let skin = skin();
        let mut corner = panel(0.044, 0);
        for p in &mut corner.positions {
            p[1] = p[1].min(0.005);
        }
        corner.indices = corner.indices.repeat(1024);
        let src = SampledChestMesh::decoded(&[corner, panel(0.08, 0)], true);
        let source = BodyCage::collect(&lib.rig, [(&skin, &src, 0)].into_iter()).unwrap();
        let palette = vec![Mat4::IDENTITY.to_cols_array_2d(); lib.rig.len()];
        let pose = source.skin(&palette, Vec3::ZERO, Quat::IDENTITY).unwrap();
        let hit = pose.hit(TRUNK, Vec3::ZERO, (Vec3::X + Vec3::Y).normalize(), 0.18).unwrap();
        assert!((hit - 0.08 * 2.0f32.sqrt()).abs() < 1e-5);
        // A ray parallel to the boundary and exactly on it still tests the face.
        assert!((pose.hit(TRUNK, Vec3::Y * 0.11, Vec3::X, 0.18).unwrap() - 0.08).abs() < 1e-5);
    }

    #[test]
    fn overlapping_faces_cannot_force_an_unbounded_skin_query() {
        let lib = AvatarLibrary::load();
        let skin = skin();
        let mut mesh = panel(0.04, 0);
        mesh.indices = mesh.indices.repeat(1024);
        let src = SampledChestMesh::decoded(&[mesh], true);
        let source = BodyCage::collect(&lib.rig, [(&skin, &src, 0)].into_iter()).unwrap();
        let palette = vec![Mat4::IDENTITY.to_cols_array_2d(); lib.rig.len()];
        let pose = source.skin(&palette, Vec3::ZERO, Quat::IDENTITY).unwrap();
        assert!(pose.hit(TRUNK, Vec3::ZERO, Vec3::X, 0.18).is_none());
    }
}
