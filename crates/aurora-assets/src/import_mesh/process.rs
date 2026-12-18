// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llphysicsextensionsos/llconvexdecompositionvhacd.cpp,
//   llphysicsextensionsos/llconvexdecompositionvhacd.h,
//   llprimitive/lldaeloader.cpp, llprimitive/lldaeloader.h,
//   newview/llmeshrepository.cpp, newview/llmeshrepository.h,
//   llprimitive/llmodel.cpp, llprimitive/llmodel.h,
//   newview/llmodelpreview.cpp, newview/llmodelpreview.h
//     Copyright (C) 2010-2025, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Nicky Dasmijn (FS:ND, FIRE-12216, normals of meshes
//     without them)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Worker-side LOD reduction, normal generation and convex physics.
//! meshoptimizer replaces the legacy GLOD machinery; the visible choices
//! still control target triangles/error and preserve material slots.

use super::*;
use parry3d::{math::Vector, transformation::try_convex_hull};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

mod adaptive;
mod material_floor;
#[cfg(test)]
mod tests;
pub use adaptive::base_hull as adaptive_base_hull;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Reliable,
    /// Internal collision reduction; not an import LOD source.
    Fast,
    /// The Legacy Viewer's own automatic chain, part by part (`legacy_lod`).
    Legacy,
    /// The Second Life viewer's "Generate Precise": each face on its own, its
    /// topology kept (`legacy_faces`).
    Precise,
    /// The Second Life viewer's "Generate Sloppy": each face on its own, without
    /// its topology, the precise pass where that fails (`legacy_faces`).
    Sloppy,
}
#[derive(Debug, Clone, Copy)]
pub struct LodOptions {
    pub triangles: usize,
    pub error: f32,
    pub method: Method,
    pub crease_angle: Option<f32>,
    pub error_only: bool,
}
#[derive(Debug, Clone, Copy)]
pub struct PhysicsOptions {
    pub resolution: u32,
    pub max_hulls: u32,
    pub max_vertices: u32,
    pub tolerance: f32,
    /// V-HACD 4.1: 0 Flood, 1 Surface Only, 2 Raycast.
    pub fill_mode: u32,
}
impl Default for PhysicsOptions {
    fn default() -> Self {
        Self {
            resolution: 400000,
            max_hulls: 8,
            max_vertices: 32,
            tolerance: 1.0,
            fill_mode: 0,
        }
    }
}
#[derive(Debug, Clone)]
pub struct Hull {
    pub vertices: Vec<[f32; 3]>,
    pub indices: Vec<[u32; 3]>,
}
#[derive(Debug, Clone, Default)]
pub struct Physics {
    pub hulls: Vec<Hull>,
    pub base: Option<Hull>,
}

/// Port of ll_is_degenerate (indra/llprimitive/llmodel.cpp, LGPL 2.1).
/// The asymmetric edge comparisons match the reference's tolerance rule.
pub fn degenerate([a, b, c]: [Vec3; 3]) -> bool {
    let (ab, ac, cb) = (a - b, a - c, c - b);
    let (x, y, z) = (ab.length_squared(), ac.length_squared(), cb.length_squared());
    let balanced = x <= 100.0 * y && x <= 100.0 * z && y <= 100.0 * x && x <= 100.0 * z && z <= 100.0 * x && x <= 100.0 * y;
    let tolerance = if balanced { 1e-11 } else { 1e-7 };
    ab.cross(ac).length_squared() < tolerance || (b - a).cross(b - c).length_squared() < tolerance || x * z - ab.dot(cb).powi(2) == 0.0
}

/// Every occupied material slot keeps geometry, including on split models.
/// Empty source slots remain empty; instances do not add to this floor.
pub fn minimum_lod_triangles(model: &Model) -> usize {
    model.faces.iter().filter(|face| face.indices.len() >= 3).count()
}

/// The passes of LLModelPreview::genMeshOptimizerPerModel
/// (indra/newview/llmodelpreview.cpp): `eSimplificationMode`.
#[derive(Clone, Copy, PartialEq)]
enum LegacyPass {
    Full,
    NoNormals,
    NoUvs,
    NoTopology,
}

