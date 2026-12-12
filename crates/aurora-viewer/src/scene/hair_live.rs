//! Local wearer's hair contact. The static fit handles sides, holes, streaming
//! and all remote avatars. Only the wearer skins a bounded triangle list and
//! projects its front/back depths into the current chest frame each pose.
use super::anim::Rig;
use super::appendage_physics::smoothstep;
use super::hair_chest::{ChestSurface, SampledChestMesh, face_shown, is_body_map_trunk_joint};
use aurora_assets::SkinInfo;
use aurora_render::SkinBind;
use glam::{Mat4, Vec2, Vec3};
use std::sync::Arc;

// 1 cm between rays. Each value is two 12-bit depths in an exact f32
// integer. Zero means the ray did not meet that side of the mesh.
const WIDTH: usize = 48;
const HEIGHT: usize = 64;
const ORIGIN: Vec2 = Vec2::new(23.5, 37.0);
const STEP: f32 = 0.00015;
pub(super) const BLOCKS: usize = WIDTH * HEIGHT / 16;
const MAX_TRIANGLES: usize = 24_576;
const MAX_VERTICES: usize = 16_384;
const MAX_RAY_TESTS: usize = 196_608;

#[derive(Debug)]
struct Vertex {
    pos: Vec3,
    joints: [usize; 4],
    weights: [f32; 4],
}

#[derive(Default, Debug)]
pub(super) struct LiveMesh {
    binds: Vec<(usize, Mat4)>,
    vertices: Vec<Vertex>,
    triangles: Vec<[usize; 3]>,
}

impl LiveMesh {
    // Resolve attachment joint aliases and the bind shape once. Meshes are
    // immutable until the hair/outfit signature changes.
    pub(super) fn collect<'a>(rig: &Rig, meshes: impl Iterator<Item = (&'a SkinInfo, &'a SampledChestMesh, u64)>) -> Option<Arc<Self>> {
        let mut mesh = Self::default();
        for (skin, sampled, hidden) in meshes {
            let base = mesh.binds.len();
            let mut torso = Vec::new();
            for (name, &inverse) in skin.joint_names.iter().zip(&skin.inverse_bind) {
                let (j, bind) = rig.skin_bind(name, inverse);
                mesh.binds.push((j, bind * skin.bind_shape));
                torso.push(is_body_map_trunk_joint(name) || matches!(name.as_str(), "LEFT_PEC" | "RIGHT_PEC"));
            }
            if !torso.contains(&true) {
                continue;
            }
            for (fi, face) in sampled.faces.iter().enumerate() {
                if !face_shown(hidden, fi) {
                    continue;
                }
                let face = sampled.detail.get(fi).filter(|f| !f.triangles.is_empty()).unwrap_or(face);
                if face.triangles.is_empty() {
                    continue;
                }
                let start = mesh.vertices.len();
                let mut ids = vec![None; face.verts.len()];
                for (id, v) in ids.iter_mut().zip(&face.verts) {
                    let mut sum = 0.0;
                    let mut body = 0.0;
                    let mut joints = [base; 4];
                    for (k, &w) in v.weights.iter().enumerate() {
                        if w > 0.0 {
                            let j = v.joints[k] as usize;
                            if j >= torso.len() {
                                sum = f32::NAN;
                                break;
                            }
                            sum += w;
                            if torso[j] {
                                body += w;
                            }
                            joints[k] = base + j;
                        }
                    }
                    if !sum.is_finite() || sum < 1e-5 || body < 0.60 * sum {
                        continue;
                    }
                    *id = Some(mesh.vertices.len());
                    mesh.vertices.push(Vertex {
                        pos: Vec3::from_array(v.pos),
                        joints,
                        weights: v.weights.map(|w| w.max(0.0) / sum),
                    });
                }
                let tri_start = mesh.triangles.len();
                for &tri in &face.triangles {
                    if let [Some(a), Some(b), Some(c)] = tri.map(|i| ids[i as usize]) {
                        mesh.triangles.push([a, b, c]);
                    }
                }
                // Keep or reject a complete face. A truncated strip would
                // leave a visible moving edge through the middle of a body.
                if mesh.triangles.len() == tri_start || mesh.triangles.len() > MAX_TRIANGLES || mesh.vertices.len() > MAX_VERTICES {
                    mesh.vertices.truncate(start);
                    mesh.triangles.truncate(tri_start);
                }
            }
        }
        (!mesh.triangles.is_empty()).then(|| Arc::new(mesh))
    }

    pub(super) fn pose(&self, palette: &[[[f32; 4]; 4]], chest: ChestSurface) -> Option<Arc<Surface>> {
        let to_chest = Mat4::from_rotation_translation(chest.rotation, chest.origin).inverse();
        if !to_chest.is_finite() {
            return None;
        }
        let mut poses = Vec::with_capacity(self.binds.len());
        for &(j, bind) in &self.binds {
            poses.push(to_chest * Mat4::from_cols_array_2d(palette.get(j)?) * bind);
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
                (Vec2::new(point.y, point.z) * 100.0 + ORIGIN).extend(point.x)
            })
            .collect();
        let mut depths = vec![[0.0f32; 2]; WIDTH * HEIGHT];
        let mut remaining = MAX_RAY_TESTS;
        for &indices in &self.triangles {
            let [a, b, c] = indices.map(|i| points[i]);
            if !(a.is_finite() && b.is_finite() && c.is_finite()) {
                continue;
            }
            let lo = a.min(b).min(c).truncate().ceil().max(Vec2::ZERO);
            let hi = a
                .max(b)
                .max(c)
                .truncate()
                .floor()
                .min(Vec2::new((WIDTH - 1) as f32, (HEIGHT - 1) as f32));
            if lo.x > hi.x || lo.y > hi.y {
                continue;
            }
            let ab = b - a;
            let ac = c - a;
            let area = ab.truncate().perp_dot(ac.truncate());
            if area.abs() < 1e-6 {
                continue;
            }
            let (x0, x1, y0, y1) = (lo.x as usize, hi.x as usize, lo.y as usize, hi.y as usize);
            remaining = remaining.checked_sub((x1 - x0 + 1) * (y1 - y0 + 1))?;
            let inv = area.recip();
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let d = Vec2::new(x as f32, y as f32) - a.truncate();
                    let u = d.perp_dot(ac.truncate()) * inv;
                    let v = ab.truncate().perp_dot(d) * inv;
                    if u.min(v) < -1e-5 || u + v > 1.00001 {
                        continue;
                    }
                    let depth = a.z + ab.z * u + ac.z * v;
                    if !(0.015..0.45).contains(&depth.abs()) {
                        continue;
                    }
                    let hit = &mut depths[y * WIDTH + x][usize::from(depth > 0.0)];
                    *hit = hit.max(depth.abs());
                }
            }
        }
        Surface::from_depths(&depths).map(Arc::new)
    }
}

