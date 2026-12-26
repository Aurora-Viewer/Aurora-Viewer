// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] llmath/llvolume.cpp, llmath/llvolume.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/app_settings/shaders/class1/avatar/objectSkinV.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The vertex and the skinning record of the GPU, as the renderer and its shaders read them.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

/// 24-byte vertex used by every mesh (prims, meshes, avatars, terrain).
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Default)]
pub struct Vertex {
    pub pos: [f32; 3],
    /// snorm8 normal; `w` carries extra data: the tangent of an object's
    /// vertex ([`pack_tangent`]), the handedness of the terrain's frame.
    pub normal: [i8; 4],
    pub uv: [f32; 2],
}

impl Vertex {
    #[inline]
    pub fn new(pos: [f32; 3], n: [f32; 3], uv: [f32; 2]) -> Vertex {
        Vertex {
            pos,
            normal: [pack_snorm(n[0]), pack_snorm(n[1]), pack_snorm(n[2]), 0],
            uv,
        }
    }
}

#[inline]
pub fn pack_snorm(v: f32) -> i8 {
    if !v.is_finite() {
        return 0;
    }
    // Keep the half step as in pack_skin_weight. Arithmetic right shift
    // already rounds odd negative values away from zero.
    let twice = (v.clamp(-1.0, 1.0) * 254.0) as i32;
    ((twice + i32::from(twice >= 0)) >> 1) as i8
}

/// Steps of a packed tangent's angle around its normal.
const TANGENT_STEPS: f32 = 127.0;

#[inline]
fn tangent_step(angle: f32) -> i32 {
    // atan2 lies in [-PI, PI]. A single addition wraps a negative
    // angle. Keep the original division and round the nonnegative
    // step at the same half threshold as pack_skin_weight.
    let turn = if angle < 0.0 { angle + std::f32::consts::TAU } else { angle };
    let twice = (turn / std::f32::consts::TAU * (2.0 * TANGENT_STEPS)) as i32;
    ((twice + 1) >> 1) % TANGENT_STEPS as i32
}

/// The normal a vertex shader reads from a snorm8 normal, unit length.
fn unpacked_normal(normal: [i8; 4]) -> Option<Vec3> {
    let n = Vec3::new(normal[0] as f32, normal[1] as f32, normal[2] as f32) / 127.0;
    n.max(Vec3::splat(-1.0)).try_normalize()
}

/// Whether the normal of every corner is that of the triangles it belongs to:
/// a flat face, or one with hard edges. Not the smooth normals of a curved
/// surface, nor those plants are often given (all up, or out of the crown's
/// middle), which do not tell how their cards stand.
pub fn own_normals(vertices: &[Vertex], indices: &[u16]) -> bool {
    // the sine left to a normal's 8 bits (about a degree), and the step of a
    // mesh asset's positions, 16 bits over the unit box
    const OFF: f32 = 0.02;
    const STEP: f32 = 3e-5;
    let corner = |i: u16| {
        let v = vertices.get(usize::from(i))?;
        Some((Vec3::from_array(v.pos), unpacked_normal(v.normal)?))
    };
    // (most curved faces are told by their first triangle)
    !indices.is_empty()
        && indices.as_chunks::<3>().0.iter().all(|t| {
            let [Some(a), Some(b), Some(c)] = t.map(corner) else {
                return false;
            };
            // its longest side and the height over it: the two ways across
            // it, however thin it is (the sides of a sliver are all one way)
            let (mut side, mut other) = (b.0 - a.0, c.0 - a.0);
            for (p, q, r) in [(b, c, a), (c, a, b)] {
                if (q.0 - p.0).length_squared() > side.length_squared() {
                    (side, other) = (q.0 - p.0, r.0 - p.0);
                }
            }
            let height = other - side * (other.dot(side) / side.length_squared().max(f32::MIN_POSITIVE));
            [side, height].into_iter().all(|across| {
                let most = OFF * across.length() + STEP;
                [a.1, b.1, c.1].into_iter().all(|n| across.dot(n).abs() <= most)
            })
        })
}

