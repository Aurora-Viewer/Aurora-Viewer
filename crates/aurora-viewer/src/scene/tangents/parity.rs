//! Compare everything the GPU and skinning jobs see, including
//! first occurrence order and the mapping back to the original weights.

use super::{Layout, Vertex, frames, generate, reference::reference};
use aurora_assets::MeshFace;
use glam::{Mat4, Vec3};

/// Both solvers against the library, on every face: the fast one, which
/// most faces never leave, and the general one that takes the others.
fn check(f: &MeshFace, bind: Option<Mat4>) {
    let scale = Vec3::from_array(f.normalized_scale.unwrap_or([1.; 3]));
    let base: Vec<_> = f
        .positions
        .iter()
        .zip(&f.normals)
        .zip(&f.uvs)
        .map(|((&p, &n), &uv)| Vertex::new(p, n, uv))
        .collect();
    let mut expected = base.clone();
    let gold = reference(f, &mut expected, bind, scale);
    let general = |v: &mut [Vertex]| frames::build(f, v, bind).and_then(Layout::welded);
    let solvers: [&dyn Fn(&mut [Vertex]) -> Option<super::Welded>; 2] = [&|v| generate(f, v, bind), &general];
    for solve in solvers {
        let mut actual = base.clone();
        let result = solve(&mut actual);
        same(result.as_ref(), &actual, gold.as_ref(), &expected);
    }
}

fn same(result: Option<&super::Welded>, actual: &[Vertex], gold: Option<&super::Welded>, expected: &[Vertex]) {
    let compare = |a: &[Vertex], b: &[Vertex]| {
        assert_eq!(a.len(), b.len());
        for (i, (a, b)) in a.iter().zip(b).enumerate() {
            assert_eq!(a.pos.map(f32::to_bits), b.pos.map(f32::to_bits), "position {i}");
            assert_eq!(a.normal, b.normal, "normal or tangent {i}");
            assert_eq!(a.uv.map(f32::to_bits), b.uv.map(f32::to_bits), "UV {i}");
        }
    };
    compare(actual, expected);
    assert_eq!(result.is_some(), gold.is_some());
    if let (Some(a), Some(b)) = (result, gold) {
        assert_eq!(a.sources, b.sources);
        assert_eq!(a.indices, b.indices);
        compare(&a.vertices, &b.vertices);
    }
}

fn panel(width: u16, height: u16) -> MeshFace {
    let mut f = MeshFace {
        normalized_scale: Some([0.75, 1.8, 1.3]),
        ..Default::default()
    };
    for y in 0..height {
        for x in 0..width {
            let (u, v) = (f32::from(x) / f32::from(width - 1), f32::from(y) / f32::from(height - 1));
            f.positions.push([u, v, 0.12 * (6.0 * u + 2.0 * v).sin()]);
            f.normals.push([-0.6 * (6. * u + 2. * v).cos(), 0.1, 1.]);
            f.uvs.push([u + 0.07 * v, v]);
            if x + 1 < width && y + 1 < height {
                let i = y * width + x;
                f.indices.extend([i, i + 1, i + width + 1, i, i + width + 1, i + width]);
            }
        }
    }
    f
}

#[test]
fn disjoint_fans_reuse_only_identical_packed_codes() {
    let mut f = panel(9, 3);
    // Several disconnected groups, including a mirrored island,
    // share the central source. Reverse their first-use order too.
    f.indices = vec![13, 0, 1, 13, 1, 2, 13, 3, 4, 13, 5, 6, 13, 8, 7, 13, 25, 24, 13, 24, 23, 13, 20, 19];
    check(&f, None);
    f.indices.as_chunks_mut::<3>().0.reverse();
    check(&f, Some(Mat4::from_rotation_x(0.35)));
}

#[test]
fn pairs_and_disconnected_islands_preserve_seams() {
    let mut f = panel(8, 2);
    // Two independent quads, two triangles sharing only one vertex
    // and an isolated triangle. Revisit each orientation and winding.
    f.indices = vec![0, 1, 9, 0, 9, 8, 2, 3, 11, 2, 11, 10, 4, 5, 13, 4, 12, 6, 6, 7, 15];
    check(&f, None);
    f.indices.as_chunks_mut::<3>().0.reverse();
    check(&f, Some(Mat4::from_rotation_x(0.35)));
}

#[test]
fn strip_boundaries_and_disordered_faces() {
    for width in [5, 7, 9, 13, 14, 15, 16, 17, 18, 19, 20, 33] {
        check(&panel(width, 9), None);
        let mut f = panel(width, 8);
        check(&f, Some(Mat4::from_rotation_x(0.35)));
        f.indices.as_chunks_mut::<3>().0.reverse();
        for point in &mut f.uvs {
            point[0] = (point[0] - 0.43).abs();
        }
        check(&f, None);
    }
}

