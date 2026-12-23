//! The tangents against the reference generator, on faces at the limits and on random ones, by every path of the processor.

mod common;

use aurora_mesh::MeshFace;
use aurora_mesh::tangents::{Scratch, Welded, generate, volume};
use aurora_mesh::vertex::{Vertex, pack_tangent, unpack_tangent};
use common::surfaces::{Rng, surface};
use common::tangents::{self, normal_of, split};
use common::{all_paths, alone};
use glam::{Mat4, Vec3};

fn bytes(v: &[Vertex]) -> &[u8] {
    bytemuck::cast_slice(v)
}

fn base(f: &MeshFace) -> Vec<Vertex> {
    let at = |v: &[[f32; 3]], i: usize| v.get(i).copied().unwrap_or_default();
    f.positions
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let normal = Vec3::from_array(at(&f.normals, i)).normalize_or_zero();
            Vertex::new(p, normal.to_array(), f.uvs.get(i).copied().unwrap_or_default())
        })
        .collect()
}

/// One normal and one uv per vertex, indices in range, and only numbers.
fn usable(f: &MeshFace) -> bool {
    let n = f.positions.len();
    let scale = Vec3::from_array(f.normalized_scale.unwrap_or([1.0; 3]));
    let scale = if scale.is_finite() && scale.min_element() > 0.0 {
        scale
    } else {
        Vec3::ONE
    };
    f.normals.len() == n
        && f.uvs.len() == n
        && f.indices.iter().all(|&i| usize::from(i) < n)
        && f.positions.iter().all(|&p| (Vec3::from_array(p) * scale).is_finite())
        && f.normals.as_flattened().iter().chain(f.uvs.as_flattened()).all(|x| x.is_finite())
}

/// Every path gives what the reference gives; answers it. The reference recurses once per corner of a fan: a large stack.
fn same(f: &MeshFace, bind: Option<Mat4>) -> Option<Welded> {
    let v = base(f);
    let truth = std::thread::scope(|s| {
        let work = std::thread::Builder::new().stack_size(1 << 28);
        work.spawn_scoped(s, || split(f, &v, bind))
            .expect("a thread")
            .join()
            .expect("the reference")
    });
    all_paths(|path| {
        let mut left = v.clone();
        let ours = generate(f, &mut left, bind, &mut Scratch::default());
        assert_eq!(truth.is_some(), ours.is_some(), "{path:?}");
        if let Some((a, b)) = truth.as_ref().zip(ours.as_ref()) {
            assert!(
                a.indices == b.indices && a.sources == b.sources && bytes(&a.vertices) == bytes(&b.vertices),
                "{path:?}"
            );
        } else if usable(f) {
            // No tangents of its own: the simpler ones.
            let mut simple = v.clone();
            tangents::volume(&mut simple, &f.indices);
            assert!(bytes(&left) == bytes(&simple), "{path:?}");
        } else {
            assert!(bytes(&left) == bytes(&v), "{path:?}");
        }
    });
    truth
}

fn grid(r: &mut Rng, vertices: usize) -> MeshFace {
    let mut f = MeshFace::default();
    for i in 0..vertices {
        let (x, y) = ((i % 256) as f32, (i / 256) as f32);
        f.positions.push([x, y, r.unit()]);
        f.normals.push([0.1, 0.2, 1.0]);
        f.uvs.push([x * 0.1, y * 0.1 + r.unit() * 0.01]);
    }
    f
}

#[test]
fn nothing_to_do() {
    let mut f = MeshFace::default();
    assert!(same(&f, None).is_some_and(|w| w.indices.is_empty()));
    f = grid(&mut Rng(1), 10);
    assert!(same(&f, None).is_some_and(|w| w.vertices.is_empty()));
    // Indices left over, in and out of range; a corner missing altogether.
    for left in [
        vec![0],
        vec![0, 9],
        vec![10],
        vec![0, 1, 2, 65_535],
        vec![0, 1, 2, 3, 4],
        vec![0, 1, 10],
    ] {
        f.indices = left;
        same(&f, None);
    }
    f.indices = vec![0, 1, 2];
    f.uvs.pop();
    assert!(same(&f, None).is_none());
}

#[test]
fn more_positions_than_indices_can_name() {
    let mut f = grid(&mut Rng(2), 70_000);
    f.indices = (0..20_000u16)
        .flat_map(|i| [i * 3, i * 3 + 1, i * 3 + 2])
        .chain([65_535, 65_534, 7])
        .collect();
    assert!(same(&f, None).is_some());
    f.positions[69_999][1] = f32::NAN;
    assert!(same(&f, None).is_none());
}

