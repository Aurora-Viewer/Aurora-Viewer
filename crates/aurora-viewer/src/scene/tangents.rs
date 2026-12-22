// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Second Life viewer] newview/app_settings/shaders/class1/avatar/avatarSkinV.glsl,
//     newview/app_settings/shaders/class1/avatar/objectSkinV.glsl,
//     newview/app_settings/shaders/class1/deferred/materialV.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] llmath/llvolume.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Per-vertex tangents of the normal maps, packed into each vertex
//! (aurora_render::pack_tangent), as Firestorm builds them when a
//! face is loaded:
//! - prims and sculpts: LLVolumeFace::createTangents
//!   (LLCalculateTangentArray, indra/llmath/llvolume.cpp, originally LGPL
//!   2.1), one tangent per vertex, never a new vertex;
//! - meshes: MikkTSpace in LLVolumeFace::cacheOptimize, on the mesh in its
//!   upload proportions (`NormalizedScale`), the vertices split where two
//!   corners of one disagree, then welded again; past the 16-bit index limit,
//!   createTangents instead.
//!
//! Faces whose vertices carry no tangent keep the per-pixel frame of
//! perturb_normal (common.wgsl).

use aurora_render::{Vertex, pack_tangent};
use glam::{Vec2, Vec3};
use std::collections::HashMap;

/// One vertex's tangent in the face's frame, and its handedness (±1).
pub type Tangent = ([f32; 3], f32);

fn normal_of(v: &Vertex) -> Vec3 {
    Vec3::new(v.normal[0] as f32, v.normal[1] as f32, v.normal[2] as f32) / 127.0
}

/// Packs Lengyel's tangents into the vertices of a face
/// (LLCalculateTangentArray): the sum of the faces' dP/ds made orthogonal to
/// the normal, its handedness from the sum of their dP/dt.
pub fn pack_volume_tangents(vertices: &mut [Vertex], indices: &[u16]) {
    let tangents = volume_tangents(vertices_view(vertices), indices);
    for (v, (t, hand)) in vertices.iter_mut().zip(tangents) {
        v.normal[3] = pack_tangent(v.normal, t, hand);
    }
}

fn vertices_view(vertices: &[Vertex]) -> impl Iterator<Item = (Vec3, Vec3, Vec2)> + Clone + '_ {
    vertices
        .iter()
        .map(|v| (Vec3::from_array(v.pos), normal_of(v), Vec2::from_array(v.uv)))
}

fn volume_tangents(vertices: impl Iterator<Item = (Vec3, Vec3, Vec2)> + Clone, indices: &[u16]) -> Vec<Tangent> {
    let count = vertices.clone().count();
    let (p, uv): (Vec<Vec3>, Vec<Vec2>) = vertices.clone().map(|(p, _, uv)| (p, uv)).unzip();
    let mut tan1 = vec![Vec3::ZERO; count];
    let mut tan2 = vec![Vec3::ZERO; count];
    for tri in indices.as_chunks::<3>().0 {
        let [i1, i2, i3] = tri.map(|i| i as usize);
        if i1 >= count || i2 >= count || i3 >= count {
            continue;
        }
        let (e1, e2) = (p[i2] - p[i1], p[i3] - p[i1]);
        let (w1, w2) = (uv[i2] - uv[i1], uv[i3] - uv[i1]);
        let rd = w1.x * w2.y - w2.x * w1.y;
        // LL's "made up large ratio" for UVs without area
        let r = if rd * rd > f32::EPSILON {
            1.0 / rd
        } else if rd > 0.0 {
            1024.0
        } else {
            -1024.0
        };
        let sdir = (e1 * w2.y - e2 * w1.y) * r;
        let tdir = (e2 * w1.x - e1 * w2.x) * r;
        for i in [i1, i2, i3] {
            tan1[i] += sdir;
            tan2[i] += tdir;
        }
    }
    vertices
        .zip(tan1.iter().zip(&tan2))
        .map(|((_, n, _), (&t, &t2))| {
            let tp = t - n * n.dot(t);
            // F_APPROXIMATELY_ZERO
            if tp.length_squared() > 1e-5 {
                let hand = if n.cross(t).dot(t2) < 0.0 { -1.0 } else { 1.0 };
                (tp.normalize().to_array(), hand)
            } else {
                ([0.0, 0.0, 1.0], 1.0)
            }
        })
        .collect()
}

