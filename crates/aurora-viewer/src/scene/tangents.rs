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
//! - meshes: Aurora computes compatible MikkTSpace frames in the upload
//!   proportions and splits only on the final packed direction. The
//!   original indices remain usable if those splits exceed 16 bits.
//!
//! Faces whose vertices carry no tangent keep the per-pixel frame of
//! perturb_normal (common.wgsl).

use aurora_render::{Vertex, pack_tangent};
use glam::Vec3;

mod frames;
#[cfg(test)]
mod parity;
#[cfg(test)]
mod reference;

/// A face with one tangent per corner: its vertices split where corners of
/// one vertex pack different tangents, and the source vertex of each.
pub use aurora_mesh::tangents::Welded;

pub(crate) fn generator_name() -> &'static str {
    use aurora_mesh::cpu::Path;
    match aurora_mesh::cpu::path() {
        Path::Avx2 => "quasar-avx2",
        Path::Avx => "quasar-avx",
        Path::Sse41 => "quasar-sse41",
        Path::Portable => "quasar-portable",
    }
}

pub(super) fn generate(f: &aurora_assets::MeshFace, vertices: &mut [Vertex], bind: Option<glam::Mat4>) -> Option<Welded> {
    calculate(f, vertices, bind).and_then(Layout::welded)
}

/// Both layouts are complete results. Malformed input produces neither.
pub(super) enum Layout {
    Indexed(Welded),
    Original,
}

impl Layout {
    pub(super) fn welded(self) -> Option<Welded> {
        match self {
            Self::Indexed(face) => Some(face),
            Self::Original => None,
        }
    }
}

pub(super) fn calculate(f: &aurora_assets::MeshFace, vertices: &mut [Vertex], bind: Option<glam::Mat4>) -> Option<Layout> {
    let start = crate::deep_profile::timer();
    let result = mesh_layout(f, vertices, bind);
    let indexed = matches!(result, Some(Layout::Indexed(_)));
    crate::deep_profile::tangents_generated(start, indexed, f.indices.len());
    if let Some(start) = start {
        slow_face(f, indexed, start.elapsed());
    }
    result
}

fn mesh_layout(f: &aurora_assets::MeshFace, vertices: &mut [Vertex], bind: Option<glam::Mat4>) -> Option<Layout> {
    use aurora_mesh::tangents::{self, Limit, Scratch};
    if f.indices.len() < 3 || !f.indices.len().is_multiple_of(3) || vertices.len() != f.positions.len() {
        return None;
    }
    thread_local! { static WORK: std::cell::RefCell<Option<Box<Scratch>>> = const { std::cell::RefCell::new(None) }; }
    // A panic retires the scratch for that worker. It is not shared with
    // another face and no lock spans the calculation.
    let mut scratch = WORK.take().unwrap_or_default();
    let result = tangents::prepare(f, vertices, bind, &mut scratch);
    scratch.trim(f);
    WORK.set(Some(scratch));
    match result {
        Ok(welded) => welded.map(Layout::Indexed),
        Err(Limit::Split) => {
            pack_volume_tangents(vertices, &f.indices);
            Some(Layout::Original)
        }
        // Past the fast solver's limits a mirrored UV seam is still kept:
        // the general one goes on, with a much larger limit of its own.
        Err(Limit::Work) => frames::build(f, vertices, bind),
    }
}

fn slow_face(face: &aurora_assets::MeshFace, indexed: bool, elapsed: std::time::Duration) {
    if elapsed < std::time::Duration::from_millis(500) || !super::jobs::mesh_profile_log() {
        return;
    }
    static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    if n <= 16 || n.is_power_of_two() {
        let isolated = super::jobs::on_large_mesh_worker();
        log::info!(
            "slow mesh tangents: count={n} isolated={isolated} vertices={} corners={} indexed={indexed} elapsed_ms={:.1}",
            face.positions.len(),
            face.indices.len(),
            elapsed.as_secs_f64() * 1000.
        );
    }
}

// A face can address at most 65,536 vertices. If splitting corners
// exceeds this bound, keep the original index stream and use one
// volume tangent per source.
pub fn pack_volume_tangents(base: &mut [Vertex], corners: &[u16]) {
    let mut slopes = vec![[Vec3::ZERO; 2]; base.len()];
    for tri in corners.as_chunks::<3>().0 {
        if tri.iter().any(|&v| usize::from(v) >= base.len()) {
            continue;
        }
        let [a, b, c] = tri.map(|v| base[v as usize]);
        let ab = Vec3::from_array(b.pos) - Vec3::from_array(a.pos);
        let ac = Vec3::from_array(c.pos) - Vec3::from_array(a.pos);
        let x = b.uv[0] - a.uv[0];
        let y = b.uv[1] - a.uv[1];
        let r = c.uv[0] - a.uv[0];
        let s = c.uv[1] - a.uv[1];
        let area = x * s - y * r;
        let weight = if area * area > f32::EPSILON {
            area.recip()
        } else if area > 0. {
            1024.
        } else {
            -1024.
        };
        let u = (ab * s - ac * y) * weight;
        let v = (ac * x - ab * r) * weight;
        for &idx in tri {
            let entry = &mut slopes[idx as usize];
            entry[0] += u;
            entry[1] += v;
        }
    }
    for (point, [ds, dt]) in base.iter_mut().zip(slopes) {
        let [x, y, z, _] = point.normal;
        let n = Vec3::new(f32::from(x), f32::from(y), f32::from(z)) / 127.0;
        let v = ds - n * ds.dot(n);
        let (t, h) = if v.length_squared() > 1e-5 {
            (v.normalize(), if n.cross(ds).dot(dt) < 0.0 { -1.0 } else { 1.0 })
        } else {
            (Vec3::Z, 1.0)
        };
        point.normal[3] = pack_tangent(point.normal, t.to_array(), h);
    }
}

/// Cached bytes are in the original triangle order, before reordering.
pub(super) fn weld_packed(vertices: &[Vertex], indices: &[u16], codes: &[u8]) -> Option<Welded> {
    if codes.len() != indices.len() {
        return None;
    }
    emit(vertices, indices, codes.iter().map(|&code| code as i8))
}

// Use source indices even when derivatives are shared across duplicates.
// Split only if the actual byte read by the shader differs.
fn emit(base: &[Vertex], corners: &[u16], bytes: impl Iterator<Item = i8>) -> Option<Welded> {
    let capacity = base.len().min(corners.len()).min(65536);
    let mut dst = Welded {
        vertices: Vec::with_capacity(capacity),
        sources: Vec::with_capacity(capacity),
        indices: Vec::with_capacity(corners.len()),
    };
    let mut index = vec![u32::MAX; base.len().min(65536)];
    let mut links = Vec::<u32>::new();
    for (&source, code) in corners.iter().zip(bytes) {
        let first = index.get_mut(source as usize)?;
        let mut k = *first;
        while k != u32::MAX && dst.vertices[k as usize].normal[3] != code {
            k = links.get(k as usize).copied().unwrap_or(u32::MAX);
        }
        if k == u32::MAX {
            let j = u16::try_from(dst.vertices.len()).ok()?;
            k = u32::from(j);
            if *first != u32::MAX {
                links.resize(k as usize, u32::MAX);
                links.push(*first);
            }
            *first = k;
            let mut value = base[source as usize];
            value.normal[3] = code;
            dst.vertices.push(value);
            dst.sources.push(source);
        }
        dst.indices.push(k as u16);
    }
    Some(dst)
}