/// Triangles that share nothing, then pairs that share a vertex between two directions of the uvs: 5 vertices, 6 once split.
#[test]
fn around_65536_vertices() {
    for (vertices, pairs, most) in [
        (65_534, 0, 65_534),
        (65_534, 1, 65_535),
        (65_534, 2, 65_536),
        (65_534, 3, 0),
        (65_535, 1, 65_536),
        (65_535, 2, 0),
        (60_000, 9_000, 0),
    ] {
        let mut f = grid(&mut Rng(3), vertices);
        let mut at = 0;
        for _ in 0..pairs {
            let c = [0, 1, 2, 3, 4].map(|k| (at + k) as u16);
            at += 5;
            f.indices.extend([c[0], c[1], c[2], c[0], c[3], c[4]]);
            let i = c.map(usize::from);
            for (k, (p, uv)) in [
                ([0.0, 0.0], [0.0, 0.0]),
                ([1.0, 0.0], [1.0, 0.0]),
                ([1.0, 1.0], [1.0, 1.0]),
                ([-1.0, 0.0], [0.0, 1.0]),
                ([-1.0, -1.0], [1.0, 1.0]),
            ]
            .into_iter()
            .enumerate()
            {
                f.positions[i[k]] = [i[0] as f32 + p[0], p[1], 0.0];
                f.normals[i[k]] = [0.0, 0.0, 1.0];
                f.uvs[i[k]] = uv;
            }
        }
        while at + 3 <= vertices {
            f.indices.extend([at as u16, (at + 1) as u16, (at + 2) as u16]);
            at += 3;
        }
        // The one or two vertices left: a collapsed triangle each.
        for v in at..vertices {
            f.indices.extend([v as u16; 3]);
        }
        let w = same(&f, None);
        assert_eq!(w.map_or(0, |w| w.vertices.len()), most, "{vertices} {pairs}");
    }
}