/// MikkTSpace input as LLVolumeFace::cacheOptimize gives it (MikktData):
/// positions scaled back to the mesh's upload proportions, normals by the
/// inverse scale.
struct Mikk<'a> {
    positions: Vec<Vec3>,
    normals: Vec<Vec3>,
    uvs: &'a [[f32; 2]],
    indices: &'a [u16],
    corners: Vec<Tangent>,
}

impl bevy_mikktspace::Geometry for Mikk<'_> {
    fn num_faces(&self) -> usize {
        self.indices.len() / 3
    }

    fn num_vertices_of_face(&self, _face: usize) -> usize {
        3
    }

    fn position(&self, face: usize, vert: usize) -> [f32; 3] {
        self.positions[self.indices[face * 3 + vert] as usize].to_array()
    }

    fn normal(&self, face: usize, vert: usize) -> [f32; 3] {
        self.normals[self.indices[face * 3 + vert] as usize].to_array()
    }

    fn tex_coord(&self, face: usize, vert: usize) -> [f32; 2] {
        self.uvs[self.indices[face * 3 + vert] as usize]
    }

    fn set_tangent(&mut self, tangent: Option<bevy_mikktspace::TangentSpace>, face: usize, vert: usize) {
        // the reference implementation's default for a corner it cannot
        // place (a degenerate face without neighbours)
        let t = tangent.unwrap_or_default().tangent_encoded();
        self.corners[face * 3 + vert] = ([t[0], t[1], t[2]], t[3]);
    }
}

/// MikkTSpace output in the upload proportions, one tangent per corner.
pub struct MeshTangents {
    raw: Vec<Tangent>,
    scale: Vec3,
}

impl MeshTangents {
    fn transformed(&self, (t, hand): Tangent, bind: Option<glam::Mat4>) -> Tangent {
        // LLVolumeFace::cacheOptimize returns to the normalized mesh frame.
        let mut t = (Vec3::from_array(t) * self.scale).normalize_or(Vec3::X);
        if let Some(m) = bind {
            // The Second Life viewer builds skin matrices in avatarSkinV.glsl
            // and objectSkinV.glsl. materialV.glsl transforms mesh tangents
            // as directions. Keep both normalizations.
            t = m.transform_vector3(t).normalize_or(Vec3::X);
        }
        (t.to_array(), hand)
    }
}

/// Skip faces with missing attributes, out-of-range indices or non-finite MikkTSpace inputs.
pub fn mesh_corner_tangents(
    positions: &[[f32; 3]],
    normals: &[[f32; 3]],
    uvs: &[[f32; 2]],
    indices: &[u16],
    scale: Vec3,
) -> Option<MeshTangents> {
    let count = positions.len();
    if normals.len() != count || uvs.len() != count || indices.iter().copied().max().is_some_and(|i| usize::from(i) >= count) {
        return None;
    }
    let scale = if scale.is_finite() && scale.min_element() > 0.0 {
        scale
    } else {
        Vec3::ONE
    };
    // Even a finite scale can overflow. Reject bad inputs before allocating
    // the per-corner array or entering MikkTSpace's spatial grouping.
    let positions: Vec<_> = positions.iter().map(|p| Vec3::from_array(*p) * scale).collect();
    if positions.iter().any(|p| !p.is_finite()) || normals.as_flattened().iter().chain(uvs.as_flattened()).any(|x| !x.is_finite()) {
        return None;
    }
    let mut mikk = Mikk {
        positions,
        normals: normals.iter().map(|n| (Vec3::from_array(*n) / scale).normalize_or_zero()).collect(),
        uvs,
        indices,
        corners: vec![([1.0, 0.0, 0.0], 1.0); indices.len() - indices.len() % 3],
    };
    if let Err(e) = bevy_mikktspace::generate_tangents(&mut mikk) {
        log::debug!("mesh tangents: {e}");
        return None;
    }
    Some(MeshTangents { raw: mikk.corners, scale })
}