/// Two unit axes across `n` (Duff et al. 2017, "Building an Orthonormal
/// Basis, Revisited"); object.wgsl vertex_tangent builds the same pair.
fn tangent_basis(n: Vec3) -> (Vec3, Vec3) {
    let s = if n.z >= 0.0 { 1.0 } else { -1.0 };
    let a = -1.0 / (s + n.z);
    let b = n.x * n.y * a;
    (
        Vec3::new(1.0 + s * n.x * n.x * a, s * b, -s * n.x),
        Vec3::new(b, s + n.y * n.y * a, -n.y),
    )
}

/// A vertex tangent in one byte, the `w` of the packed `normal`: the
/// tangent's angle around the normal, in 127 steps (1.4° at most off), and
/// its handedness as the sign (`hand` < 0: the bitangent is -cross(N, T),
/// a mirrored texture). 0 is no tangent (normal maps on the per-pixel frame
/// of perturb_normal). The tangent is taken across the packed normal, the
/// one the vertex shader reads; the Legacy Viewer's are across theirs
/// (LLCalculateTangentArray, MikkTSpace), so the vertex keeps its 24 bytes
/// for what a 16-byte float tangent tells.
pub fn pack_tangent(normal: [i8; 4], t: [f32; 3], hand: f32) -> i8 {
    let Some(n) = unpacked_normal(normal) else {
        return 0;
    };
    let t = Vec3::from_array(t);
    if !t.is_finite() {
        return 0;
    }
    let (b1, b2) = tangent_basis(n);
    let (x, y) = (t.dot(b1), t.dot(b2));
    let angle = if x * x + y * y > 1e-12 { y.atan2(x) } else { 0.0 };
    let code = (tangent_step(angle) + 1) as i8;
    if hand < 0.0 { -code } else { code }
}

/// The tangent and handedness of [`pack_tangent`], as object.wgsl
/// vertex_tangent reads them; `None` without one.
pub fn unpack_tangent(normal: [i8; 4]) -> Option<(Vec3, f32)> {
    let code = normal[3].max(-127);
    if code == 0 {
        return None;
    }
    let n = unpacked_normal(normal)?;
    let (b1, b2) = tangent_basis(n);
    let angle = (code.unsigned_abs() - 1) as f32 * (std::f32::consts::TAU / TANGENT_STEPS);
    Some((b1 * angle.cos() + b2 * angle.sin(), if code < 0 { -1.0 } else { 1.0 }))
}

/// Per-vertex skinning data (parallel stream): 4 joint indices and 4
/// normalized 16-bit weights. The Legacy Viewer sends its weights to the
/// GPU as floats (LLVolumeFace's weight4, objectSkinV.glsl): 8 bits are not
/// enough there, because bodies that drive long bone position offsets with
/// very small weights turn each 1/255 step into millimetres of movement and
/// the surface terraces (#2372). Terrain uses this same stream for its frame
/// (aurora-render's `pack_terrain_frame`); its records never enable skinning.
#[repr(C)]
#[derive(Debug, Clone, Copy, Pod, Zeroable, Default)]
pub struct SkinVertex {
    /// Mesh joint indices into the record's skin bindings (`flags[2]`).
    pub joints: [u8; 4],
    /// Unorm16 weights ([`pack_skin_weight`]), renormalised by the shader.
    pub weights: [u16; 4],
}