/// Normals whose squared length is a subnormal number: what the rules take for a unit normal is far from one.
#[test]
fn normals_too_short_to_measure() {
    let mut f = MeshFace {
        positions: vec![[0.0, -2.0, 3.0], [1.0, -1.0, -1.0], [-2.0, -2.0, -3.0], [-1.0, 1.0, 0.0]],
        uvs: vec![[-2.0, -3.0], [-3.0, -1.0], [1.0, -2.0], [2.0, -2.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Default::default()
    };
    // (at 1e-22 this very face was wrong before such faces were left to the full rules)
    for power in 15..25 {
        let length = 10f32.powi(-power);
        f.normals = vec![[length, 0.0, 2.0 * length]; 4];
        assert!(same(&f, None).is_some());
    }
    f.normals = vec![[1e-22, 0.0, 2e-22]; 4];
    assert!(same(&f, None).is_some());
}

/// All the triangles around one point, on a disc or a cone, whole or not, with the uvs turning or not.
fn fan(n: usize, turning: bool, high: f32) -> MeshFace {
    let mut f = MeshFace::default();
    f.positions.push([0.0; 3]);
    f.normals.push([0.0, 0.0, 1.0]);
    f.uvs.push([0.0; 2]);
    for i in 0..n {
        let (y, x) = (i as f32 / n as f32 * core::f32::consts::TAU).sin_cos();
        f.positions.push([x, y, high]);
        f.normals.push([0.0, 0.0, 1.0]);
        f.uvs.push(if turning { [i as f32, 1.0] } else { [x, y] });
        f.indices.extend([0, i as u16 + 1, ((i + 1) % n) as u16 + 1]);
    }
    f
}
#[test]
fn large_fans() {
    for n in [8, 9, 31, 32, 33, 200, 1_000] {
        for turning in [false, true] {
            assert!(same(&fan(n, turning, 0.3), None).is_some());
        }
    }
    // Too deep for the reference.
    let mut s = Scratch::default();
    for (n, some) in [(2_040, true), (2_056, false), (60_000, false)] {
        let f = fan(n, true, 0.3);
        let _alone = alone();
        let (mut left, mut simple) = (base(&f), base(&f));
        let w = generate(&f, &mut left, None, &mut s);
        // The uvs turn all around: every corner needs the angular test, and 2,056 squared is past what is allowed.
        assert_eq!(w.is_some(), some, "{n}");
        if !some {
            tangents::volume(&mut simple, &f.indices);
            assert!(bytes(&left) == bytes(&simple), "{n}");
        }
    }
}

#[test]
fn more_triangles_than_a_count_holds() {
    let mut r = Rng(4);
    let mut f = grid(&mut r, 50_000);
    for i in 0..140_000 {
        let a = (i * 7 % 49_000) as u16;
        f.indices.extend(if i % 3 == 0 {
            [a, a + 1, a + 256]
        } else {
            [a + 1, a + 257, a + 256]
        });
    }
    assert!(same(&f, Some(Mat4::from_rotation_x(1.0))).is_some());
    // The same triangle again and again: one point with all the corners would need a square of comparisons in the black box.
    f.indices = (0..131_000)
        .flat_map(|i: u32| [0, 1 + (i % 40_000) as u16, 2 + (i % 40_000) as u16])
        .collect();
    generate(&f, &mut base(&f), None, &mut Scratch::default());
}

/// Vertices made for their hashes to be all the same (the two factors are those of the kernel).
#[test]
fn equal_hashes() {
    let (k0, k3) = (0x9e37_79b1u32, 0x27d4_eb2fu32);
    // The inverse of k3 modulo 2^32, by Newton's method.
    let inverse = (0..5).fold(k3, |x, _| x.wrapping_mul(2u32.wrapping_sub(k3.wrapping_mul(x))));
    let step = k0.wrapping_mul(inverse);
    let mut f = MeshFace::default();
    for i in 0..60_000u32 {
        let (x, u) = (1f32.to_bits() + i, 1f32.to_bits().wrapping_sub(i.wrapping_mul(step)));
        if f32::from_bits(u).abs() < 1e30 && u != 1 << 31 {
            f.positions.push([f32::from_bits(x), (i % 5) as f32 * 0.0, 2.0]);
            f.normals.push([0.0, 0.0, 1.0]);
            f.uvs.push([f32::from_bits(u), 0.5]);
        }
    }
    let n = f.positions.len();
    assert!(n > 40_000);
    let mut r = Rng(9);
    f.indices = (0..60_000).map(|_| r.below(n) as u16).collect();
    // Some really equal.
    for i in 0..100 {
        (f.positions[i], f.uvs[i]) = (f.positions[n - 1 - i], f.uvs[n - 1 - i]);
    }
    same(&f, None);
}

/// A scratch that has seen anything gives what a new one gives.
#[test]
fn a_used_scratch() {
    let mut used = Scratch::default();
    let mut r = Rng(11);
    for round in 0..300 {
        let n = 3 + r.below([10, 100, 3_000][round % 3]);
        let mut f = grid(&mut r, n);
        f.indices = (0..3 * r.below(2 * n)).map(|_| r.below(n) as u16).collect();
        let (a, b) = (
            generate(&f, &mut base(&f), None, &mut used),
            generate(&f, &mut base(&f), None, &mut Scratch::default()),
        );
        let (a, b) = (a.unwrap(), b.unwrap());
        assert!(a.indices == b.indices && a.sources == b.sources && bytes(&a.vertices) == bytes(&b.vertices));
    }
}

#[test]
fn random_surfaces() {
    let mut r = Rng(0x51ab_f00d);
    for round in 0..if cfg!(debug_assertions) { 600 } else { 3_000 } {
        let (f, bind) = surface(&mut r);
        assert!(same(&f, bind).is_some(), "{round}");
    }
}

/// The volume tangents, on faces whose coordinates often coincide, with indices past the vertices.
#[test]
fn volume_tangents() {
    let mut r = Rng(0x0101_4242);
    for round in 0..3_000 {
        let n = 1 + r.below(40);
        // Coarse at times: triangles without an area, uvs without one, null tangents.
        let coarse = r.chance(0.5);
        let mut number = |spread: f32| {
            let x = (r.unit() - 0.5) * spread;
            if coarse { x.round() } else { x }
        };
        let mut v: Vec<Vertex> = (0..n)
            .map(|_| {
                let normal = Vec3::new(number(4.0), number(4.0), number(4.0)).normalize_or_zero();
                Vertex::new(
                    [number(6.0), number(6.0), number(6.0)],
                    normal.to_array(),
                    [number(4.0), number(4.0)],
                )
            })
            .collect();
        let indices: Vec<u16> = (0..3 * r.below(60))
            .map(|_| r.below(n + usize::from(round % 4 == 0)) as u16)
            .collect();
        let mut plain = v.clone();
        volume(&mut v, &indices);
        tangents::volume(&mut plain, &indices);
        assert!(bytes(&v) == bytes(&plain), "{round}");
    }
}

/// A quad whose texture runs along +X and +Y, then mirrored.
#[test]
fn volume_tangents_follow_s_and_keep_the_mirror() {
    for (v_of, hand) in [([0.0, 0.0, 1.0, 1.0], 1.0), ([1.0, 1.0, 0.0, 0.0], -1.0)] {
        let at = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let mut quad: Vec<Vertex> = at
            .iter()
            .zip(v_of)
            .map(|(p, v)| Vertex::new([p[0], p[1], 0.0], [0.0, 0.0, 1.0], [p[0], v]))
            .collect();
        volume(&mut quad, &[0, 1, 2, 0, 2, 3]);
        for v in &quad {
            let (t, h) = unpack_tangent(v.normal).expect("a tangent");
            assert!(t.dot(Vec3::X) > 0.999 && h == hand, "{t} {h}");
        }
    }
}

#[test]
fn packed_tangents_come_back_within_a_step() {
    let normals = [
        Vec3::Z,
        -Vec3::Z,
        Vec3::X,
        Vec3::new(0.3, -0.5, 0.81),
        Vec3::new(-0.7, 0.1, -0.7),
        Vec3::new(0.0, 1.0, 0.0),
    ];
    for n in normals {
        let v = Vertex::new([0.0; 3], n.normalize().to_array(), [0.0; 2]);
        let packed = normal_of(&v).normalize();
        let (b, _) = packed.any_orthonormal_pair();
        for k in 0..360 {
            let a = (k as f32).to_radians();
            let t = glam::Quat::from_axis_angle(packed, a) * b;
            for hand in [1.0, -1.0] {
                let code = pack_tangent(v.normal, t.to_array(), hand);
                assert_ne!(code, 0);
                let mut w = v;
                w.normal[3] = code;
                let (back, h) = unpack_tangent(w.normal).expect("a tangent");
                assert_eq!(h, hand);
                assert!(back.dot(packed).abs() < 1e-5, "across the normal");
                let off = back.dot(t).clamp(-1.0, 1.0).acos().to_degrees();
                assert!(off <= 1.42, "{n} at {k}°: {off}° off");
            }
        }
    }
    assert_eq!(unpack_tangent([0, 0, 127, 0]), None);
}

/// Four or three vertices, and the same two triangles over and over: every pair is a fan that fails the angular test, or all the triangles
/// hold the last edge. What is looked up at the point has to be found, not looked for among all its corners.
#[test]
fn the_same_triangles_over_and_over() {
    let face = |at: &[[f32; 2]], uvs: &[[f32; 2]], indices: Vec<u16>| MeshFace {
        positions: at.iter().map(|p| [p[0], p[1], 0.0]).collect(),
        normals: vec![[0.0, 0.0, 1.0]; at.len()],
        uvs: uvs.to_vec(),
        indices,
        ..MeshFace::default()
    };
    let four = |n: usize| {
        face(
            &[[0.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [-2.0, 0.0]],
            &[[0.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [1.0, 0.0]],
            [0, 1, 2, 0, 3, 1].repeat(n),
        )
    };
    let three = |n: usize| {
        let halves = [[0, 1, 2].repeat(n), [0, 2, 1].repeat(n)].concat();
        face(&[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]], &[[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]], halves)
    };
    for n in [1, 2, 3, 20, 500] {
        assert!(same(&four(n), None).is_some());
        assert!(same(&three(n), None).is_some());
    }
    // As many as a face may have: hours, if each triangle looked at the others.
    let mut s = Scratch::default();
    let most = if cfg!(debug_assertions) { 1 << 17 } else { 1 << 19 };
    for f in [four(most), three(most)] {
        assert!(generate(&f, &mut base(&f), None, &mut s).is_some());
    }
}

/// Past the most triangles, a face has the volume tangents.
#[test]
fn too_many_triangles() {
    let mut f = MeshFace {
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        normals: vec![[0.0, 0.0, 1.0]; 3],
        uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
        indices: [0, 1, 2].repeat(1 << 20),
        ..MeshFace::default()
    };
    f.indices.extend([0, 1, 2]);
    let (mut left, mut simple) = (base(&f), base(&f));
    assert!(generate(&f, &mut left, None, &mut Scratch::default()).is_none());
    tangents::volume(&mut simple, &f.indices);
    assert!(bytes(&left) == bytes(&simple));
}

/// The last edges name many points that are ordinary otherwise, from the greatest number down.
#[test]
fn many_points_at_the_last_edges() {
    for n in [50usize, 400, 1_500] {
        let mut f = MeshFace::default();
        let mut r = Rng(n as u64);
        for i in 0..n {
            let a = i as f32 / n as f32 * std::f32::consts::TAU;
            f.positions.push([a.cos(), a.sin(), r.unit()]);
            f.normals.push([0.1, 0.2, 1.0]);
            f.uvs.push([r.unit(), r.unit()]);
        }
        f.positions.push([9.0, 9.0, 9.0]);
        f.normals.push([0.0, 0.0, 1.0]);
        f.uvs.push([0.5, 0.5]);
        let hub = n as u16;
        for turn in 0..2 {
            for i in (1..n as u16).rev() {
                f.indices.extend(if turn == 0 { [hub, i, i - 1] } else { [hub, i - 1, i] });
            }
        }
        same(&f, None);
    }
}
