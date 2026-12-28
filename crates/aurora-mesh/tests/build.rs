//! What the GPU draws of a face, checked against what the rules say of shapes simple enough to know the answer.

use aurora_mesh::build::{Bounds, Builder, Geometry, Shared};
use aurora_mesh::cpu::{self, PATHS};
use aurora_mesh::{MeshFace, vertex};
use glam::{Mat4, Vec3};

/// A quad in the XY plane, its texture along +X and +Y.
fn quad() -> MeshFace {
    MeshFace {
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
        normals: vec![[0.0, 0.0, 1.0]; 4],
        uvs: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..Default::default()
    }
}

fn made(face: &MeshFace, shared: &Shared) -> Geometry {
    Builder::default()
        .face(face, shared, &mut Bounds::default(), true)
        .expect("a face to draw")
}

fn tangent(g: &Geometry, i: u16) -> (Vec3, f32) {
    vertex::unpack_tangent(g.vertices[usize::from(i)].normal).expect("a tangent")
}

#[test]
fn a_plane_has_the_tangent_of_its_texture() {
    let g = made(&quad(), &Shared::default());
    assert_eq!(g.vertices.len(), 4, "no split on one island");
    assert!(g.skin.is_none());
    for i in 0..4 {
        let (t, hand) = tangent(&g, i);
        assert!(t.dot(Vec3::X) > 0.999, "{t}");
        assert_eq!(hand, 1.0);
    }
}

#[test]
fn a_mirrored_texture_splits_the_shared_edge() {
    let mut face = quad();
    face.positions.extend([[2.0, 0.0, 0.0], [2.0, 1.0, 0.0]]);
    face.normals.extend([[0.0, 0.0, 1.0]; 2]);
    face.uvs.extend([[0.0, 0.0], [0.0, 1.0]]);
    face.indices.extend([1, 4, 5, 1, 5, 2]);
    face.joints = (0..6).map(|i| [i, 0, 0, 0]).collect();
    face.weights = vec![[1.0, 0.0, 0.0, 0.0]; 6];
    let map: Vec<u8> = (10..16).collect();
    let g = made(&face, &Shared::new(None, Some(&map)));
    assert_eq!(g.vertices.len(), 8, "the shared edge splits");
    let skin = g.skin.as_ref().expect("a rigged mesh");
    for tri in g.indices.as_chunks::<3>().0 {
        let first = tri.iter().all(|&i| g.vertices[usize::from(i)].pos[0] <= 1.0);
        for &i in tri {
            assert_eq!(tangent(&g, i).1, if first { 1.0 } else { -1.0 });
            // the record follows its vertex through the split
            let from = face
                .positions
                .iter()
                .position(|p| *p == g.vertices[usize::from(i)].pos)
                .expect("a source");
            assert_eq!(skin[usize::from(i)].joints[0], map[from]);
            assert_eq!(skin[usize::from(i)].weights, [u16::MAX, 0, 0, 0]);
        }
    }
}

#[test]
fn tangents_are_found_in_the_upload_proportions() {
    // s = x, t = x + y: dP/ds with t held is (1, -1); stretched 4:1 it is (4, -1), which the scale brings back to (16, -1)
    let mut face = quad();
    face.uvs = vec![[0.0, 0.0], [1.0, 1.0], [1.0, 2.0], [0.0, 1.0]];
    let t = tangent(&made(&face, &Shared::default()), 0).0;
    assert!(t.dot(Vec3::new(1.0, -1.0, 0.0).normalize()) > 0.999, "{t}");
    face.normalized_scale = Some([4.0, 1.0, 1.0]);
    let t = tangent(&made(&face, &Shared::default()), 0).0;
    assert!(t.dot(Vec3::new(16.0, -1.0, 0.0).normalize()) > 0.999, "{t}");
}

#[test]
fn a_face_without_texture_coordinates_keeps_its_vertices() {
    let mut face = quad();
    face.uvs.clear();
    let g = made(&face, &Shared::default());
    assert_eq!((g.vertices.len(), g.indices.len()), (4, 6));
    assert!(g.vertices.iter().all(|v| vertex::unpack_tangent(v.normal).is_none()));
}