/// Port of LLModelPreview::genMeshOptimizerPerModel (llmodelpreview.cpp,
/// LGPL 2.1): the faces of `model` simplified together as one index list,
/// then each triangle given back to the face of its first corner. NoNormals
/// and NoUvs simplify through a shadow index list that welds the corners
/// with the same position (and UV), as meshopt_generateShadowIndexBufferMulti
/// does there: the first corner listed stands for the others. The reduced
/// model and its ratio (indices before / after), or `None` where the Legacy
/// function returns -1.
fn legacy_per_model(model: &Model, decimator: f32, error: f32, pass: LegacyPass) -> Option<(Model, f32)> {
    let size_indices = model.faces.iter().map(|face| face.indices.len()).sum::<usize>();
    if size_indices < 3 {
        return None;
    }
    let mut vertices = Vec::new();
    let mut combined = Vec::with_capacity(size_indices);
    let mut ranges = Vec::with_capacity(model.faces.len());
    for face in &model.faces {
        let start = vertices.len() as u32;
        combined.extend(face.indices.iter().map(|index| start + index));
        vertices.extend_from_slice(&face.vertices);
        ranges.push((start, vertices.len() as u32));
    }
    let source = if matches!(pass, LegacyPass::NoNormals | LegacyPass::NoUvs) {
        let mut first = std::collections::HashMap::new();
        combined
            .iter()
            .map(|index| {
                let vertex = &vertices[*index as usize];
                let uv = if pass == LegacyPass::NoNormals {
                    vertex.uv.map(f32::to_bits)
                } else {
                    [0; 2]
                };
                *first.entry((vertex.position.map(f32::to_bits), uv)).or_insert(*index)
            })
            .collect()
    } else {
        combined
    };
    let target = if decimator > 0.0 {
        ((size_indices as f32 / decimator).floor() as usize).clamp(3, size_indices)
    } else {
        3
    };
    let output = if pass == LegacyPass::NoTopology {
        meshopt::simplify_sloppy_decoder(&source, &vertices, target, error, None)
    } else {
        meshopt::simplify_decoder(&source, &vertices, target, error, meshopt::SimplifyOptions::None, None)
    };
    if output.len() < 3 {
        return None;
    }
    // A triangle goes to the face of its first corner; a welded corner may
    // stand in from another face, and its vertex is copied in, as there.
    let mut reduced = model.clone();
    let mut valid = 0;
    for (face, (start, end)) in reduced.faces.iter_mut().zip(&ranges) {
        let mut copied = std::collections::HashMap::new();
        face.vertices.clear();
        face.indices.clear();
        for triangle in output.as_chunks::<3>().0 {
            if !(*start..*end).contains(&triangle[0]) {
                continue;
            }
            for index in triangle {
                let slot = *copied.entry(*index).or_insert_with(|| {
                    face.vertices.push(vertices[*index as usize].clone());
                    face.vertices.len() as u32 - 1
                });
                face.indices.push(slot);
            }
        }
        if face.indices.len() >= 3 {
            valid += 1;
        }
    }
    (valid > 0).then(|| (reduced, size_indices as f32 / output.len() as f32))
}