/// The packed weight of a joint influence, 0.0..=1.0 in 65535 steps.
pub fn pack_skin_weight(w: f32) -> u16 {
    // Double the scale exactly so the truncated integer retains the
    // half-step bit. Rounding the shift then matches f32::round, ties up.
    let twice = (w.clamp(0.0, 1.0) * (2.0 * 65535.0)) as i32;
    ((twice + 1) >> 1) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tangent_codes_match_float_round_across_zero_and_at_every_half_step() {
        use std::f32::consts::{PI, TAU};
        let check = |a: f32| {
            let expected = (a.rem_euclid(TAU) / TAU * TANGENT_STEPS).round() as i32 % TANGENT_STEPS as i32;
            assert_eq!(tangent_step(a), expected, "{a:?}");
        };
        for i in 0..127 {
            let tie = (i as f32 + 0.5) / TANGENT_STEPS * TAU;
            let a = if tie > PI { tie - TAU } else { tie };
            for angle in [a.next_down(), a, a.next_up()] {
                check(angle);
            }
        }
        for angle in [-PI, -f32::from_bits(1), -0.0, 0.0, f32::from_bits(1), PI] {
            check(angle);
        }
    }

    /// A square across `n`, `half` wide, its corners' normals `normal`.
    fn square(at: Vec3, n: Vec3, half: f32, normal: Vec3) -> [Vertex; 4] {
        let (x, y) = tangent_basis(n.normalize());
        [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(u, v)| Vertex::new((at + (x * u + y * v) * half).to_array(), normal.normalize().to_array(), [u, v]))
    }

    const SQUARE: [u16; 6] = [0, 1, 2, 0, 2, 3];

    #[test]
    fn flat_and_hard_edged_faces_have_their_own_normals() {
        for n in [Vec3::Z, Vec3::NEG_Y, Vec3::new(0.3, -0.5, 0.8), Vec3::new(-0.01, 0.02, -1.0)] {
            for half in [0.5, 0.02] {
                assert!(own_normals(&square(Vec3::splat(0.1), n, half, n), &SQUARE), "{n}, {half}");
                // (a normal turned back is still across the surface)
                assert!(own_normals(&square(Vec3::splat(0.1), n, half, -n), &SQUARE), "{n}, {half}");
            }
        }
        // two sides of a slab in one face
        let mut slab = square(Vec3::ZERO, Vec3::Z, 0.5, Vec3::Z).to_vec();
        slab.extend(square(Vec3::X * 0.5, Vec3::X, 0.5, Vec3::X));
        let mut indices = SQUARE.to_vec();
        indices.extend(SQUARE.map(|i| i + 4));
        assert!(own_normals(&slab, &indices));
        // a triangle without a surface says nothing against them
        indices.extend([1, 1, 2]);
        assert!(own_normals(&slab, &indices));
        // nor a sliver whose corners the asset's steps moved off its plane
        for off in [0.0, 1.5e-5] {
            let sliver = [[-0.5, 0.0, 0.0], [0.5, 0.0, off], [0.0, 1e-4, -off]].map(|p| Vertex::new(p, [0.0, 0.0, 1.0], [0.0; 2]));
            assert!(own_normals(&sliver, &[0, 1, 2]), "{off}");
        }
    }

    #[test]
    fn bent_and_smooth_normals_are_not_the_faces_own() {
        // a plant's card, its normals up; a flat one a little off
        assert!(!own_normals(&square(Vec3::ZERO, Vec3::Y, 0.5, Vec3::Z), &SQUARE));
        assert!(!own_normals(&square(Vec3::ZERO, Vec3::Z, 0.5, Vec3::new(0.06, 0.0, 1.0)), &SQUARE));
        // a sliver, its normals in its plane, across all its sides
        for order in [[0, 1, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
            let sliver = [[-0.5, 0.0, 0.0], [0.5, 0.0, 0.0], [0.0, 1e-3, 0.0]].map(|p| Vertex::new(p, [0.0, 1.0, 0.0], [0.0; 2]));
            assert!(!own_normals(&sliver, &order), "{order:?}");
        }
        // one bent card among flat ones
        let mut cards = square(Vec3::ZERO, Vec3::Z, 0.5, Vec3::Z).to_vec();
        cards.extend(square(Vec3::X, Vec3::X, 0.5, Vec3::Z));
        let mut indices = SQUARE.to_vec();
        indices.extend(SQUARE.map(|i| i + 4));
        assert!(!own_normals(&cards, &indices));
        // a cylinder of 24 sides, smooth
        let ring: Vec<Vertex> = (0..24)
            .flat_map(|i| {
                let (y, x) = (i as f32 / 24.0 * std::f32::consts::TAU).sin_cos();
                [-0.5, 0.5].map(|z| Vertex::new([x * 0.5, y * 0.5, z], [x, y, 0.0], [0.0; 2]))
            })
            .collect();
        assert!(!own_normals(&ring, &[0, 2, 1, 1, 2, 3]));
    }

    /// The indices and the positions come from an asset.
    #[test]
    fn damaged_faces_have_no_normals_of_their_own() {
        let flat = square(Vec3::ZERO, Vec3::Z, 0.5, Vec3::Z);
        assert!(!own_normals(&flat, &[]));
        assert!(!own_normals(&flat, &[0, 1, 9]));
        assert!(!own_normals(&[], &SQUARE));
        let mut lost = flat;
        lost[2].pos[0] = f32::NAN;
        assert!(!own_normals(&lost, &SQUARE));
        lost = flat;
        lost[1].normal = [0; 4];
        assert!(!own_normals(&lost, &SQUARE));
    }

    #[test]
    fn packed_normals_match_float_round_at_every_signed_half_step() {
        let check = |v: f32| {
            let expected = if v.is_finite() {
                (v.clamp(-1.0, 1.0) * 127.0).round() as i8
            } else {
                0
            };
            assert_eq!(pack_snorm(v), expected, "{v:?}");
        };
        for step in -127..127 {
            let tie = (step as f32 + 0.5) / 127.0;
            for v in [tie.next_down(), tie, tie.next_up()] {
                check(v);
            }
        }
        for v in [-1.0, 1.0, -0.0, 0.0, -1.5, 1.5, f32::NEG_INFINITY, f32::INFINITY, f32::NAN] {
            check(v);
        }
    }

    #[test]
    fn packed_skin_weights_match_float_round_at_every_half_step() {
        let check = |w: f32| assert_eq!(pack_skin_weight(w), (w.clamp(0.0, 1.0) * 65535.0).round() as u16, "{w:?}");
        for step in 0..u16::MAX {
            let tie = (f32::from(step) + 0.5) / 65535.0;
            for w in [tie.next_down(), tie, tie.next_up()] {
                check(w);
            }
        }
        for w in [0.0, 1.0, -0.5, 1.5, f32::NEG_INFINITY, f32::INFINITY, f32::NAN] {
            check(w);
        }
    }

    #[test]
    fn small_weights_on_long_bone_offsets_deform_smoothly() {
        // #2372: a body moves bones about 0.8 m and weights the surface a
        // few percent on them. What the shader moves (weights renormalised,
        // object.wgsl skin_matrix) must follow the mesh's weight closely.
        let lever = 0.8;
        let moved = |packed: [f32; 2]| packed[0] / (packed[0] + packed[1]) * lever;
        let mut old_error = 0.0f32;
        for i in 1..=200 {
            let w = i as f32 * 0.0003;
            let new = moved([pack_skin_weight(w), pack_skin_weight(1.0 - w)].map(f32::from));
            assert!((new - w * lever).abs() < 0.00005, "weight {w}: {new} m instead of {} m", w * lever);
            let old = moved([w, 1.0 - w].map(|w| (w * 255.0).round()));
            old_error = old_error.max((old - w * lever).abs());
        }
        // the 8-bit weights stepped by more than a millimetre
        assert!(old_error > 0.001, "{old_error}");
        // the Legacy Viewer's smallest influence (LLVolume) still counts
        assert!(pack_skin_weight(0.001) > 0);
        assert_eq!(pack_skin_weight(1.0), u16::MAX);
    }
}