/// A face with one tangent per corner: its vertices split where corners of
/// one vertex pack different tangents, and the source vertex of each.
pub struct Welded {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u16>,
    pub sources: Vec<u16>,
}

mod p16;

/// Keep the generator and the disk cache key in agreement for the whole
/// process. The original implementation remains selectable for comparison.
pub(super) fn p16_enabled() -> bool {
    static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ENABLED.get_or_init(|| std::env::var("AURORA_TANGENT_PROTOTYPE").as_deref() != Ok("0"))
}

pub(crate) fn generator_name() -> &'static str {
    if !p16_enabled() {
        return "reference";
    }
    #[cfg(any(target_arch = "x86_64", target_arch = "x86"))]
    if std::is_x86_feature_detected!("avx2") {
        return "p16-avx2";
    }
    "p16-portable"
}

pub(super) fn generate(f: &aurora_assets::MeshFace, vertices: &mut [Vertex], bind: Option<glam::Mat4>) -> Option<Welded> {
    let start = crate::deep_profile::timer();
    let scale = Vec3::from_array(f.normalized_scale.unwrap_or([1.0; 3]));
    let rejection = if p16_enabled() {
        match p16::attempt(f, vertices, bind, scale) {
            Ok(result) => {
                crate::deep_profile::tangents_generated(start, true, f.indices.len());
                if let Some(start) = start {
                    slow_face(f, "accepted", start.elapsed(), std::time::Duration::ZERO);
                }
                return Some(result);
            }
            Err(reason) => reason,
        }
    } else {
        0
    };
    // P16 only borrows its inputs. Even a late rejection preserves the
    // exact inputs and the volume fallback of the reference generator.
    let attempt = start.map(|t| t.elapsed());
    let result = reference(f, vertices, bind, scale);
    crate::deep_profile::tangents_generated(start, false, f.indices.len());
    if let (Some(start), Some(attempt)) = (start, attempt) {
        slow_face(f, rejection_name(rejection), attempt, start.elapsed().saturating_sub(attempt));
    }
    result
}

fn rejection_name(reason: usize) -> &'static str {
    match reason {
        0 => "disabled",
        1 => "attributes_or_transform",
        2 => "component_range",
        3 => "index_range",
        4 => "degenerate_triangle",
        5 => "uv_area",
        6 => "tiny_derivative",
        7 => "fan_over_48",
        8 => "corner_step",
        9 => "grid_pole",
        10 => "repeated_edge",
        12 => "normal_mismatch",
        13 => "weld_collisions",
        14 => "split_limit",
        15 => "ambiguous_seam",
        _ => "other",
    }
}

/// One reference call can span several profile windows. Keep the first
/// examples and occasional totals, without logging any mesh identifiers.
fn slow_face(face: &aurora_assets::MeshFace, reason: &str, attempt: std::time::Duration, reference: std::time::Duration) {
    if attempt + reference < std::time::Duration::from_millis(500) || !super::jobs::mesh_profile_log() {
        return;
    }
    static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    if n <= 16 || n.is_power_of_two() {
        let isolated = super::jobs::on_large_mesh_worker();
        log::info!(
            "slow mesh tangents: count={n} isolated={isolated} vertices={} corners={} p16={reason} attempt_ms={:.1} reference_ms={:.1}",
            face.positions.len(),
            face.indices.len(),
            attempt.as_secs_f64() * 1000.,
            reference.as_secs_f64() * 1000.
        );
    }
}