/// Port of the MESH_OPTIMIZER_AUTO branch of
/// LLModelPreview::genMeshOptimizerLODs (llmodelpreview.cpp, LGPL 2.1), for
/// one model: the precise pass, then without normals, then without UVs,
/// each kept unless it misses the target by more than 1.8 times; then the
/// sloppy pass, with its correction and the return to the first decimator
/// as written there; the precise pass again if sloppy does worse.
fn legacy_lod(model: &Model, options: LodOptions, cancel: &AtomicBool) -> Result<Model, AssetError> {
    let source_triangles = model.triangles().max(1);
    // genMeshOptimizerLODs: base triangles / limit, or 0 for an error threshold
    let (decimator, error) = if options.error_only {
        (0.0, options.error)
    } else {
        (source_triangles as f32 / options.triangles.max(1) as f32, 1.0)
    };
    let mut current: Option<Model> = None;
    let mut run = |decimator: f32, pass: LegacyPass| -> Result<f32, AssetError> {
        if cancel.load(Ordering::Relaxed) {
            return Err(AssetError::invalid("cancelled"));
        }
        Ok(match legacy_per_model(model, decimator, error, pass) {
            Some((reduced, ratio)) => {
                current = Some(reduced);
                ratio
            }
            None => -1.0,
        })
    };
    let drift = 1.8;
    let mut precise = run(decimator, LegacyPass::Full)?;
    if precise < 0.0 || precise * drift < decimator {
        precise = run(decimator, LegacyPass::NoNormals)?;
    }
    if precise < 0.0 || precise * drift < decimator {
        precise = run(decimator, LegacyPass::NoUvs)?;
    }
    if precise < 0.0 || precise * drift < decimator {
        let mut last_working_decimator = 0.0;
        let mut last_working_ratio = f32::MAX;
        let mut sloppy = run(decimator, LegacyPass::NoTopology)?;
        if sloppy > 0.0 {
            last_working_decimator = decimator;
            last_working_ratio = sloppy;
        }
        // Sloppy tends to undershoot the target: a partial correction.
        if !options.error_only && (sloppy > decimator * 1.4 || sloppy < 0.0) {
            let corrected = decimator * (decimator / sloppy + 1.0) / 2.0;
            sloppy = run(corrected, LegacyPass::NoTopology)?;
        }
        if last_working_decimator > 0.0 && sloppy < last_working_ratio {
            sloppy = run(decimator, LegacyPass::NoTopology)?;
        }
        if sloppy < 0.0 {
            let step = 3.0f32.sqrt();
            let mut smaller = decimator / step;
            while sloppy < 0.0 && smaller > precise && smaller > 1.0 {
                sloppy = run(smaller, LegacyPass::NoTopology)?;
                smaller /= step;
            }
        }
        if sloppy < 0.0 || sloppy < precise {
            if precise < 0.0 {
                current = Some(model.clone());
            } else {
                run(decimator, LegacyPass::Full)?;
            }
        }
    }
    Ok(current.unwrap_or_else(|| model.clone()))
}

/// Port of LLModelPreview::genMeshOptimizerPerFace (llmodelpreview.cpp,
/// LGPL 2.1): one face simplified alone, `sloppy` for its NO_TOPOLOGY pass
/// (meshopt_simplifySloppy), else its FULL pass (meshopt_simplify with no
/// option, as LLMeshOptimizer::simplify). The new indices, or `None` where
/// the Legacy function returns -1 (fewer than one triangle left).
fn legacy_per_face(face: &Face, decimator: f32, error: f32, sloppy: bool) -> Option<Vec<u32>> {
    let size = face.indices.len();
    if size < 3 {
        return None;
    }
    let target = if decimator > 0.0 {
        ((size as f32 / decimator).floor() as usize).clamp(3, size)
    } else {
        3
    };
    let output = if sloppy {
        meshopt::simplify_sloppy_decoder(&face.indices, &face.vertices, target, error, None)
    } else {
        meshopt::simplify_decoder(&face.indices, &face.vertices, target, error, meshopt::SimplifyOptions::None, None)
    };
    (output.len() >= 3).then_some(output)
}

/// Port of the MESH_OPTIMIZER_PRECISE and MESH_OPTIMIZER_SLOPPY branches of
/// LLModelPreview::genMeshOptimizerLODs (llmodelpreview.cpp, LGPL 2.1): each
/// face reduced on its own with the model's decimator. Precise keeps a face
/// it could not reduce as it was; Sloppy falls back to the precise pass, and
/// a face neither can reduce is left empty, as there (the material floor
/// then gives it its one triangle back).
fn legacy_faces(model: &Model, options: LodOptions, sloppy: bool, cancel: &AtomicBool) -> Result<Model, AssetError> {
    let (decimator, error) = if options.error_only {
        (0.0, options.error)
    } else {
        (model.triangles().max(1) as f32 / options.triangles.max(1) as f32, 1.0)
    };
    let mut reduced = model.clone();
    for (face, source) in reduced.faces.iter_mut().zip(&model.faces) {
        if cancel.load(Ordering::Relaxed) {
            return Err(AssetError::invalid("cancelled"));
        }
        if source.indices.len() < 3 {
            continue;
        }
        let result = if sloppy {
            legacy_per_face(source, decimator, error, true).or_else(|| legacy_per_face(source, decimator, error, false))
        } else {
            legacy_per_face(source, decimator, error, false)
        };
        match result {
            Some(indices) => face.indices = indices,
            None if sloppy => face.indices.clear(),
            None => *face = source.clone(),
        }
    }
    Ok(reduced)
}