#[test]
fn duplicated_vertices_retain_their_sources() {
    let f = panel(17, 8);
    let mut soup = MeshFace::default();
    for &src in &f.indices {
        let i = usize::from(src);
        soup.positions.push(f.positions[i]);
        soup.normals.push(f.normals[i]);
        soup.uvs.push(f.uvs[i]);
        soup.indices.push(u16::try_from(soup.indices.len()).unwrap());
    }
    check(&soup, None);
}
#[test]
fn collapsed_corners_use_their_own_packed_normal() {
    // At an extreme upload scale opposite normals can both normalize
    // to zero in tangent space while remaining distinct on the GPU.
    let f = MeshFace {
        positions: vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 0.]],
        normals: vec![[0., 0., 1.], [0., 0., 1.], [0., 0., 1.], [0., 0., -1.]],
        uvs: vec![[0., 0.], [0., 1.], [1., 0.], [0., 0.]],
        indices: vec![0, 1, 2, 3, 0, 1],
        normalized_scale: Some([1., 1., 1e30]),
        ..Default::default()
    };
    check(&f, None);
}

#[test]
fn projection_underflow_keeps_the_reference_direction() {
    let mut f = MeshFace::default();
    for j in 0u16..4 {
        let y = 3. * f32::from(j);
        f.positions.extend([[0., y, 0.], [1e-30, y, 1.], [0., y + 1., 0.]]);
        f.normals.extend([[0., 0., 1.]; 3]);
        f.uvs.extend([[0., 0.], [0., 1.], [1., 0.]]);
        f.indices.extend([j * 3, j * 3 + 1, j * 3 + 2]);
    }
    check(&f, None);
}

#[test]
fn subnormal_projections_check_every_pair_in_the_fan() {
    let mut f = MeshFace {
        positions: vec![
            [0., 0., 0.],
            [1., 0., 0.],
            [0., -1., 0.],
            [-1e-24, -8.8e-23, -1.],
            [0., 1., 0.],
            [5., 5., 0.],
            [6., 5., 0.],
            [5., 6., 0.],
        ],
        normals: vec![[0., 0., 1.]; 8],
        uvs: vec![
            [0., 0.],
            [1., 0.],
            [0., 1.],
            [-1., 4.4e-23],
            [0., -1. / 3.],
            [0., 0.],
            [1., 0.],
            [0., 1.],
        ],
        indices: vec![0, 1, 2, 0, 2, 3, 0, 3, 4, 5, 6, 7],
        ..Default::default()
    };
    check(&f, None);
    // The last triangle fills the SIMD batch. Without it, use the scalar tail.
    f.indices.truncate(9);
    check(&f, None);
}

#[test]
fn rejects_invalid_components_in_all_lanes_and_tails() {
    let mut f = panel(5, 3);
    let base = vec![Vertex::new([0.; 3], [0., 0., 1.], [0.; 2]); f.positions.len()];
    let run = |f: &MeshFace| generate(f, &mut base.clone(), None);
    for id in 0..f.positions.len() {
        for x in [f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
            for k in 0..2 {
                let old = f.uvs[id][k];
                f.uvs[id][k] = x;
                assert!(run(&f).is_none());
                f.uvs[id][k] = old;
            }
            for k in 0..3 {
                let old = f.positions[id][k];
                f.positions[id][k] = x;
                assert!(run(&f).is_none());
                f.positions[id][k] = old;
                {
                    let old = f.normals[id][k];
                    f.normals[id][k] = x;
                    assert!(run(&f).is_none());
                    f.normals[id][k] = old;
                }
            }
        }
    }
    for i in 0..f.indices.len() {
        let old = f.indices[i];
        f.indices[i] = f.positions.len() as u16;
        assert!(run(&f).is_none());
        f.indices[i] = old;
    }
}

#[test]
fn singular_uvs_and_collapsed_faces_keep_their_own_sources() {
    let mut f = panel(5, 5);
    f.uvs.fill([0.; 2]);
    check(&f, None);
    f.positions.fill([0.; 3]);
    check(&f, None);
    let mut f = panel(7, 5);
    for j in (0..f.positions.len()).step_by(5) {
        f.positions[j] = f.positions[0];
        f.uvs[j] = f.uvs[0];
    }
    check(&f, None);
    f.indices[0] = u16::MAX;
    let mut base = vec![Vertex::default(); f.positions.len()];
    assert!(generate(&f, &mut base, None).is_none());
}