fn reference(f: &aurora_assets::MeshFace, vertices: &mut [Vertex], bind: Option<glam::Mat4>, scale: Vec3) -> Option<Welded> {
    let corners = mesh_corner_tangents(&f.positions, &f.normals, &f.uvs, &f.indices, scale)?;
    let result = weld(vertices, &f.indices, &corners, bind);
    if result.is_none() {
        pack_volume_tangents(vertices, &f.indices);
    }
    result
}

/// Splits `vertices` where the corners sharing one carry different
/// tangents (a mirrored UV island), as MikkTSpace's per-corner output is
/// welded again in cacheOptimize. `None` past the 16-bit index limit.
pub fn weld(vertices: &[Vertex], indices: &[u16], corners: &MeshTangents, bind: Option<glam::Mat4>) -> Option<Welded> {
    weld_by(
        vertices,
        indices,
        &corners.raw,
        |([x, y, z], hand)| [x, y, z, hand].map(f32::to_bits),
        |base, corner| {
            let (t, hand) = corners.transformed(corner, bind);
            pack_tangent(base.normal, t, hand)
        },
    )
}

/// The same first occurrence order and per-source splits on replay.
pub(super) fn weld_packed(vertices: &[Vertex], indices: &[u16], codes: &[u8]) -> Option<Welded> {
    if codes.len() != indices.len() {
        return None;
    }
    weld_by(vertices, indices, codes, |code| code, |_, code| code as i8)
}

