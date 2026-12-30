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
    pelvis: usize,
    binds: Vec<(usize, Mat4)>,
    vertices: Vec<Vertex>,
    triangles: Vec<[usize; 3]>,
}

impl LiveMesh {
    // Resolve attachment joint aliases and the bind shape once. Meshes are
    // immutable until the hair/outfit signature changes.
    pub(super) fn collect<'a>(rig: &Rig, meshes: impl Iterator<Item = (&'a SkinInfo, &'a SampledChestMesh, u64)>) -> Option<Arc<Self>> {
        let mut mesh = Self {
            pelvis: rig.pelvis,
            ..Self::default()
        };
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
        // In an arched pose a ray in the chest frame can hit the hips behind
        // the waist. The outermost hit then carries up the back during smoothing.
        // Measure this fold relative to the chest, independent of world height.
        let pelvis = to_chest.transform_point3(Mat4::from_cols_array_2d(palette.get(self.pelvis)?).w_axis.truncate());
        let fold = smoothstep(0.14, 0.46, -pelvis.x / pelvis.length().max(0.10));
        Surface::from_depths(&depths, fold).map(Arc::new)
    }
}

#[derive(Debug)]
pub(super) struct Surface {
    pub(super) packed: Box<[SkinBind]>,
}

impl Surface {
    // One ray can see the top of a fold and the next ray its underside.
    // A strip has to bridge that step. Sweep a supporting slope outward
    // from each high sample instead of smoothing through the visible skin.
    // Carry distance to missing data in the same passes, so a hidden cut
    // hands contact back to the cached surface over several rows.
    fn support(depths: &[[f32; 2]]) -> (Vec<[f32; 2]>, Vec<[u8; 2]>) {
        let mut surface = depths.to_vec();
        for y in 1..HEIGHT - 1 {
            for x in 1..WIDTH - 1 {
                let i = y * WIDTH + x;
                for side in 0..2 {
                    let d = depths[i][side];
                    if d > 0.0 {
                        // Hair spans the last fraction of a cell above a
                        // steep ledge. Extend only the measured lip, never
                        // a previous extension, so it cannot grow each pass.
                        let top = depths[i - WIDTH][side].max(depths[i + WIDTH][side]);
                        let extra = (top - d - 0.008).clamp(0.0, 0.007);
                        surface[i][side] = d.max(top - 0.008 + extra);
                        continue;
                    }
                    // Bridge a narrow horizontal seam between adjoining
                    // panels only where both rims agree in depth.
                    if (2..HEIGHT - 2).contains(&y) {
                        let lower = if depths[i - WIDTH][side] > 0.0 { 1 } else { 2 };
                        let upper = if depths[i + WIDTH][side] > 0.0 { 1 } else { 2 };
                        let a = depths[i - lower * WIDTH][side];
                        let b = depths[i + upper * WIDTH][side];
                        if lower + upper <= 3 && a > 0.0 && b > 0.0 && (a - b).abs() <= 0.016 {
                            surface[i][side] = a + (b - a) * (lower as f32 / (lower + upper) as f32);
                        }
                    }
                }
            }
        }
        let mut fade: Vec<_> = surface.iter().map(|p| p.map(|d| if d > 0.0 { 0u8 } else { 15 })).collect();
        let mut relax = |i: usize, j: usize, limit: f32| {
            for side in 0..2 {
                if surface[i][side] > 0.0 {
                    surface[i][side] = surface[i][side].max(surface[j][side] - limit);
                }
                fade[i][side] = fade[i][side].max(fade[j][side].saturating_sub(3));
            }
        };
        // A centimetre between samples. Allow more curvature across the
        // chest than along the length of the hair.
        for y in 0..HEIGHT {
            let start = y * WIDTH;
            for i in start + 1..start + WIDTH {
                relax(i, i - 1, 0.0115);
            }
            for i in (start..start + WIDTH - 1).rev() {
                relax(i, i + 1, 0.0115);
            }
        }
        for i in WIDTH..WIDTH * HEIGHT {
            relax(i, i - WIDTH, 0.008);
        }
        for i in (0..WIDTH * (HEIGHT - 1)).rev() {
            relax(i, i + WIDTH, 0.008);
        }
        (surface, fade)
    }