#[test]
fn panels_can_be_disconnected_duplicated_and_reversed() {
    for width in [2, 4, 5, 6, 8, 11, 14] {
        let mut f = MeshFace::default();
        for j in 0..4 {
            let mut slab = panel(width, 11 + j);
            let first = u16::try_from(f.positions.len()).unwrap();
            if j % 2 == 1 {
                for tri in slab.indices.as_chunks_mut::<3>().0 {
                    tri.swap(1, 2);
                }
            }
            for p in &mut slab.positions {
                p[0] += f32::from(j) * 2.;
            }
            f.positions.extend(slab.positions);
            f.normals.extend(slab.normals);
            f.uvs.extend(slab.uvs);
            f.indices.extend(slab.indices.into_iter().map(|idx| first + idx));
        }
        check(&f, Some(Mat4::from_rotation_x(0.35)));
        let last = f.positions.len() - 1;
        f.positions[last] = f.positions[0];
        f.normals[last] = f.normals[0];
        f.uvs[last] = f.uvs[0];
        check(&f, None);
    }
}

#[test]
fn high_valence_wraps_and_shared_edges() {
    let mut f = MeshFace::default();
    let count = 259_u16;
    f.positions.push([0., 0., 0.]);
    f.uvs.push([0., 0.]);
    for j in 0..count {
        let angle = f32::from(j) * std::f32::consts::TAU / f32::from(count);
        f.positions.push([angle.cos(), angle.sin(), 0.]);
        f.uvs.push([(angle * 3.).cos(), (angle * 3.).sin()]);
        f.indices.extend([0, j + 1, (j + 1) % count + 1]);
    }
    f.normals.resize(f.positions.len(), [0., 0., 1.]);
    check(&f, None);
    f.indices.extend_from_within(0..18);
    f.indices.extend([2, 1, 0, 2, 1, 0, 0, 1, 2]);
    check(&f, None);
}

#[test]
fn the_fast_fan_budget_never_changes_the_drawn_seams() {
    // At the centre the UV directions turn all the way around. Angular
    // tests exceed the fast kernel's work limit, even with 16-bit indices.
    use aurora_mesh::tangents::{Limit, Scratch, prepare};
    let count = 2056u16;
    let mut f = MeshFace::default();
    f.positions.push([0.0; 3]);
    f.uvs.push([0.0; 2]);
    for i in 0..count {
        let (y, x) = (f32::from(i) / f32::from(count) * std::f32::consts::TAU).sin_cos();
        f.positions.push([x, y, 0.3]);
        f.uvs.push([f32::from(i), 1.0]);
        f.indices.extend([0, i + 1, (i + 1) % count + 1]);
    }
    f.normals.resize(f.positions.len(), [0., 0., 1.]);
    let base: Vec<_> = (0..f.positions.len())
        .map(|i| Vertex::new(f.positions[i], f.normals[i], f.uvs[i]))
        .collect();
    assert!(matches!(prepare(&f, &base, None, &mut Scratch::default()), Err(Limit::Work)));
    assert!(generate(&f, &mut base.clone(), None).is_some(), "split by its seams all the same");
    check(&f, None);
}

/// The directions of the texture go around twice at the centre of the fan:
/// each of its corners has to be compared with all the others, whose number
/// is the only thing that grows here. The face keeps its vertices as they
/// are, each with a tangent of its own.
#[test]
fn a_fan_past_the_general_limit_has_the_tangents_of_its_vertices() {
    let fan = |count: u16| {
        let mut f = MeshFace::default();
        f.positions.push([0.0; 3]);
        f.uvs.push([0.0; 2]);
        for i in 0..count {
            let turn = f32::from(i) / f32::from(count) * std::f32::consts::TAU;
            f.positions.push([turn.cos(), turn.sin(), 0.3]);
            f.uvs.push([(2. * turn).cos(), (2. * turn).sin()]);
            f.indices.extend([0, i + 1, (i + 1) % count + 1]);
        }
        f.normals.resize(f.positions.len(), [0., 0., 1.]);
        let vertices: Vec<_> = (0..f.positions.len())
            .map(|i| Vertex::new(f.positions[i], f.normals[i], f.uvs[i]))
            .collect();
        (f, vertices)
    };
    let (f, base) = fan(60_000);
    let mut expected = base.clone();
    super::pack_volume_tangents(&mut expected, &f.indices);
    for direct in [false, true] {
        let mut vertices = base.clone();
        let layout = if direct {
            frames::build(&f, &mut vertices, None)
        } else {
            super::calculate(&f, &mut vertices, None)
        };
        assert!(matches!(layout, Some(Layout::Original)));
        assert!(vertices.iter().zip(&expected).all(|(a, b)| a.normal == b.normal));
        assert!(vertices.iter().all(|v| v.normal[3] != 0));
    }
    // Below the limit, the same fan is split like the library does (which
    // calls itself once for each corner: no larger, for its stack).
    let (f, _) = fan(1000);
    check(&f, None);
}