#[derive(Debug)]
pub(super) struct Surface {
    pub(super) packed: Box<[SkinBind]>,
}

impl Surface {
    fn from_depths(depths: &[[f32; 2]]) -> Option<Self> {
        let mut packed = vec![
            SkinBind {
                inverse_bind: [[0.0; 4]; 4],
                joint: [0; 4]
            };
            BLOCKS
        ];
        let mut count = 0;
        for (i, depths) in depths.iter().enumerate() {
            let [back, front] = depths.map(|d| (d / STEP).round() as u32);
            if back | front != 0 {
                count += 1;
            }
            packed[i / 16].inverse_bind[(i / 4) % 4][i % 4] = (back | (front << 12)) as f32;
        }
        (count >= 48).then(|| Self {
            packed: packed.into_boxed_slice(),
        })
    }

    // Mirror hair_live_depth in the vertex and ray tracing shaders. Coverage
    // blends into the fitted contact at the edge of a face or a hidden cut.
    fn sample(&self, p: Vec3, front: bool) -> (f32, f32) {
        let uv = Vec2::new(p.y, p.z) * 100.0 + ORIGIN;
        if !uv.is_finite() || uv.min_element() < 0.0 || uv.x >= (WIDTH - 1) as f32 || uv.y >= (HEIGHT - 1) as f32 {
            return (0.0, 0.0);
        }
        let t = uv.fract();
        let first = uv.y as usize * WIDTH + uv.x as usize;
        let mut sum = 0.0;
        let mut total = 0.0;
        for (k, w) in [
            (0, (1.0 - t.x) * (1.0 - t.y)),
            (1, t.x * (1.0 - t.y)),
            (WIDTH, (1.0 - t.x) * t.y),
            (WIDTH + 1, t.x * t.y),
        ] {
            let i = first + k;
            let bits = self.packed[i / 16].inverse_bind[(i / 4) % 4][i % 4] as u32;
            let q = (bits >> if front { 12 } else { 0 }) & 4095;
            if q > 0 {
                sum += w * q as f32;
                total += w;
            }
        }
        let edge = uv.min(Vec2::new((WIDTH - 1) as f32, (HEIGHT - 1) as f32) - uv).min_element();
        (
            STEP * sum / total.max(1e-5),
            smoothstep(0.2, 1.0, total) * smoothstep(0.0, 3.0, edge),
        )
    }