pub fn lod(model: &Model, options: LodOptions, cancel: &AtomicBool) -> Result<Model, AssetError> {
    if !options.error.is_finite() || !(0.0..=1.0).contains(&options.error) {
        return Err(AssetError::invalid("LOD error threshold"));
    }
    for face in &model.faces {
        if cancel.load(Ordering::Relaxed) {
            return Err(AssetError::invalid("cancelled"));
        }
        face.validate()?;
    }
    let mut reduced = if options.method == Method::Legacy {
        if !options.error_only && options.triangles <= minimum_lod_triangles(model) {
            // The per-material floor runs the Legacy passes itself; avoid a
            // whole-model reduction whose result would immediately be replaced.
            model.clone()
        } else {
            legacy_lod(model, options, cancel)?
        }
    } else if matches!(options.method, Method::Precise | Method::Sloppy) {
        legacy_faces(model, options, options.method == Method::Sloppy, cancel)?
    } else {
        let minimum = minimum_lod_triangles(model);
        let available = model.triangles().saturating_sub(minimum);
        let remaining = options.triangles.saturating_sub(minimum).min(available);
        let mut reduced = model.clone();
        for face in &mut reduced.faces {
            if cancel.load(Ordering::Relaxed) {
                return Err(AssetError::invalid("cancelled"));
            }
            if face.indices.is_empty() {
                continue;
            }
            // Reserve one triangle per occupied material before distributing
            // the remainder. Small faces must not round down to zero.
            let target = if options.error_only {
                3
            } else {
                let extra = (face.indices.len() / 3 - 1) as u128 * remaining as u128 / available.max(1) as u128;
                (1 + extra as usize) * 3
            };
            face.indices = if options.method == Method::Fast {
                meshopt::simplify_sloppy_decoder(&face.indices, &face.vertices, target, options.error, None)
            } else {
                meshopt::simplify_decoder(
                    &face.indices,
                    &face.vertices,
                    target,
                    options.error,
                    meshopt::SimplifyOptions::LockBorder,
                    None,
                )
            };
        }
        reduced
    };
    material_floor::enforce(model, &mut reduced, options, cancel)?;
    for face in &mut reduced.faces {
        if cancel.load(Ordering::Relaxed) {
            return Err(AssetError::invalid("cancelled"));
        }
        face.compact();
        if let Some(angle) = options.crease_angle {
            normals(face, angle)?;
        }
        face.validate()?;
    }
    Ok(reduced)
}

/// LLDAELoader::addVolumeFacesFromDomMesh: missing normals sum connected
/// unit triangle normals at each authored vertex without changing indices.
pub fn missing_normals(face: &mut Face) -> Result<(), AssetError> {
    face.validate_geometry()?;
    let mut sums = super::allocate(face.vertices.len(), Vec3::ZERO, "mesh normals memory")?;
    for triangle in face.indices.as_chunks::<3>().0 {
        let point = |i: u32| Vec3::from_array(face.vertices[i as usize].position);
        let normal = (point(triangle[1]) - point(triangle[0]))
            .cross(point(triangle[2]) - point(triangle[0]))
            .normalize_or_zero();
        for &index in triangle {
            sums[index as usize] += normal;
        }
    }
    for (vertex, sum) in face.vertices.iter_mut().zip(sums) {
        vertex.normal = sum.normalize_or_zero().to_array();
    }
    Ok(())
}