#[test]
fn dense_weld_buckets_never_discard_a_normal_or_a_weight_source() {
    let mut f = panel(19, 13);
    for j in (0..f.positions.len()).step_by(3) {
        f.positions[j] = [0.; 3];
        f.normals[j] = [j as f32 * 0.001, 0., 1.];
        f.uvs[j] = [0.; 2];
    }
    check(&f, None);
    for tri in f.indices.as_chunks_mut::<3>().0.iter_mut().step_by(7) {
        tri.rotate_left(1);
    }
    check(&f, Some(Mat4::from_scale(Vec3::new(-1., 0.05, 3.))));
}

#[test]
fn splitting_past_u16_packs_the_original_vertices() {
    // Two mirrored islands per panel. 49,158 sources need 65,544
    // welded vertices, so preserve the original index domain.
    let mut f = MeshFace::default();
    for panel in 0u16..8193 {
        for x in 0u16..3 {
            for y in 0u16..2 {
                f.positions.push([f32::from(3 * panel + x), f32::from(y), 0.]);
                f.normals.push([0., 0., 1.]);
                f.uvs.push([f32::from(x % 2), f32::from(y)]);
            }
        }
        f.indices.extend([0, 2, 3, 0, 3, 1, 2, 4, 5, 2, 5, 3].map(|v| 6 * panel + v));
    }
    let mut verts: Vec<_> = (0..f.positions.len())
        .map(|i| Vertex::new(f.positions[i], f.normals[i], f.uvs[i]))
        .collect();
    let mut expected = verts.clone();
    super::reference::reference_volume(&mut expected, &f.indices);
    assert!(generate(&f, &mut verts, None).is_none());
    assert!(verts.iter().zip(&expected).all(|(a, b)| a.normal == b.normal));
}

#[test]
fn almost_opposite_directions_straddle_the_common_axis_threshold() {
    // At small enough angles the dot product rounds to -1. Sharing
    // just the sign of a tiny component is not a sufficient test.
    for y in [0., f32::MIN_POSITIVE, 0.00001, 0.0005, 0.015624, 0.015626, 0.02] {
        let mut f = MeshFace {
            positions: vec![
                [0., 0., 0.],
                [1., y, 0.],
                [0., 1., 0.],
                [1., -y, 0.],
                [2., 0., 0.],
                [3., 0., 0.],
                [2., 1., 0.],
                [3., 1., 0.],
            ],
            normals: vec![[0., 0., 1.]; 8],
            uvs: vec![[0., 0.], [1., 0.], [0., 1.], [-1., 0.], [0., 0.], [1., 0.], [0., 1.], [1., 1.]],
            indices: vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 6, 5, 7],
            ..Default::default()
        };
        for _ in 0..2 {
            for _ in 0..4 {
                check(&f, None);
                f.indices.rotate_left(3);
            }
            for uv in &mut f.uvs {
                uv.swap(0, 1);
            }
        }
        f.indices.truncate(6);
        check(&f, Some(Mat4::from_rotation_z(0.7)));
    }
}

#[test]
fn alternate_and_mixed_grid_diagonals_preserve_corner_order() {
    for width in [2, 3, 4, 5, 9, 17] {
        for pattern in 0..3 {
            let mut f = panel(width, 10);
            for quad in f.indices.as_chunks_mut::<6>().0 {
                let a = quad[0];
                if pattern == 0 || pattern == 1 + (a / width + a % width) % 2 {
                    let b = a + width;
                    *quad = [a, a + 1, b, b, a + 1, b + 1];
                }
            }
            check(&f, None);
            let last = f.positions.len() - 1;
            f.positions[last] = f.positions[last - 1];
            f.positions[1] = f.positions[0];
            check(&f, Some(Mat4::from_rotation_x(0.35)));
            // The first two points can now weld. The ordinary path must
            // handle the shared endpoint and its collapsed triangles.
            f.uvs[1] = f.uvs[0];
            f.normals[1] = f.normals[0];
            check(&f, None);
        }
    }
}

#[test]
fn a_collapsed_quad_can_still_reuse_grid_points() {
    for width in [2, 4, 9] {
        let mut f = panel(width, 10);
        let last = f.positions.len() - 1;
        f.positions[last] = f.positions[last - 1];
        check(&f, Some(Mat4::from_rotation_z(-0.15)));
        f.positions[1] = f.positions[0];
        check(&f, None);
    }
}

#[test]
fn last_possible_source_is_still_addressable() {
    let mut f = panel(4, 4);
    for id in f.positions.len()..=u16::MAX as usize {
        f.positions.push([id as f32, 0., 0.]);
        f.normals.push([0., 0., 1.]);
        f.uvs.push([id as f32, 1.]);
    }
    f.indices.extend([0, 5, u16::MAX]);
    check(&f, None);
}