    fn from_depths(depths: &[[f32; 2]], fold: f32) -> Option<Self> {
        if depths.len() != WIDTH * HEIGHT || depths.iter().filter(|p| p[0] > 0.0 || p[1] > 0.0).take(48).count() < 48 {
            return None;
        }
        let (surface, mut fade) = Self::support(depths);
        // Fade only the unreliable rear projection into the articulated fit.
        // Keep the nape and the entire front on their original live contacts.
        if fold > 0.0 {
            for (row, line) in fade.as_chunks_mut::<WIDTH>().0.iter_mut().enumerate() {
                let height = (row as f32 - ORIGIN.y) * 0.01;
                let lower = 1.0 - smoothstep(0.0, 0.14, height);
                for (col, pixel) in line.iter_mut().enumerate() {
                    let i = row * WIDTH + col;
                    // Also reject a slope propagated far above the measured skin.
                    // Ordinary seams and the first centimetre of support stay intact.
                    let spill = smoothstep(0.010, 0.035, surface[i][0] - depths[i][0]);
                    let mask = (fold * lower.max(spill) * 15.0).round() as u8;
                    pixel[0] = pixel[0].max(mask);
                }
            }
        }
        let mut packed = vec![
            SkinBind {
                inverse_bind: [[0.0; 4]; 4],
                joint: [0; 4]
            };
            BLOCKS
        ];
        for (i, depths) in surface.iter().enumerate() {
            let [back, front] = depths.map(|d| (d / STEP).round() as u32);
            let block = &mut packed[i / 16];
            block.inverse_bind[(i / 4) % 4][i % 4] = (back | (front << 12)) as f32;
            // Two four-bit fades per ray fit in the existing joint words.
            let [b, f] = fade[i].map(u32::from);
            block.joint[(i / 4) % 4] |= (b | (f << 4)) << (8 * (i % 4));
        }
        Some(Self {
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
                let fades = self.packed[i / 16].joint[(i / 4) % 4];
                let fade = (fades >> (8 * (i % 4) + 4 * usize::from(front))) & 15;
                let weight = w * (1.0 - fade as f32 / 15.0);
                sum += weight * q as f32;
                total += weight;
            }
        }
        let edge = uv.min(Vec2::new((WIDTH - 1) as f32, (HEIGHT - 1) as f32) - uv).min_element();
        (
            STEP * sum / total.max(1e-5),
            smoothstep(0.0, 1.0, total) * smoothstep(0.0, 4.0, edge),
        )
    }

    fn contact(&self, p: Vec3, front: bool, lock: f32) -> (f32, f32) {
        if lock <= 0.25 {
            return (0.0, 0.0);
        }
        let (depth, coverage) = self.sample(p, front);
        let weight = coverage * smoothstep(0.25, 0.9, lock) * smoothstep(0.15, 0.55, depth / (p.y.abs() + 0.001));
        (depth, weight)
    }

    // Leave covered front contacts to the live front pass. At the sides,
    // holes and cut edges keep the missing portion of the cached contact.
    pub(super) fn front_coverage(&self, frame: ChestSurface, point: Vec3, lock: f32) -> f32 {
        self.contact(frame.rotation.inverse() * (point - frame.origin), true, lock).1
    }