#[test]
fn nothing_to_draw_leaves_the_box_alone() {
    let mut bounds = Bounds::default();
    let mut builder = Builder::default();
    assert!(builder.face(&MeshFace::default(), &Shared::default(), &mut bounds, true).is_none());
    assert!(bounds.min.x > bounds.max.x);
    builder
        .face(
            &quad(),
            &Shared::new(Some(Mat4::from_scale(Vec3::splat(2.0))), None),
            &mut bounds,
            true,
        )
        .expect("a face");
    assert_eq!((bounds.min, bounds.max), (Vec3::ZERO, Vec3::new(2.0, 2.0, 0.0)));
}

/// A wavy sheet with seams and mirrored parts, rigged.
fn sheet(side: u16, seed: u32) -> MeshFace {
    let mut face = MeshFace::default();
    let mut x = seed | 1;
    let mut random = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        (x >> 8) as f32 / (1 << 24) as f32
    };
    for y in 0..side {
        for x in 0..side {
            let (u, v) = (f32::from(x), f32::from(y));
            face.positions.push([u, v, random()]);
            face.normals
                .push(Vec3::new(random() - 0.5, random() - 0.5, 1.0).normalize().to_array());
            face.uvs.push([if x % 7 < 4 { u } else { -u }, v]);
            face.joints.push([x as u8, y as u8, 3, 200]);
            face.weights.push([0.5, 0.25, 0.25, 0.0]);
            if x > 0 && y > 0 && random() < 0.9 {
                let i = y * side + x;
                face.indices.extend([i - side - 1, i - side, i - 1, i - 1, i - side, i]);
            }
        }
    }
    face
}

/// A corner that is not a number, which nothing draws, takes no other one out of the box: neither those of its face nor those of the
/// faces before it.
#[test]
fn a_lost_corner_leaves_the_others_in_the_box() {
    let mut lost = sheet(9, 5);
    lost.positions[40][1] = f32::NAN;
    for path in PATHS {
        cpu::force(Some(path));
        let (mut all, mut sound) = (Bounds::default(), Bounds::default());
        for face in [&sheet(17, 1), &lost, &sheet(3, 2)] {
            let mut face = face.clone();
            let shared = Shared::default();
            Builder::default().face(&face, &shared, &mut all, true).expect("a face");
            for p in &mut face.positions {
                p[1] = if p[1].is_nan() { 0.0 } else { p[1] };
            }
            Builder::default().face(&face, &shared, &mut sound, true).expect("a face");
        }
        assert_eq!((all.min, all.max), (sound.min, sound.max), "{path:?}");
    }
    cpu::force(None);
}

/// Every path of the processor, a kept builder or a new one, in one call or in two: the same bytes.
#[test]
fn every_way_gives_the_same_geometry() {
    let map: Vec<u8> = (0..60).rev().collect();
    let bind = Mat4::from_scale_rotation_translation(Vec3::new(1.0, -2.0, 0.5), glam::Quat::from_rotation_x(0.3), Vec3::ONE);
    let bytes = |g: &Geometry| {
        let skin: Vec<u8> = bytemuck::cast_slice(g.skin.as_deref().unwrap_or_default()).to_vec();
        (bytemuck::cast_slice::<_, u8>(&g.vertices).to_vec(), g.indices.clone(), skin)
    };
    let mut kept = Builder::default();
    for (n, side) in [2u16, 3, 5, 9, 17, 40, 130].into_iter().enumerate() {
        let face = sheet(side, 77 + n as u32);
        for shared in [Shared::default(), Shared::new(Some(bind), Some(&map))] {
            cpu::force(Some(cpu::Path::Portable));
            let (mut bounds, truth) = (Bounds::default(), bytes(&made(&face, &shared)));
            let mut two = Builder::vertices(&face, &shared, &mut bounds).expect("a face");
            assert!(bytes(&kept.finish(&face, &mut two, &shared, true)) == truth, "two calls, {side}");
            for path in PATHS {
                cpu::force(Some(path));
                let mut b = Bounds::default();
                let g = kept.face(&face, &shared, &mut b, true).expect("a face");
                assert!(bytes(&g) == truth, "{path:?}, {side}");
                assert_eq!((b.min, b.max), (bounds.min, bounds.max));
            }
            cpu::force(None);
        }
    }
}