pub fn normals(face: &mut Face, crease_degrees: f32) -> Result<(), AssetError> {
    if !crease_degrees.is_finite() || !(0.0..=180.0).contains(&crease_degrees) {
        return Err(AssetError::invalid("normal crease angle"));
    }
    use std::collections::HashMap;
    face.validate_geometry()?;
    // LLModel::generateNormals skips faces whose faceted copy cannot use
    // 16-bit indices, including the fully smooth setting.
    if face.indices.len() > u16::MAX as usize {
        return Ok(());
    }
    let key = |p: [f32; 3]| p.map(|v| if v == 0.0 { 0 } else { v.to_bits() });
    if crease_degrees == 180.0 {
        // Keep authored vertex indices stable until Collada has associated
        // controller weights. Dense indexed faces need one sum per position,
        // rather than storing every adjacent triangle a second time.
        let mut sums = HashMap::<[u32; 3], Vec3>::new();
        for triangle in face.indices.as_chunks::<3>().0 {
            let point = |i: u32| Vec3::from_array(face.vertices[i as usize].position);
            let area = (point(triangle[1]) - point(triangle[0])).cross(point(triangle[2]) - point(triangle[0]));
            for &index in triangle {
                *sums.entry(key(face.vertices[index as usize].position)).or_default() += area;
            }
        }
        for vertex in &mut face.vertices {
            vertex.normal = sums
                .get(&key(vertex.position))
                .copied()
                .unwrap_or(Vec3::ZERO)
                .normalize_or_zero()
                .to_array();
        }
        return Ok(());
    }
    let mut by_position = HashMap::<[u32; 3], Vec<(Vec3, Vec3)>>::new();
    for triangle in face.indices.as_chunks::<3>().0 {
        let point = |i: u32| Vec3::from_array(face.vertices[i as usize].position);
        let area = (point(triangle[1]) - point(triangle[0])).cross(point(triangle[2]) - point(triangle[0]));
        let n = area.normalize_or_zero();
        for index in triangle {
            by_position
                .entry(key(face.vertices[*index as usize].position))
                .or_default()
                .push((n, area));
        }
    }
    let threshold = crease_degrees.to_radians().cos();
    // LLModel::generateNormals facets first: one authored vertex may need
    // different normals on opposite sides of a crease. UVs/weights survive.
    let mut vertices = Vec::new();
    let mut indices = Vec::with_capacity(face.indices.len());
    let mut remap = HashMap::new();
    for triangle in face.indices.as_chunks::<3>().0 {
        let point = |i: u32| Vec3::from_array(face.vertices[i as usize].position);
        let reference = (point(triangle[1]) - point(triangle[0]))
            .cross(point(triangle[2]) - point(triangle[0]))
            .normalize_or_zero();
        for &index in triangle {
            let mut vertex = face.vertices[index as usize].clone();
            vertex.normal = by_position[&key(vertex.position)]
                .iter()
                .filter(|(normal, _)| normal.dot(reference) >= threshold - 0.000001)
                .fold(Vec3::ZERO, |sum, (_, area)| sum + *area)
                .normalize_or_zero()
                .to_array();
            let identity = (
                key(vertex.position),
                key(vertex.normal),
                vertex.uv.map(f32::to_bits),
                vertex.joints,
                vertex.weights.map(f32::to_bits),
            );
            let next = vertices.len() as u32;
            let mapped = *remap.entry(identity).or_insert_with(|| {
                vertices.push(vertex);
                next
            });
            indices.push(mapped);
        }
    }
    face.vertices = vertices;
    face.indices = indices;
    face.validate()?;
    Ok(())
}

