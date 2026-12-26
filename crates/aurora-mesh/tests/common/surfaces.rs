//! Random faces for the tests of the tangents and of the memory.
use aurora_mesh::MeshFace;
use glam::{Mat4, Quat, Vec3};

/// A small generator of the xorshift family, enough to vary tests.
pub struct Rng(pub u64);
impl Rng {
    pub fn draw(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub fn below(&mut self, n: usize) -> usize {
        ((self.draw() >> 32) as usize * n) >> 32
    }
    pub fn unit(&mut self) -> f32 {
        (self.draw() >> 40) as f32 / (1u64 << 24) as f32
    }
    pub fn chance(&mut self, p: f32) -> bool {
        self.unit() < p
    }
}

/// A surface with seams, mirrors, holes, edges of more than two triangles or collapsed triangles, in any proportions and pose.
pub fn surface(r: &mut Rng) -> (MeshFace, Option<Mat4>) {
    let (w, h) = (2 + r.below(12), 2 + r.below(12));
    let mut f = MeshFace::default();
    let (coarse, mirror, noise) = (r.chance(0.3), r.chance(0.5), r.unit() * r.unit());
    for i in 0..w * h {
        let (x, y) = ((i % w) as f32, (i / w) as f32);
        let u = if mirror { (x - w as f32 / 2.0).abs() } else { x };
        let mut jolt = || if coarse { r.below(2) as f32 } else { r.unit() * noise };
        f.positions.push([x + jolt(), y + jolt(), jolt()]);
        f.normals.push([jolt() - 0.2, jolt() - 0.2, 1.0]);
        f.uvs.push([(u + jolt()) * 0.25, (y + jolt()) * 0.25]);
    }
    for i in (0..w * (h - 1)).filter(|i| i % w + 1 < w) {
        f.indices.extend([i, i + 1, i + w, i + 1, i + w + 1, i + w].map(|i| i as u16));
    }
    let triangles = f.indices.len() / 3;
    for _ in 0..r.below(triangles) * usize::from(r.chance(0.4)) {
        let (a, b, k) = (3 * r.below(triangles), 3 * r.below(triangles), r.below(3));
        match r.below(4) {
            0 => (0..3).for_each(|k| f.indices.swap(a + k, b + k)),
            1 => f.indices[a + k] = f.indices[b],
            2 => f.indices.swap(a, a + 1),
            _ => f.positions[usize::from(f.indices[a])] = f.positions[usize::from(f.indices[b])],
        }
    }
    if r.chance(0.5) {
        f.normalized_scale = Some([0.1 + r.unit() * 3.0, 0.1 + r.unit(), 0.1 + r.unit() * 9.0]);
    }
    let pose = Quat::from_euler(glam::EulerRot::XYZ, r.unit() * 6.0, r.unit() * 6.0, r.unit() * 6.0);
    let bind = r
        .chance(0.4)
        .then(|| Mat4::from_scale_rotation_translation(Vec3::new(1.0, 0.5, -2.0), pose, Vec3::ONE));
    (f, bind)
}
