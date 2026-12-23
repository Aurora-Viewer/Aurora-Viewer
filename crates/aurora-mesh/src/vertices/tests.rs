use super::*;
use crate::cpu::PATHS;

/// xorshift64*: the tests need no more.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 16
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn unit(&mut self) -> f32 {
        (self.next() & 0xff_ffff) as f32 / 16_777_216.0
    }

    /// Zeros of both signs, infinities, NaNs, subnormals, any bits, and plain numbers.
    fn odd(&mut self) -> f32 {
        match self.below(12) {
            0 => f32::from_bits(self.next() as u32),
            1 => 0.0,
            2 => -0.0,
            3 => f32::INFINITY,
            4 => f32::NAN,
            5 => f32::from_bits(self.next() as u32 & 0x807f_ffff),
            6 => (self.below(255) as f32 - 127.0) / 254.0,
            _ => self.unit() * 2.0 - 1.0,
        }
    }

    fn normal(&mut self) -> [f32; 3] {
        Vec3::from_array(std::array::from_fn(|_| self.unit() - 0.5))
            .normalize_or(Vec3::Z)
            .to_array()
    }
}

/// The same bits, or a NaN on both sides: which one of two NaNs an operation keeps is not the same on all processors.
fn same(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

fn compare(face: &MeshFace, bind: Option<Mat4>, from: (Vec3, Vec3)) {
    let mut a = from;
    let truth = plain(face, bind, &mut a.0, &mut a.1);
    let ready = bind.map(Bind::new);
    for path in PATHS.into_iter().filter(|p| p.supported()) {
        let (mut b, mut out) = (from, vec![]);
        let some = vertices_on(path, face, ready.as_ref(), &mut b.0, &mut b.1, &mut out);
        assert_eq!(some, truth.is_some(), "{path:?}");
        for (a, b) in [(a.0, b.0), (a.1, b.1)] {
            assert!(
                (0..3).all(|k| same(a[k], b[k])),
                "{path:?}, {} vertices, {bind:?}: box {a:?} against {b:?}",
                face.positions.len()
            );
        }
        let truth = truth.as_deref().unwrap_or_default();
        assert_eq!(truth.len(), out.len());
        for (i, (a, b)) in truth.iter().zip(&out).enumerate() {
            let good = a.normal == b.normal && (0..3).all(|k| same(a.pos[k], b.pos[k])) && a.uv.map(f32::to_bits) == b.uv.map(f32::to_bits);
            assert!(good, "{path:?}, vertex {i} of {}, {bind:?}: {a:?} against {b:?}", out.len());
        }
    }
}

fn binds() -> Vec<Option<Mat4>> {
    let of = |x: Vec3, y: Vec3, z: Vec3, t: Vec3| Some(Mat4::from_cols(x.extend(0.0), y.extend(0.0), z.extend(0.0), t.extend(1.0)));
    let t = Vec3::new(0.1, -0.2, 0.0);
    vec![
        None,
        of(Vec3::X, Vec3::Y, Vec3::Z, Vec3::ZERO),
        of(Vec3::X * 0.02, Vec3::Y * -3.0, Vec3::Z * 0.7, t),
        of(Vec3::X * 1.5, Vec3::Z * -0.9, Vec3::Y * 0.3, t),
        of(Vec3::Y * 1.5, Vec3::X * -0.9, Vec3::Z * 0.3, t),
        of(Vec3::Y * 1.5, Vec3::Z * -0.9, Vec3::X * 0.3, t),
        of(Vec3::X, Vec3::Y, Vec3::Z, Vec3::splat(-0.0)),
        of(Vec3::ZERO, Vec3::Y, Vec3::Z, t),
        Some(Mat4::from_scale_rotation_translation(
            Vec3::new(0.4, 1.1, 2.0),
            glam::Quat::from_rotation_x(0.7),
            t,
        )),
        Some(Mat4::from_cols_array(&[f32::NAN; 16])),
        Some(Mat4::from_cols_array(&[1e30; 16])),
    ]
}

#[test]
fn every_size_and_bind_shape() {
    let mut r = Rng(3);
    for n in (0..70).chain([255, 256, 257, 1000]) {
        let mut face = MeshFace {
            indices: vec![0; 3],
            ..MeshFace::default()
        };
        face.positions = (0..n).map(|_| std::array::from_fn(|_| r.unit() - 0.5)).collect();
        face.normals = (0..n).map(|_| r.normal()).collect();
        face.uvs = (0..n).map(|_| [r.unit(), r.unit()]).collect();
        for bind in binds() {
            compare(&face, bind, (Vec3::MAX, Vec3::MIN));
        }
    }
}

#[test]
fn hostile_floats_and_lengths() {
    let mut r = Rng(7);
    for _ in 0..30_000 {
        let n = r.below(40);
        let strange = [0, 1, 3, 20][r.below(4)];
        let mut float = |plain: f32| if r.below(20) < strange { r.odd() } else { plain };
        let mut triples: Vec<Vec<[f32; 3]>> = (0..2)
            .map(|_| (0..n).map(|i| [float(0.6), float(0.8 * (i % 2) as f32), float(0.1)]).collect())
            .collect();
        let mut face = MeshFace {
            indices: vec![0; 3],
            ..MeshFace::default()
        };
        face.uvs = (0..n).map(|_| [float(0.3), float(0.7)]).collect();
        let any = Mat4::from_cols_array(&std::array::from_fn(|_| float(0.5)));
        let from = (
            Vec3::new(float(0.0), float(-0.0), float(1.0)),
            Vec3::new(float(-0.0), float(0.0), float(-1.0)),
        );
        face.normals = triples.pop().unwrap_or_default();
        face.positions = triples.pop().unwrap_or_default();
        match r.below(12) {
            0 => face.normals.truncate(r.below(n + 1)),
            1 => face.uvs.truncate(r.below(n + 1)),
            2 => face.normals.push([1.0; 3]),
            3 => face.indices.truncate(r.below(3)),
            _ => {}
        }
        let binds = binds();
        let bind = if r.below(3) == 0 { Some(any) } else { binds[r.below(binds.len())] };
        compare(&face, bind, from);
    }
}

/// One component a hair from the middle of two codes, alone in its block so that no other one sends the block to the plain formula: what
/// the bounds on the errors promise.
#[test]
fn codes_next_to_the_rounding_ties() {
    let mut r = Rng(11);
    const N: usize = 1024;
    let scale = Vec3::new(1.7, 0.6, 1.2);
    let mut face = MeshFace {
        positions: vec![[1.0; 3]; N],
        uvs: vec![[0.0; 2]; N],
        indices: vec![0; 3],
        ..MeshFace::default()
    };
    for round in 0..1500 {
        face.normals = vec![[0.0, 0.0, 1.0]; N];
        let near_one = round % 3 == 0;
        for block in 0..N / 32 {
            let c = (r.below(254) as f64 - 126.5 + (f64::from(r.unit()) - 0.5) * 48.0 / 65536.0) / 127.0;
            let (rest, angle) = ((1.0 - c * c).max(0.0).sqrt(), f64::from(r.unit()) * std::f64::consts::TAU);
            let mut v = [c, rest * angle.cos(), rest * angle.sin()];
            v.rotate_right(r.below(3));
            let length = if near_one {
                1.0 + (f64::from(r.unit()) - 0.5) * 0.00045
            } else {
                (f64::from(r.unit()) * 40.0 - 20.0).exp2()
            };
            face.normals[32 * block + r.below(32)] = v.map(|c| (c * length) as f32);
        }
        compare(&face, (round % 3 == 2).then(|| Mat4::from_scale(scale)), (Vec3::MAX, Vec3::MIN));
    }
}

#[test]
fn nothing_to_draw_and_exact_capacity() {
    let (mut min, mut max) = (Vec3::ONE, Vec3::NEG_ONE);
    let mut face = MeshFace {
        positions: vec![[5.0; 3]; 9],
        indices: vec![0; 2],
        ..MeshFace::default()
    };
    assert!(vertices(&face, None, &mut min, &mut max).is_none());
    face.indices.push(0);
    face.positions = vec![[5.0; 3]; (1 << 16) + 1];
    assert!(vertices(&face, None, &mut min, &mut max).is_none());
    assert_eq!((min, max), (Vec3::ONE, Vec3::NEG_ONE));
    face.positions.pop();
    let v = vertices(&face, None, &mut min, &mut max).unwrap();
    assert_eq!((v.len(), v.capacity(), max), (1 << 16, 1 << 16, Vec3::splat(5.0)));
    // a vector kept from one face to the next
    let mut kept = v;
    face.positions.truncate(3);
    assert!(vertices_into(&face, None, &mut min, &mut max, &mut kept));
    assert_eq!((kept.len(), kept.capacity()), (3, 1 << 16));
}
