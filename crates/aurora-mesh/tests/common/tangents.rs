// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llmath/llvolume.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from October
// 2026 on (dates in the Git history). LGPL 2.1 code is distributed here under
// GPL-3.0-or-later.
// See NOTICE.md.

//! What the tangents must be: the reference generator (Bevy MikkTSpace, a dependency of the tests only) on every corner, then the split of
//! the vertices whose corners differ, in the plainest way.

use aurora_mesh::MeshFace;
use aurora_mesh::tangents::Welded;
use aurora_mesh::vertex::{self, Vertex};
use glam::{Mat4, Vec2, Vec3};
use std::collections::HashMap;

struct Face<'a> {
    positions: Vec<Vec3>,
    normals: Vec<Vec3>,
    face: &'a MeshFace,
    corners: Vec<[f32; 4]>,
}

impl Face<'_> {
    fn at(&self, face: usize, corner: usize) -> usize {
        usize::from(self.face.indices[face * 3 + corner])
    }
}

impl bevy_mikktspace::Geometry for Face<'_> {
    fn num_faces(&self) -> usize {
        self.face.indices.len() / 3
    }
    fn num_vertices_of_face(&self, _: usize) -> usize {
        3
    }
    fn position(&self, face: usize, corner: usize) -> [f32; 3] {
        self.positions[self.at(face, corner)].to_array()
    }
    fn normal(&self, face: usize, corner: usize) -> [f32; 3] {
        self.normals[self.at(face, corner)].to_array()
    }
    fn tex_coord(&self, face: usize, corner: usize) -> [f32; 2] {
        self.face.uvs[self.at(face, corner)]
    }
    fn set_tangent(&mut self, tangent: Option<bevy_mikktspace::TangentSpace>, face: usize, corner: usize) {
        self.corners[face * 3 + corner] = tangent.unwrap_or_default().tangent_encoded();
    }
}

/// `None`: no tangent space for this face, or more vertices than 16-bit indices can name.
pub fn split(f: &MeshFace, vertices: &[Vertex], bind: Option<Mat4>) -> Option<Welded> {
    let count = f.positions.len();
    if f.normals.len() != count || f.uvs.len() != count || f.indices.iter().any(|&i| usize::from(i) >= count) {
        return None;
    }
    let scale = Vec3::from_array(f.normalized_scale.unwrap_or([1.0; 3]));
    let scale = if scale.is_finite() && scale.min_element() > 0.0 {
        scale
    } else {
        Vec3::ONE
    };
    let positions: Vec<_> = f.positions.iter().map(|&p| Vec3::from_array(p) * scale).collect();
    if positions.iter().any(|p| !p.is_finite()) || f.normals.as_flattened().iter().chain(f.uvs.as_flattened()).any(|x| !x.is_finite()) {
        return None;
    }
    let normals = f
        .normals
        .iter()
        .map(|&n| (Vec3::from_array(n) / scale).normalize_or_zero())
        .collect();
    let corners = vec![[1.0, 0.0, 0.0, 1.0]; f.indices.len() / 3 * 3];
    let mut face = Face {
        positions,
        normals,
        face: f,
        corners,
    };
    bevy_mikktspace::generate_tangents(&mut face).ok()?;

    let mut out = Welded {
        vertices: Vec::new(),
        indices: Vec::new(),
        sources: Vec::new(),
    };
    let mut seen = HashMap::new();
    for (&source, &[x, y, z, hand]) in f.indices.iter().zip(&face.corners) {
        let mut t = (Vec3::new(x, y, z) * scale).normalize_or(Vec3::X);
        if let Some(m) = bind {
            t = m.transform_vector3(t).normalize_or(Vec3::X);
        }
        let mut v = vertices[usize::from(source)];
        v.normal[3] = vertex::pack_tangent(v.normal, t.to_array(), hand);
        let index = match seen.get(&(source, v.normal[3])) {
            Some(&index) => index,
            None => {
                let index = u16::try_from(out.vertices.len()).ok()?;
                seen.insert((source, v.normal[3]), index);
                out.vertices.push(v);
                out.sources.push(source);
                index
            }
        };
        out.indices.push(index);
    }
    Some(out)
}

pub fn normal_of(v: &Vertex) -> Vec3 {
    Vec3::new(v.normal[0] as f32, v.normal[1] as f32, v.normal[2] as f32) / 127.0
}

/// The volume tangents as `LLCalculateTangentArray` (Second Life viewer, indra/llmath/llvolume.cpp, originally LGPL 2.1) makes them,
/// plainly.
pub fn volume(vertices: &mut [Vertex], indices: &[u16]) {
    let view = vertices
        .iter()
        .map(|v| (Vec3::from_array(v.pos), normal_of(v), Vec2::from_array(v.uv)));
    let tangents = volume_tangents(view, indices);
    for (v, (t, hand)) in vertices.iter_mut().zip(tangents) {
        v.normal[3] = vertex::pack_tangent(v.normal, t, hand);
    }
}

fn volume_tangents(vertices: impl Iterator<Item = (Vec3, Vec3, Vec2)> + Clone, indices: &[u16]) -> Vec<([f32; 3], f32)> {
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