fn weld_by<T: Copy, K: Copy + Eq>(
    vertices: &[Vertex],
    indices: &[u16],
    corners: &[T],
    key_of: impl Fn(T) -> K,
    pack: impl Fn(&Vertex, T) -> i8,
) -> Option<Welded> {
    let mut out = Welded {
        vertices: Vec::with_capacity(vertices.len()),
        indices: Vec::with_capacity(indices.len()),
        sources: Vec::with_capacity(vertices.len()),
    };
    // Keep the first raw tangent per vertex. Corners in one smoothing
    // group repeat it exactly. Other groups still weld by packed tangent.
    let mut first: Vec<Option<(K, i8, u16)>> = vec![None; vertices.len()];
    let mut others = HashMap::<(u16, i8), u16>::new();
    for (&src, &corner) in indices.iter().zip(corners) {
        let base = vertices.get(src as usize)?;
        let slot = first[src as usize];
        let key = key_of(corner);
        if let Some((previous, _, index)) = slot
            && previous == key
        {
            out.indices.push(index);
            continue;
        }
        let code = pack(base, corner);
        if let Some((_, first_code, index)) = slot {
            if code == first_code {
                out.indices.push(index);
                continue;
            }
            if let Some(&index) = others.get(&(src, code)) {
                out.indices.push(index);
                continue;
            }
        }
        let index = u16::try_from(out.vertices.len()).ok()?;
        let mut v = *base;
        v.normal[3] = code;
        out.vertices.push(v);
        out.sources.push(src);
        if slot.is_none() {
            first[src as usize] = Some((key, code, index));
        } else {
            others.insert((src, code), index);
        }
        out.indices.push(index);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_render::unpack_tangent;

    /// A quad in the XY plane, its texture along +X / +Y; `mirror` flips
    /// the texture horizontally on its second triangle's own vertices.
    fn quad() -> (Vec<[f32; 3]>, Vec<[f32; 3]>, Vec<[f32; 2]>, Vec<u16>) {
        (
            vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]],
            vec![[0.0, 0.0, 1.0]; 4],
            vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            vec![0, 1, 2, 0, 2, 3],
        )
    }

    fn vertices(p: &[[f32; 3]], n: &[[f32; 3]], uv: &[[f32; 2]]) -> Vec<Vertex> {
        p.iter().zip(n).zip(uv).map(|((p, n), uv)| Vertex::new(*p, *n, *uv)).collect()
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

    #[test]
    fn volume_tangents_follow_s_and_keep_the_mirror() {
        let (p, n, mut uv, idx) = quad();
        let mut v = vertices(&p, &n, &uv);
        pack_volume_tangents(&mut v, &idx);
        for v in &v {
            let (t, hand) = unpack_tangent(v.normal).expect("a tangent");
            assert!(t.dot(Vec3::X) > 0.999, "{t}");
            assert_eq!(hand, 1.0);
        }
        // texture mirrored along t: same tangent, the other hand
        for uv in &mut uv {
            uv[1] = 1.0 - uv[1];
        }
        let mut v = vertices(&p, &n, &uv);
        pack_volume_tangents(&mut v, &idx);
        for v in &v {
            let (t, hand) = unpack_tangent(v.normal).expect("a tangent");
            assert!(t.dot(Vec3::X) > 0.999, "{t}");
            assert_eq!(hand, -1.0);
        }
    }

    #[test]
    fn mesh_tangents_match_lengyel_on_a_plane_and_split_a_mirror() {
        let (p, n, uv, idx) = quad();
        let corners = mesh_corner_tangents(&p, &n, &uv, &idx, Vec3::ONE).expect("tangents");
        let base = vertices(&p, &n, &uv);
        let welded = weld(&base, &idx, &corners, None).expect("welded");
        assert_eq!(welded.vertices.len(), 4, "no split on one island");
        for v in &welded.vertices {
            let (t, hand) = unpack_tangent(v.normal).expect("a tangent");
            assert!(t.dot(Vec3::X) > 0.999, "{t}");
            assert_eq!(hand, 1.0);
        }
        // two quads sharing an edge, the second's texture mirrored along s:
        // the shared vertices split, the handedness flips
        let p = vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [2.0, 0.0, 0.0],
            [2.0, 1.0, 0.0],
        ];
        let n = vec![[0.0, 0.0, 1.0]; 6];
        let uv = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0], [0.0, 0.0], [0.0, 1.0]];
        let idx = vec![0, 1, 2, 0, 2, 3, 1, 4, 5, 1, 5, 2];
        let corners = mesh_corner_tangents(&p, &n, &uv, &idx, Vec3::ONE).expect("tangents");
        let base = vertices(&p, &n, &uv);
        let welded = weld(&base, &idx, &corners, None).expect("welded");
        assert_eq!(welded.vertices.len(), 8, "the shared edge splits");
        let hands: Vec<f32> = welded
            .indices
            .iter()
            .map(|&i| unpack_tangent(welded.vertices[i as usize].normal).expect("t").1)
            .collect();
        assert!(
            hands[..6].iter().all(|&h| h == 1.0) && hands[6..].iter().all(|&h| h == -1.0),
            "{hands:?}"
        );
    }

    #[test]
    fn mesh_tangents_are_found_in_the_upload_proportions() {
        // a plane stretched 4:1 by its normalization, its texture sheared:
        // dP/ds turns with the proportions, as cacheOptimize sees it
        let p = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0, 0.0]];
        let n = vec![[0.0, 0.0, 1.0]; 4];
        let uv = vec![[0.0, 0.0], [1.0, 1.0], [1.0, 2.0], [0.0, 1.0]];
        let idx = vec![0, 1, 2, 0, 2, 3];
        let unit = mesh_corner_tangents(&p, &n, &uv, &idx, Vec3::ONE).expect("tangents");
        let wide = mesh_corner_tangents(&p, &n, &uv, &idx, Vec3::new(4.0, 1.0, 1.0)).expect("tangents");
        // s = x, t = x + y: dP/ds (t held) = (1, -1)
        let t = Vec3::from_array(unit.transformed(unit.raw[0], None).0);
        assert!(t.dot(Vec3::new(1.0, -1.0, 0.0).normalize()) > 0.999, "{t}");
        // in the upload proportions X = 4x: dP/ds = (4, -1), brought back
        // to the normalized frame times the scale: (16, -1)
        let t = Vec3::from_array(wide.transformed(wide.raw[0], None).0);
        assert!(t.dot(Vec3::new(16.0, -1.0, 0.0).normalize()) > 0.999, "{t}");
    }

    #[test]
    fn welding_matches_eager_scale_and_bind_at_seams() {
        let v = Vertex::new([0.0; 3], [0.0, 0.0, 1.0], [0.0; 2]);
        let raw = vec![
            ([0.0, 1.0, -0.0], 1.0),
            ([-0.0, 1.0, 0.0], 1.0),
            ([0.0, 1.0, -0.0], -1.0),
            ([1.0, -0.0, 0.0], 1.0),
            ([1.0, 0.0, 0.0], 1.0),
            ([f32::NAN, 1.0, 0.0], 1.0),
            ([f32::INFINITY; 3], 1.0),
            ([0.0; 3], 1.0),
            ([0.0, 1.0, -0.0], -1.0),
            ([0.3, 0.7, 0.0], 1.0),
            ([0.6, 1.4, 0.0], 1.0),
            ([0.0, 1.0, -0.0], 1.0),
        ];
        let scale = Vec3::new(4.0, 0.5, 1.0);
        let corners = MeshTangents { raw, scale };
        let bind = glam::Mat4::from_rotation_z(0.7) * glam::Mat4::from_scale(Vec3::new(-1.0, 2.0, 1.0));
        for matrix in [None, Some(bind), Some(glam::Mat4::ZERO)] {
            let mut codes = Vec::new();
            let mut indices = Vec::new();
            for &(t, handedness) in &corners.raw {
                let mut t = (Vec3::from_array(t) * scale).normalize_or(Vec3::X);
                if let Some(m) = matrix {
                    t = m.transform_vector3(t).normalize_or(Vec3::X);
                }
                let code = pack_tangent(v.normal, t.to_array(), handedness);
                let idx = codes.iter().position(|&c| c == code).unwrap_or_else(|| {
                    codes.push(code);
                    codes.len() - 1
                });
                indices.push(idx as u16);
            }
            let welded = weld(&[v], &[0; 12], &corners, matrix).expect("one source");
            assert_eq!(welded.indices, indices);
            assert_eq!(welded.sources, vec![0; codes.len()]);
            assert_eq!(welded.vertices.iter().map(|v| v.normal[3]).collect::<Vec<_>>(), codes);
        }
    }

    #[test]
    fn weld_refuses_past_sixteen_bits() {
        let n = 70_000usize;
        let base: Vec<Vertex> = (0..n.min(65_536))
            .map(|_| Vertex::new([0.0; 3], [0.0, 0.0, 1.0], [0.0; 2]))
            .collect();
        // every corner of vertex 0 with its own tangent would need 70000 vertices
        let indices = vec![0u16; n];
        let corners: Vec<Tangent> = (0..n)
            .map(|k| ([(k as f32).cos(), (k as f32).sin(), 0.0], if k % 2 == 0 { 1.0 } else { -1.0 }))
            .collect();
        let welded = weld(
            &base,
            &indices,
            &MeshTangents {
                raw: corners,
                scale: Vec3::ONE,
            },
            None,
        )
        .expect("at most 254 codes per vertex");
        assert!(welded.vertices.len() <= 254);
        let many: Vec<Vertex> = vec![Vertex::new([0.0; 3], [0.0, 0.0, 1.0], [0.0; 2]); 65_536];
        let indices: Vec<u16> = (0..65_536u32).flat_map(|i| [i as u16, i as u16]).collect();
        let corners: Vec<Tangent> = (0..indices.len())
            .map(|k| ([1.0, 0.0, 0.0], if k % 2 == 0 { 1.0 } else { -1.0 }))
            .collect();
        assert!(
            weld(
                &many,
                &indices,
                &MeshTangents {
                    raw: corners,
                    scale: Vec3::ONE
                },
                None
            )
            .is_none(),
            "131072 vertices do not fit"
        );
    }
}