fn geometry(model: &Model) -> Result<(Vec<Vector>, Vec<[u32; 3]>), AssetError> {
    let mut vertices = Vec::new();
    let mut triangles = Vec::new();
    for face in &model.faces {
        face.validate()?;
        let start = vertices.len() as u32;
        vertices.extend(
            face.vertices
                .iter()
                .map(|v| Vector::new(v.position[0], v.position[1], v.position[2])),
        );
        for t in face.indices.as_chunks::<3>().0 {
            triangles.push([start + t[0], start + t[1], start + t[2]]);
        }
    }
    if vertices.len() > 1024 * 1024 || triangles.is_empty() {
        return Err(AssetError::TooLarge("physics geometry"));
    }
    Ok((vertices, triangles))
}
pub fn base_hull(model: &Model) -> Result<Hull, AssetError> {
    // generateHulls needs positions only. Copying the triangle list here
    // wastes substantial working memory for dense indexed source faces.
    let mut vertices = Vec::new();
    for face in &model.faces {
        face.validate()?;
        vertices.extend(
            face.vertices
                .iter()
                .map(|v| Vector::new(v.position[0], v.position[1], v.position[2])),
        );
    }
    if vertices.is_empty() || model.faces.iter().all(|face| face.indices.is_empty()) {
        return Err(AssetError::invalid("empty physics geometry"));
    }
    // A flat part (a single quad) has no volume: the hull of coplanar points
    // comes back as that plane, sometimes with only 2 of its points, and the
    // upload server refuses it (MAV_TOO_FEW_VERTICES, #4213). Such a part
    // takes its thin bounding box instead, as when no hull can be made.
    let (points, indices) = match try_convex_hull(&vertices) {
        Ok(hull) if has_volume(&hull.0, &hull.1) => hull,
        _ => {
            let mut min = Vector::splat(f32::MAX);
            let mut max = Vector::splat(f32::MIN);
            for p in &vertices {
                min = min.min(*p);
                max = max.max(*p);
            }
            if (max - min).length_squared() < 0.000000001 {
                return Err(AssetError::invalid("degenerate physics points"));
            }
            // At least 1% of the part's size thick, so that the hull keeps a
            // volume once its points are quantized into the asset.
            let center = (min + max) * 0.5;
            let size = (max - min).max(Vector::splat((max - min).max_element() * 0.01));
            bounding_box(center, size)
        }
    };
    bounded_hull(points, indices, 256)
}
/// The 8 corners of a box and its 12 triangles, wound outwards. Built here,
/// not by the hull maker, which flattens a thin box.
fn bounding_box(center: Vector, size: Vector) -> (Vec<Vector>, Vec<[u32; 3]>) {
    let corner = |i: u32| {
        center
            + Vector::new(
                if i & 1 == 0 { -0.5 } else { 0.5 },
                if i & 2 == 0 { -0.5 } else { 0.5 },
                if i & 4 == 0 { -0.5 } else { 0.5 },
            ) * size
    };
    let corners: Vec<_> = (0..8).map(corner).collect();
    let mut indices = Vec::with_capacity(12);
    for [a, b, c, d] in [[0, 2, 6, 4], [1, 3, 7, 5], [0, 1, 5, 4], [2, 3, 7, 6], [0, 1, 3, 2], [4, 5, 7, 6]] {
        let [pa, pb, pc, pd] = [a, b, c, d].map(|i: u32| corners[i as usize]);
        let outward = (pb - pa).cross(pc - pa).dot((pa + pb + pc + pd) * 0.25 - center) > 0.0;
        if outward {
            indices.extend([[a, b, c], [a, c, d]]);
        } else {
            indices.extend([[a, c, b], [a, d, c]]);
        }
    }
    (corners, indices)
}
/// Whether a hull encloses a volume: at least 4 points, and a volume (sum of
/// the tetrahedra its triangles make with the origin) that is not negligible
/// next to the cube of its extent.
fn has_volume(points: &[Vector], indices: &[[u32; 3]]) -> bool {
    if points.len() < 4 {
        return false;
    }
    let (mut min, mut max) = (Vector::splat(f32::MAX), Vector::splat(f32::MIN));
    for p in points {
        min = min.min(*p);
        max = max.max(*p);
    }
    let extent = (max - min).max_element();
    let volume = indices
        .iter()
        .filter_map(|t| {
            Some([
                *points.get(t[0] as usize)?,
                *points.get(t[1] as usize)?,
                *points.get(t[2] as usize)?,
            ])
        })
        .map(|[a, b, c]| (a - min).dot((b - min).cross(c - min)))
        .sum::<f32>()
        .abs()
        / 6.0;
    volume > extent * extent * extent * 1e-6
}
/// A piece of the decomposition fitted to the "vertices per hull" limit.
/// LLConvexDecompositionVHACD::executeStage keeps every hull V-HACD
/// returns, past the limit too: V-HACD 4.1 can return one (a 66-point piece
/// under a 32 limit, from a light Lowest level), which made Aurora fail the
/// whole shape (round 14 grid test). The piece is brought down to the limit
/// the way a single hull is (bounded_hull: its farthest points, then their
/// hull), which keeps the setting stricter than the reference viewers.
/// Every piece kept meets the base hull's rule (`has_volume`: four points
/// at least, enclosing a volume), since the upload server refuses a hull of
/// fewer (MAV_TOO_FEW_VERTICES): a piece that does not, as V-HACD returned
/// it or once fitted (a limit of 3 leaves a triangle), is left out, and the
/// shape fails only when none is left.
pub(super) fn fit_hull(hull: Hull, maximum: u32) -> Option<Hull> {
    let maximum = maximum as usize;
    let hull = if hull.vertices.len() <= maximum {
        hull
    } else {
        let points = hull.vertices.iter().map(|v| Vector::new(v[0], v[1], v[2])).collect();
        bounded_hull(points, hull.indices, maximum).ok()?
    };
    let points: Vec<Vector> = hull.vertices.iter().map(|v| Vector::new(v[0], v[1], v[2])).collect();
    has_volume(&points, &hull.indices).then_some(hull)
}
fn bounded_hull(points: Vec<Vector>, indices: Vec<[u32; 3]>, maximum: usize) -> Result<Hull, AssetError> {
    if points.len() <= maximum {
        return Ok(Hull {
            vertices: points.iter().map(|p| [p.x, p.y, p.z]).collect(),
            indices,
        });
    }
    // Farthest-point sampling preserves extremes and distributes the limited
    // hull vertices over its surface. Distances are updated incrementally;
    // it never compares all pairs or allocates a quadratic matrix.
    let mut selected = Vec::new();
    let mut distances = vec![f32::MAX; points.len()];
    let mut next = points
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.x.total_cmp(&b.1.x))
        .map(|(i, _)| i)
        .ok_or_else(|| AssetError::invalid("empty hull"))?;
    while selected.len() < maximum {
        selected.push(points[next]);
        for (i, p) in points.iter().enumerate() {
            distances[i] = distances[i].min((*p - points[next]).length_squared());
        }
        let Some((index, distance)) = distances.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)) else {
            break;
        };
        if *distance <= 0.0000000001 {
            break;
        }
        next = index;
    }
    if selected.len() == 3 {
        return Ok(Hull {
            vertices: selected.iter().map(|p| [p.x, p.y, p.z]).collect(),
            indices: vec![[0, 1, 2]],
        });
    }
    let (points, indices) = try_convex_hull(&selected).map_err(|_| AssetError::invalid("simplified hull"))?;
    Ok(Hull {
        vertices: points.iter().map(|p| [p.x, p.y, p.z]).collect(),
        indices,
    })
}
pub fn analyze(model: &Model, options: PhysicsOptions, cancel: &AtomicBool) -> Result<Physics, AssetError> {
    analyze_progress(model, options, cancel, &AtomicU32::new(0))
}
pub fn analyze_progress(model: &Model, options: PhysicsOptions, cancel: &AtomicBool, progress: &AtomicU32) -> Result<Physics, AssetError> {
    if !(1000..=16000000).contains(&options.resolution)
        || !(1..=256).contains(&options.max_hulls)
        || !(3..=256).contains(&options.max_vertices)
        || !options.tolerance.is_finite()
        || !(0.0001..=99.0).contains(&options.tolerance)
        || options.fill_mode > 2
    {
        return Err(AssetError::invalid("physics parameters"));
    }
    let (vertices, triangles) = geometry(model)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(AssetError::invalid("cancelled"));
    }
    let points: Vec<_> = vertices.iter().map(|p| [p.x, p.y, p.z]).collect();
    let hulls = super::vhacd::analyze(&points, &triangles, options, cancel, progress)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(AssetError::invalid("cancelled"));
    }
    if hulls.is_empty() || hulls.len() > 256 {
        return Err(AssetError::invalid("empty or excessive physics hulls"));
    }
    Ok(Physics {
        hulls,
        base: Some(base_hull(model)?),
    })
}