    // Guide feedback from the most recent completed pose, re-anchored to
    // this substep's chest. Rendering uses the current pose directly.
    pub(super) fn refine(&self, frame: ChestSurface, point: Vec3, front: bool, lock: f32, margin: f32, fallback: Vec3) -> Vec3 {
        let p = frame.rotation.inverse() * (point - frame.origin);
        let (depth, weight) = self.contact(p, front, lock);
        let sign = if front { 1.0 } else { -1.0 };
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

    #[test]
    fn live_hair_bridges_steps_in_both_directions_without_shaving_off_the_surface() {
        let mut grid = vec![[0.10, 0.105]; WIDTH * HEIGHT];
        let mid = 37 * WIDTH + 23;
        grid[mid] = [0.148, 0.185];
        grid[mid + 1] = [0.0; 2];
        for y in 0..HEIGHT {
            grid[y * WIDTH + 6][1] = 0.0;
        }
        let surface = Surface::from_depths(&grid, 0.0).unwrap();
        for side in [false, true] {
            let sample = |i: usize| {
                let uv = (Vec2::new((i % WIDTH) as f32, (i / WIDTH) as f32) - ORIGIN) * 0.01;
                surface.sample(Vec3::new(0.0, uv.x, uv.y), side)
            };
            let (peak, coverage) = sample(mid);
            assert!((peak - grid[mid][usize::from(side)]).abs() < STEP && coverage > 0.999);
            for (j, raw) in grid.iter().enumerate().take(mid + 9).skip(mid - 9) {
                let (d, _) = sample(j);
                assert!(d + STEP >= raw[usize::from(side)]);
                assert!((d - sample(j + 1).0).abs() < 0.0117);
                assert!((d - sample(j + WIDTH).0).abs() < 0.0082);
            }
        }
        let coverage = |x: f32| surface.sample(Vec3::new(0.0, (x - ORIGIN.x) * 0.01, 0.0), true).1;
        assert!(coverage(6.0) < 0.001 && coverage(11.0) > 0.999);
        for x in 6..11 {
            let delta = coverage(x as f32 + 1.0) - coverage(x as f32);
            assert!(delta > 0.0 && delta < 0.31);
        }
    }

    #[test]
    fn live_front_replaces_an_oversized_fit_only_where_it_has_coverage() {
        let mut grid = vec![[0.10, 0.15]; WIDTH * HEIGHT];
        for row in grid.as_chunks_mut::<WIDTH>().0 {
            row[12][1] = 0.0;
        }
        let surface = Surface::from_depths(&grid, 0.0).unwrap();
        let frame = ChestSurface {
            origin: Vec3::new(0.02, 0.01, 1.3),
            rotation: glam::Quat::from_rotation_y(0.42),
            center: [Vec3::ZERO; 3],
            radii: [Vec3::ZERO; 3],
        };
        let weight = |u, lock| {
            let p = frame.origin + frame.rotation * Vec3::new(0.12, (u - ORIGIN.x) * 0.01, 0.0);
            surface.front_coverage(frame, p, lock)
        };
        assert!(weight(23.0, 1.0) > 0.999);
        assert!(weight(23.0, 0.0) < 0.001);
        assert!(weight(12.0, 1.0) < 0.001);
        assert!((0.01..0.99).contains(&weight(14.0, 1.0)));
    }

    #[test]
    fn hair_live_support_catches_the_lip_and_spans_only_short_aligned_seams() {
        let mut grid = vec![[0.110, 0.105]; WIDTH * HEIGHT];
        let mid = 37 * WIDTH + 23;
        grid[mid][0] += 0.034;
        for x in 1..WIDTH - 1 {
            for y in [15, 16, 25, 26, 27] {
                grid[y * WIDTH + x] = [0.0; 2];
            }
            grid[17 * WIDTH + x][1] += 0.050;
        }
        let (support, fade) = Surface::support(&grid);
        // The edge can be anywhere between two samples. The lip should
        // stay within the two millimetre contact margin on either side.
        for i in [mid - WIDTH, mid + WIDTH] {
            assert!((support[i][0] - grid[mid][0]).abs() < 0.002);
        }
        for y in [15, 16] {
            let i = y * WIDTH + 23;
            assert!((support[i][0] - 0.110).abs() < 0.0001);
            assert_eq!(fade[i][0], 0);
            assert_eq!(support[i][1], 0.0);
        }
        assert_eq!(support[26 * WIDTH + 23], [0.0; 2]);
    }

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
    fn hair_live_pose_ignores_front_straps_and_back_panels_with_the_same_rig() {
        use crate::scene::{FaceDraw, ObjGpu, Pass, RiggedLayer, hair_chest::body_mask, tests::test_face};
        let library = AvatarLibrary::load();
        let rig = &library.rig;
        let skin = SkinInfo {
            joint_names: vec!["mChest".into(), "LEFT_PEC".into()],
            inverse_bind: vec![Mat4::IDENTITY; 2],
            bind_shape: Mat4::IDENTITY,
            ..Default::default()
        };
        let drawn = |te_index, bake| FaceDraw {
            te_index,
            layer: Some(RiggedLayer::new(bake, &uuid::Uuid::nil())),
            ..test_face(Pass::Opaque, false)
        };
        let mut g = ObjGpu::default();
        g.faces.extend([drawn(0, None), drawn(2, Some(19)), drawn(4, Some(42))]);
        assert!(body_mask(&g, false).is_none());
        g.faces.extend([drawn(1, Some(9)), drawn(3, Some(10))]);
        let mask = body_mask(&g, false).unwrap();
        assert_eq!(mask, !0b1010);
        let alone = SampledChestMesh::decoded(&[wall(0.10), wall(-0.085)], true);
        let mut layers = vec![wall(0.16), wall(0.10), wall(-0.15), wall(-0.085), wall(0.17)];
        layers.resize(65, wall(0.18));
        let dressed = SampledChestMesh::decoded(&layers, true);
        assert_eq!(SampledChestMesh::decoded(&layers, false).faces.len(), 64);
        let frame = ChestSurface {
            origin: Vec3::ZERO,
            rotation: glam::Quat::IDENTITY,
            radii: [Vec3::ONE; 3],
            center: [Vec3::ZERO; 3],
        };
        let mut palette = vec![Mat4::IDENTITY.to_cols_array_2d(); rig.len()];
        palette[rig.names["LEFT_PEC"]] = Mat4::from_translation(Vec3::X * 0.04).to_cols_array_2d();
        let pose = |mesh: &SampledChestMesh, hidden| {
            LiveMesh::collect(rig, [(&skin, mesh, hidden)].into_iter())
                .unwrap()
                .pose(&palette, frame)
                .unwrap()
        };
        let bare = pose(&alone, 0);
        let filtered = pose(&dressed, mask);
        let unfiltered = pose(&dressed, 0);
        for front in [true, false] {
            let p = Vec3::new(0.09, 0.027, -0.043);
            let expected = bare.sample(p, front);
            assert!(expected.1 > 0.99);
            assert_eq!(filtered.sample(p, front), expected);
            assert!(unfiltered.sample(p, front).0 > expected.0 + 0.04);
        }
    }

    #[test]
    fn hair_live_folded_hips_do_not_lift_the_upper_back() {
        let library = AvatarLibrary::load();
        let rig = &library.rig;
        let skin = SkinInfo {
            joint_names: vec!["mChest".into(), "LEFT_PEC".into()],
            inverse_bind: vec![Mat4::IDENTITY; 2],
            bind_shape: Mat4::IDENTITY,
            ..Default::default()
        };
        // The chest and raised hip both cover the lower rays. The highest hit
        // used to spread 14 cm of extra clearance into the middle of the back.
        let mut hip = wall(-0.30);
        for p in &mut hip.positions {
            p[2] = p[2].min(-0.16);
        }
        let mesh = SampledChestMesh::decoded(&[wall(-0.050), wall(0.115), hip], true);
        let body = LiveMesh::collect(rig, [(&skin, &mesh, 0)].into_iter()).unwrap();
        let chest = ChestSurface {
            origin: Vec3::new(0.2, -0.3, 1.25),
            rotation: glam::Quat::from_rotation_y(0.89),
            radii: [Vec3::ONE; 3],
            center: [Vec3::ZERO; 3],
        };
        let root = Mat4::from_rotation_translation(chest.rotation, chest.origin);
        let sample = |rear: f32| {
            let mut pal = vec![root.to_cols_array_2d(); rig.len()];
            pal[rig.pelvis] = (root * Mat4::from_translation(Vec3::new(-rear, 0.0, -0.19))).to_cols_array_2d();
            body.pose(&pal, chest).unwrap()
        };
        let straight = sample(0.0);
        let bent = sample(0.12);
        let p = Vec3::new(-0.052, 0.0, 0.0);
        let contact = |surface: &Surface| surface.refine(chest, root.transform_point3(p), false, 1.0, 0.002, Vec3::ZERO);
        assert!(contact(&straight).length() > 0.10);
        assert!(contact(&bent).length() < 0.001);
        assert_eq!(bent.sample(p, true), straight.sample(p, true));
        let nape = Vec3::Z * 0.16;
        assert!(bent.sample(nape, false).1 > 0.95);
        assert_eq!(bent.sample(nape, false), straight.sample(nape, false));
        let mut last = 1.0;
        for mm in 0..=120 {
            let confidence = sample(mm as f32 * 0.001).sample(p, false).1;
            assert!(confidence <= last && last - confidence < 0.105);
            last = confidence;
        }
        assert_eq!(last, 0.0);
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