    // Guide feedback from the most recent completed pose, re-anchored to
    // this substep's chest. Rendering uses the current pose directly.
    pub(super) fn refine(&self, frame: ChestSurface, point: Vec3, front: bool, lock: f32, margin: f32, fallback: Vec3) -> Vec3 {
        if lock <= 0.25 {
            return fallback;
        }
        let p = frame.rotation.inverse() * (point - frame.origin);
        let (depth, coverage) = self.sample(p, front);
        let sign = if front { 1.0 } else { -1.0 };
        let weight = coverage * smoothstep(0.25, 0.9, lock) * smoothstep(0.15, 0.55, depth / (p.y.abs() + 0.001));
        if weight <= 0.0 {
            return fallback;
        }
        let normal = frame.rotation * (Vec3::X * sign);
        let travel = super::hair_chest::soft_ramp(depth + margin - sign * p.x, 0.003).min(0.24);
        let tangent = fallback - normal * fallback.dot(normal);
        fallback.lerp(normal * travel + tangent.clamp_length_max(0.24 * travel), weight)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::avatar::AvatarLibrary;
    use aurora_assets::MeshFace;

    fn wall(x: f32) -> MeshFace {
        MeshFace {
            positions: vec![[x, -0.16, -0.25], [x, 0.16, -0.25], [x, 0.16, 0.22], [x, -0.16, 0.22]],
            indices: vec![0, 1, 2, 0, 2, 3],
            joints: vec![[0, 1, 0, 0]; 4],
            weights: vec![[0.25, 0.75, 0.0, 0.0]; 4],
            normals: vec![],
            uvs: vec![],
            normalized_scale: None,
        }
    }

    #[test]
    fn hair_live_pose_tracks_blended_triangles_skips_hidden_faces_and_preserves_history() {
        let library = AvatarLibrary::load();
        let rig = &library.rig;
        let skin = SkinInfo {
            joint_names: vec!["mChest".into(), "LEFT_PEC".into()],
            inverse_bind: vec![Mat4::IDENTITY; 2],
            bind_shape: Mat4::IDENTITY,
            ..Default::default()
        };
        let faces = [wall(-0.085), wall(0.10), wall(0.17)];
        let cached = SampledChestMesh::decoded(&faces, false);
        assert!(cached.detail.is_empty());
        let mesh = SampledChestMesh::decoded(&faces, true);
        assert!(LiveMesh::collect(rig, [(&skin, &mesh, 7)].into_iter()).is_none());
        let body = LiveMesh::collect(rig, [(&skin, &mesh, 4)].into_iter()).unwrap();
        let chest = ChestSurface {
            origin: Vec3::new(0.2, -0.3, 1.25),
            rotation: glam::Quat::from_rotation_z(0.8),
            radii: [Vec3::ONE; 3],
            center: [Vec3::ZERO; 3],
        };
        let root = Mat4::from_rotation_translation(chest.rotation, chest.origin);
        let mut palette = vec![root.to_cols_array_2d(); rig.len()];
        let rest = body.pose(&palette, chest).unwrap();
        palette[rig.names["LEFT_PEC"]] = (root * Mat4::from_translation(Vec3::X * 0.04)).to_cols_array_2d();
        let moved = body.pose(&palette, chest).unwrap();
        let p = Vec3::new(0.09, 0.027, -0.043);
        for (grid, front, expected) in [
            (&rest, true, 0.10),
            (&rest, false, 0.085),
            (&moved, true, 0.13),
            (&moved, false, 0.055),
        ] {
            let (d, w) = grid.sample(p, front);
            assert!((d - expected).abs() < STEP && w > 0.999, "d={d} w={w}");
        }
        let tip = chest.origin + chest.rotation * p;
        let pushed = moved.refine(chest, tip, true, 1.0, 0.002, Vec3::ZERO);
        assert!(pushed.distance(chest.rotation * Vec3::X * 0.042) < STEP);
        assert_eq!(moved.refine(chest, tip + Vec3::Z * 0.7, true, 1.0, 0.002, Vec3::Y), Vec3::Y);
        let mut binds = crate::scene::skin_binds::SkinBinds::default();
        let first = binds.write_live_surface(&rest, rig);
        let second = binds.write_live_surface(&moved, rig);
        assert_eq!(second - first, BLOCKS as u32);
        let offset = (37 * WIDTH + 24) / 16;
        assert_ne!(
            binds.list()[first as usize - 1 + offset].inverse_bind,
            binds.list()[second as usize - 1 + offset].inverse_bind
        );
        assert_eq!(binds.write_live_surface(&rest, rig), first);
        palette[rig.names["mChest"]] = Mat4::NAN.to_cols_array_2d();
        assert!(body.pose(&palette, chest).is_none());
    }

    #[test]
    fn hair_live_caps_cost_of_overlapping_large_triangles() {
        let library = AvatarLibrary::load();
        let rig = &library.rig;
        let skin = SkinInfo {
            joint_names: vec!["mChest".into(), "LEFT_PEC".into()],
            inverse_bind: vec![Mat4::IDENTITY; 2],
            bind_shape: Mat4::IDENTITY,
            ..Default::default()
        };
        let mut face = wall(0.10);
        face.indices = face.indices.repeat(128);
        let mesh = SampledChestMesh::decoded(&[face], true);
        let body = LiveMesh::collect(rig, [(&skin, &mesh, 0)].into_iter()).unwrap();
        let chest = ChestSurface {
            origin: Vec3::ZERO,
            rotation: glam::Quat::IDENTITY,
            center: [Vec3::ZERO; 3],
            radii: [Vec3::ONE; 3],
        };
        assert!(body.pose(&vec![Mat4::IDENTITY.to_cols_array_2d(); rig.len()], chest).is_none());
    }
}
