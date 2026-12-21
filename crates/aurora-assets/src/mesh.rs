// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llcharacter/lljoint.h, newview/llmeshrepository.cpp,
//   newview/llmeshrepository.h, llprimitive/llmodel.cpp,
//   llprimitive/llmodel.h, llprimitive/llprimitive.cpp,
//   llprimitive/llprimitive.h, llcommon/llsdserialize.cpp,
//   llmath/llvolume.cpp, llmath/llvolume.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, the mesh creator for
//     export)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Second Life mesh assets: header, LOD geometry and skin info.
//!
//! Ported from the Second Life / Firestorm viewer sources (originally LGPL 2.1):
//! - `indra/newview/llmeshrepository.cpp` / `.h` (`LLMeshHeader::fromLLSD`,
//!   `LLMeshRepoThread::headerReceived`, `getActualMeshLOD`)
//! - `indra/llmath/llvolume.cpp` (`LLVolume::unpackVolumeFacesInternal`)
//! - `indra/llprimitive/llmodel.cpp` (`LLMeshSkinInfo::fromLLSD`)
//! - `indra/llcommon/llsdserialize.cpp` (`LLUZipHelper::unzip_llsd`)
//!
//! Copyright (C) 2010-2024, Linden Research, Inc. and the Firestorm project.
//!
//! Conventions:
//! - Positions are in the mesh's normalized object space (as stored; the
//!   object scale is applied by the renderer). Coordinates are SL's
//!   right-handed Z-up frame.
//! - Matrices are converted to glam's column-vector convention. LL stores 16
//!   reals as `mMatrix[row][col]` of a row-vector matrix (`v' = v * M`,
//!   translation in elements 12..14); loading those 16 values with
//!   `Mat4::from_cols_array` yields the transposed, column-vector equivalent,
//!   so `glam_matrix * v` == LL's `v * M`. LL's `bind_pose = bind_shape *
//!   inv_bind` (row-vector) is therefore `inverse_bind[i] * bind_shape` here.
//! - Sculpt mirror/invert flags (applied by LL from `LLVolumeParams`) are not
//!   applied; callers handle them.

#[cfg(all(target_arch = "x86_64", target_os = "windows"))]
mod order16;

mod inflate;

use aurora_llsd::{Llsd, LlsdError};
use glam::Mat4;

use crate::AssetError;

/// `MAX_MESH_VERSION` from `llmeshrepository.cpp`.
pub const MAX_MESH_VERSION: i32 = 999;
/// Number of bytes the viewer fetches for the header (`MESH_HEADER_SIZE`).
pub const MESH_HEADER_SIZE: usize = 4096;
/// Upper bound on a decompressed mesh section.
pub const MAX_DECOMPRESSED_SIZE: usize = 32 * 1024 * 1024;

const LOD_KEYS: [&str; 4] = ["lowest_lod", "low_lod", "medium_lod", "high_lod"];
/// Faces decoded from one LOD: an object never has more texture entries
/// (`LLPrimitive::setNumTEs` takes a U8, indra/llprimitive/llprimitive.cpp),
/// and uploads stop at 8 (`LL_SCULPT_MESH_MAX_FACES`).
const MAX_MESH_FACES: usize = 255;
/// Vertices of one face: its indices are U16, and
/// `LLVolume::unpackVolumeFacesInternal` refuses the LOD past this.
const MAX_FACE_VERTICES: usize = 65535;
/// Entries of each joint list of a skin. Uploads stop at 110
/// (`LL_MAX_JOINTS_PER_MESH_OBJECT`, indra/llcharacter/lljoint.h) and
/// weights address 255 joints; a longer list can only be filler.
const MAX_SKIN_JOINTS: usize = 1024;

/// Parsed mesh asset header. All ranges are `(offset, size)` with the offset
/// relative to the start of the asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeshHeader {
    pub header_size: usize,
    /// 0 = lowest_lod, 1 = low_lod, 2 = medium_lod, 3 = high_lod.
    pub lods: [Option<(usize, usize)>; 4],
    pub skin: Option<(usize, usize)>,
    pub physics_convex: Option<(usize, usize)>,
    pub physics_mesh: Option<(usize, usize)>,
    pub version: i32,
    /// "creator": the resident who uploaded the mesh (LLMeshHeader's
    /// mCreatorId), nil when the header has none. The object exporter's
    /// rights read it (LLMeshRepository::getCreatorFromHeader).
    pub creator: uuid::Uuid,
}

impl MeshHeader {
    /// Port of `LLMeshRepository::getActualMeshLOD`: the requested LOD if
    /// present, else the next lower one, else the next higher one.
    pub fn actual_lod(&self, lod: usize) -> Option<usize> {
        let lod = lod.min(3);
        if self.lods[lod].is_some() {
            return Some(lod);
        }
        (0..lod)
            .rev()
            .find(|&i| self.lods[i].is_some())
            .or_else(|| (lod + 1..4).find(|&i| self.lods[i].is_some()))
    }
}

fn llsd_err(e: LlsdError, what: &'static str) -> AssetError {
    match e {
        LlsdError::Eof => AssetError::Truncated(what),
        LlsdError::TooLarge => AssetError::TooLarge(what),
        other => AssetError::Llsd(other),
    }
}

/// Parse the binary LLSD mesh header at the start of a mesh asset.
///
/// `data` must contain at least the whole header (the viewer fetches the first
/// 4096 bytes). Offsets in the header are relative to its end; the returned
/// ranges are absolute.
pub fn parse_mesh_header(data: &[u8]) -> Result<MeshHeader, AssetError> {
    if data.is_empty() {
        return Err(AssetError::Truncated("mesh header"));
    }
    let (hdr, header_size) = aurora_llsd::from_binary(data).map_err(|e| llsd_err(e, "mesh header"))?;
    if !hdr.is_map() {
        return Err(AssetError::invalid("mesh header is not a map"));
    }
    let version = hdr["version"].as_i32();
    if version > MAX_MESH_VERSION {
        return Err(AssetError::Unsupported(format!("mesh version {version}")));
    }
    if hdr.has("404") {
        return Err(AssetError::invalid("mesh header marked 404"));
    }
    let range = |key: &str| -> Option<(usize, usize)> {
        let block = &hdr[key];
        let offset = block["offset"].as_i32();
        let size = block["size"].as_i32();
        if offset < 0 || size <= 0 {
            return None;
        }
        Some((header_size.checked_add(offset as usize)?, size as usize))
    };
    let lods = [range(LOD_KEYS[0]), range(LOD_KEYS[1]), range(LOD_KEYS[2]), range(LOD_KEYS[3])];
    if lods.iter().all(Option::is_none) {
        // LL marks such headers as 404 in getActualMeshLOD.
        return Err(AssetError::invalid("mesh header has no LOD"));
    }
    Ok(MeshHeader {
        header_size,
        lods,
        skin: range("skin"),
        physics_convex: range("physics_convex"),
        physics_mesh: range("physics_mesh"),
        version,
        creator: hdr["creator"].as_uuid(),
    })
}

/// Inflate a zlib block, refusing output larger than `MAX_DECOMPRESSED_SIZE`.
/// Like `LLUZipHelper::unzip_llsd`, the zlib stream must be complete.
pub(crate) fn inflate_capped(input: &[u8]) -> Result<Vec<u8>, AssetError> {
    use flate2::{Decompress, FlushDecompress, Status};

    if input.is_empty() {
        return Err(AssetError::Truncated("compressed mesh section"));
    }
    let mut d = Decompress::new(true);
    let mut out: Vec<u8> = Vec::with_capacity(input.len().saturating_mul(4).clamp(4096, MAX_DECOMPRESSED_SIZE + 1));
    loop {
        if out.len() == out.capacity() {
            if out.len() > MAX_DECOMPRESSED_SIZE {
                return Err(AssetError::TooLarge("decompressed mesh section"));
            }
            let grow = out.capacity().max(4096).min(MAX_DECOMPRESSED_SIZE + 1 - out.len());
            out.reserve_exact(grow);
        }
        let before_in = d.total_in();
        let before_out = d.total_out();
        let rest = input.get(before_in as usize..).unwrap_or(&[]);
        let status = d
            .decompress_vec(rest, &mut out, FlushDecompress::None)
            .map_err(|e| AssetError::Decompress(e.to_string()))?;
        if status == Status::StreamEnd {
            break;
        }
        if d.total_in() == before_in && d.total_out() == before_out {
            return Err(AssetError::Truncated("zlib stream"));
        }
    }
    if out.len() > MAX_DECOMPRESSED_SIZE {
        return Err(AssetError::TooLarge("decompressed mesh section"));
    }
    Ok(out)
}

/// `LLUZipHelper::unzip_llsd`: inflate then parse binary LLSD.
pub(crate) fn unzip_llsd(section: &[u8]) -> Result<Llsd, AssetError> {
    let raw = inflate_capped(section)?;
    let (v, _) = aurora_llsd::from_binary(&raw).map_err(|e| llsd_err(e, "mesh section llsd"))?;
    Ok(v)
}

/// One submesh (texture entry) of a mesh LOD.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshFace {
    pub positions: Vec<[f32; 3]>,
    /// Empty when the asset has no normals.
    pub normals: Vec<[f32; 3]>,
    /// Empty when the asset has no texture coordinates.
    pub uvs: Vec<[f32; 2]>,
    /// Triangle list.
    pub indices: Vec<u16>,
    /// Per-vertex joint indices into [`SkinInfo::joint_names`]; empty if not rigged.
    pub joints: Vec<[u8; 4]>,
    /// Per-vertex weights matching `joints`, normalized to sum to 1.
    pub weights: Vec<[f32; 4]>,
    /// The scale the uploader took out to normalize the mesh
    /// (`NormalizedScale`, LLModel::writeModel): its tangents are found in
    /// these proportions (LLVolumeFace::cacheOptimize). `None` for 1.
    pub normalized_scale: Option<[f32; 3]>,
}

impl MeshFace {
    /// True for `NoGeometry` placeholder faces and faces whose data was unusable.
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty() || self.positions.is_empty()
    }
}

#[inline]
fn u16_at(b: &[u8], i: usize) -> u16 {
    match b.get(2 * i..2 * i + 2) {
        Some(s) => u16::from_le_bytes([s[0], s[1]]),
        None => 0,
    }
}

/// Expand a complete 16-bit position, normal or UV stream with a common
/// domain on all axes. Derived levels use the same rounding as the asset
/// reader, but a truncated cache record must be rejected, never padded.
pub fn expand_grid<const N: usize>(bytes: &[u8], scale: f32, offset: f32) -> Option<Vec<[f32; N]>> {
    if !matches!(N, 2 | 3) || !bytes.len().is_multiple_of(2 * N) {
        return None;
    }
    Some(decode_components(bytes, bytes.len() / (2 * N), [scale; N], [offset; N]))
}

/// Decode full little-endian records without a bounds check per component.
/// As before, a short normal/UV stream contributes zero for any missing word.
#[cfg(all(target_arch = "x86_64", target_os = "windows"))]
fn decode_components<const N: usize>(bytes: &[u8], count: usize, scale: [f32; N], offset: [f32; N]) -> Vec<[f32; N]> {
    use glam::Vec4;
    let words = bytes.as_chunks::<2>().0;
    let records = words.as_chunks::<N>().0;
    // Eight records form two sets of N consecutive groups of four words.
    // Cycle the scale and offset in stream order to avoid a transpose.
    let (batches, _) = records[..records.len().min(count)].as_chunks::<8>();
    let factors = std::array::from_fn::<_, N, _>(|k| Vec4::from_array(std::array::from_fn(|i| scale[(k * 4 + i) % N])));
    let offsets = std::array::from_fn::<_, N, _>(|k| Vec4::from_array(std::array::from_fn(|i| offset[(k * 4 + i) % N])));
    // Dividing by 65536 is exact. Add the small residual separately
    // because multiplying by a single rounded reciprocal of 65535 changes
    // 512 of the 65536 inputs. The exhaustive test checks the final bits.
    const BASE: f32 = 1.0 / 65536.0;
    const RESIDUAL: f32 = BASE / 65535.0;
    let mut out = Vec::with_capacity(count.div_ceil(8));
    for batch in batches {
        let lanes = batch.as_flattened().as_chunks::<4>().0;
        let mut group = [[0.0; N]; 8];
        let dest = group.as_flattened_mut().as_chunks_mut::<4>().0;
        for k in 0..2 * N {
            let x = Vec4::from_array(lanes[k].map(|v| u16::from_le_bytes(v) as f32));
            let unit = x * BASE + x * RESIDUAL;
            dest[k] = (unit * factors[k % N] + offsets[k % N]).to_array();
        }
        out.push(group);
    }
    // Complete partial records exactly as the scalar decoder does, including
    // a trailing odd byte or a normal/UV stream shorter than the positions.
    let mut out = out.into_flattened();
    for j in out.len()..count {
        out.push(std::array::from_fn(|k| {
            (u16_at(bytes, j * N + k) as f32 / 65535.0) * scale[k] + offset[k]
        }));
    }
    out
}

#[cfg(not(all(target_arch = "x86_64", target_os = "windows")))]
fn decode_components<const N: usize>(bytes: &[u8], count: usize, scale: [f32; N], offset: [f32; N]) -> Vec<[f32; N]> {
    let words = bytes.as_chunks::<2>().0;
    let records = words.as_chunks::<N>().0;
    let mut out = Vec::with_capacity(count);
    let convert = |k: usize, value: u16| (value as f32 / 65535.0) * scale[k] + offset[k];
    out.extend(
        records
            .iter()
            .take(count)
            .map(|p| std::array::from_fn(|k| convert(k, u16::from_le_bytes(p[k])))),
    );
    for j in out.len()..count {
        out.push(std::array::from_fn(|k| convert(k, u16_at(bytes, j * N + k))));
    }
    out
}

fn vec3_llsd(v: &Llsd) -> [f32; 3] {
    v.as_vec3()
}

fn vec2_llsd(v: &Llsd) -> [f32; 2] {
    [v.at(0).as_f32(), v.at(1).as_f32()]
}

/// The declared texture-entry slots of a complete LOD, including empty
/// submeshes. Its LLSD array starts with its length. Large LODs are fully
/// validated later by the geometry decoder.
pub fn mesh_lod_face_count(section: &[u8]) -> Result<usize, AssetError> {
    use flate2::{Decompress, FlushDecompress, Status};
    let mut prefix = [0; 64];
    let mut inflater = Decompress::new(true);
    let input = &section[..section.len().min(1024)];
    let status = inflater
        .decompress(input, &mut prefix, FlushDecompress::None)
        .map_err(|e| AssetError::Decompress(e.to_string()))?;
    let raw = &prefix[..inflater.total_out() as usize];
    if status != Status::StreamEnd && (raw.len() == prefix.len() || input.len() < section.len()) {
        let payload = raw.strip_prefix(b"<? LLSD/Binary ?>").map_or(raw, |rest| rest.trim_ascii_start());
        if let [b'[', a, b, c, d, ..] = payload {
            let count = u32::from_be_bytes([*a, *b, *c, *d]) as usize;
            if count == 0 || count > MAX_DECOMPRESSED_SIZE - 6 {
                return Err(AssetError::invalid("invalid mesh face count"));
            }
            return Ok(count.min(MAX_MESH_FACES));
        }
        if payload.first().is_some_and(|c| *c != b'[') && !b"<? LLSD/Binary ?>".starts_with(payload) {
            return Err(AssetError::invalid("mesh LOD is not an array"));
        }
    }

    // Validate small blocks that fit the probe. An unusually long legal
    // binary preamble (or many empty DEFLATE blocks) can hide the array
    // header from the probe; the asset reader still accepts those LODs.
    decode_mesh_lod(section).map(|faces| faces.len())
}

/// Decode one compressed LOD block (port of `LLVolume::unpackVolumeFacesInternal`).
///
/// Face order matches the texture entry order; `NoGeometry` submeshes are kept as
/// empty faces.
pub fn decode_mesh_lod(section: &[u8]) -> Result<Vec<MeshFace>, AssetError> {
    inflate::with_bytes(section, parse_lod)?
}

/// Decode a level in a shared reply. When the same level is needed again
/// for a generated variant, its expanded bytes may still be available.
/// The range is relative to the beginning of the reply.
pub fn decode_mesh_lod_part(part: &std::sync::Arc<Vec<u8>>, range: std::ops::Range<usize>) -> Result<Vec<MeshFace>, AssetError> {
    inflate::from_part(part, range, parse_lod)?
}

const BLOB_KEYS: [&str; 5] = ["Position", "Normal", "TexCoord0", "TriangleList", "Weights"];

fn parse_lod(raw: &[u8]) -> Result<Vec<MeshFace>, AssetError> {
    let bad = |e| llsd_err(e, "mesh section llsd");
    if let Some(records) = aurora_llsd::binary::from_binary_records(raw, &BLOB_KEYS, MAX_MESH_FACES).map_err(bad)?
        && !records.is_empty()
    {
        return records
            .iter()
            .enumerate()
            .map(|(i, r)| decode_face(i, &r.fields, r.blobs))
            .collect();
    }
    // Preserve the usual diagnostics and handling of non-map entries
    // and surplus faces in non-standard assets.
    let (mdl, _) = aurora_llsd::from_binary(raw).map_err(bad)?;
    let submeshes = match &mdl {
        Llsd::Array(a) => a.as_slice(),
        _ => return Err(AssetError::invalid("mesh LOD is not an array")),
    };
    if submeshes.is_empty() {
        return Err(AssetError::invalid("mesh LOD has no faces"));
    }
    if submeshes.len() > MAX_MESH_FACES {
        log::warn!("mesh LOD: {} faces, keeping the first {MAX_MESH_FACES}", submeshes.len());
    }
    submeshes
        .iter()
        .take(MAX_MESH_FACES)
        .enumerate()
        .map(|(i, s)| decode_face(i, s, [None; 5]))
        .collect()
}

fn decode_face(face_index: usize, sm: &Llsd, [pos, norm, tc, idx, weights]: [Option<&[u8]>; 5]) -> Result<MeshFace, AssetError> {
    let mut face = MeshFace::default();
    if sm.has("NoGeometry") {
        return Ok(face);
    }
    let pos = pos.unwrap_or_else(|| sm["Position"].as_binary());
    let norm = norm.unwrap_or_else(|| sm["Normal"].as_binary());
    let tc = tc.unwrap_or_else(|| sm["TexCoord0"].as_binary());
    let idx = idx.unwrap_or_else(|| sm["TriangleList"].as_binary());

    let mut num_indices = idx.len() / 2;
    if !num_indices.is_multiple_of(3) {
        log::warn!("mesh face {face_index}: index count {num_indices} not divisible by 3, discarding incomplete triangle");
        num_indices -= num_indices % 3;
    }
    if num_indices < 3 {
        log::debug!("mesh face {face_index}: empty face");
        return Ok(face);
    }

    let num_verts = pos.len() / 6;
    if num_verts == 0 {
        log::warn!("mesh face {face_index}: indices without vertices");
        return Ok(face);
    }
    if num_verts > MAX_FACE_VERTICES {
        // like LL, the whole LOD is unusable
        log::warn!("mesh face {face_index}: {num_verts} vertices, more than U16 indices reach");
        return Err(AssetError::TooLarge("mesh face vertex count"));
    }

    // Most faces have no out-of-range indices. A single maximum over the
    // complete triangles lets the common case copy the stream in one pass.
    let words = &idx.as_chunks::<2>().0[..num_indices];
    let indices = words.iter().copied().map(u16::from_le_bytes);
    if indices.clone().max().is_some_and(|max| usize::from(max) < num_verts) {
        face.indices = indices.collect();
    } else {
        face.indices.reserve(num_indices);
        for row in words.as_chunks::<3>().0 {
            let tri = row.map(u16::from_le_bytes);
            if tri.iter().all(|&v| usize::from(v) < num_verts) {
                face.indices.extend_from_slice(&tri);
            }
        }
        let dropped = (num_indices - face.indices.len()) / 3;
        log::warn!("mesh face {face_index}: dropped {dropped} triangles with out-of-range indices");
    }
    if face.indices.is_empty() {
        return Ok(face);
    }

    if sm.has("NormalizedScale") {
        let s = vec3_llsd(&sm["NormalizedScale"]);
        face.normalized_scale = s.iter().all(|v| v.is_finite() && *v > 0.0).then_some(s);
    }
    let min_pos = vec3_llsd(&sm["PositionDomain"]["Min"]);
    let max_pos = vec3_llsd(&sm["PositionDomain"]["Max"]);
    let pos_range = [max_pos[0] - min_pos[0], max_pos[1] - min_pos[1], max_pos[2] - min_pos[2]];
    face.positions = decode_components(pos, num_verts, pos_range, min_pos);

    if !norm.is_empty() {
        face.normals = decode_components(norm, num_verts, [2.0; 3], [-1.0; 3]);
    }

    if !tc.is_empty() {
        let min_tc = vec2_llsd(&sm["TexCoord0Domain"]["Min"]);
        let max_tc = vec2_llsd(&sm["TexCoord0Domain"]["Max"]);
        let tc_range = [max_tc[0] - min_tc[0], max_tc[1] - min_tc[1]];
        face.uvs = decode_components(tc, num_verts, tc_range, min_tc);
    }

    if let Some(values) = weights.or_else(|| sm.has("Weights").then(|| sm["Weights"].as_binary())) {
        let (joints, weights) = unpack_weights(face_index, values, num_verts);
        face.joints = joints;
        face.weights = weights;
    }
    Ok(face)
}

/// The order the Legacy Viewer draws the triangles of a mesh face in: it
/// reorders every face for the GPU's vertex cache once the mesh is loaded
/// (end of LLVolumeFace::cacheOptimize, indra/llmath/llvolume.cpp, originally
/// LGPL 2.1: meshopt_optimizeVertexCache on the welded vertices). Nothing
/// sorts the triangles of one face by depth afterwards, so the strand cards
/// of a blended mesh hair blend and hide one another in this order, the one
/// its creator saw (#935). Indices out of range leave the face as it is.
pub fn legacy_triangle_order(indices: &mut [u16], vertex_count: usize) {
    if indices.len() < 6 || !indices.len().is_multiple_of(3) || indices.iter().any(|&i| usize::from(i) >= vertex_count) {
        return;
    }
    let wide: Vec<u32> = indices.iter().map(|&i| u32::from(i)).collect();
    for (to, from) in indices.iter_mut().zip(meshopt::optimize_vertex_cache(&wide, vertex_count)) {
        // (every output index is one of the input ones, below vertex_count)
        *to = from as u16;
    }
}

/// Produce the same draw order as [`legacy_triangle_order`]. Returns true
/// when the native u16 index path handled this face, false for the library fallback
/// or invalid input. The caller never needs to repeat the sort.
pub fn adaptive_triangle_order(indices: &mut [u16], vertex_count: usize) -> bool {
    #[cfg(all(target_arch = "x86_64", target_os = "windows"))]
    if order16::reorder(indices, vertex_count) {
        return true;
    }
    legacy_triangle_order(indices, vertex_count);
    false
}

/// Packed weight format: per vertex up to 4 `(joint u8, weight u16 LE)` pairs,
/// terminated by a 0xFF joint byte unless all 4 influences are present.
fn unpack_weights(face_index: usize, mut w: &[u8], num_verts: usize) -> (Vec<[u8; 4]>, Vec<[f32; 4]>) {
    const FULL: [f32; 4] = [1.0, 0.0, 0.0, 0.0];

    #[inline]
    fn weight(lo: u8, hi: u8) -> f32 {
        (f32::from(u16::from_le_bytes([lo, hi])) / 65535.0).clamp(0.001, 0.999)
    }

    let mut joints = Vec::with_capacity(num_verts);
    let mut weights = Vec::with_capacity(num_verts);
    while !w.is_empty() && joints.len() < num_verts {
        // One and two influences are frequent. Check every joint byte:
        // a terminator in an earlier slot belongs to a shorter record.
        if let [joint, _, _, 0xff, rest @ ..] = w
            && *joint != 0xff
        {
            joints.push([*joint, 0, 0, 0]);
            weights.push(FULL);
            w = rest;
            continue;
        }
        if let [j0, a0, b0, j1, a1, b1, 0xff, rest @ ..] = w
            && *j0 != 0xff
            && *j1 != 0xff
        {
            let (x, y) = (weight(*a0, *b0), weight(*a1, *b1));
            let sum = x + y;
            let pair = if sum == 1.0 {
                [x, y, 0.0, 0.0]
            } else {
                [x / sum, y / sum, 0.0, 0.0]
            };
            joints.push([*j0, *j1, 0, 0]);
            weights.push(pair);
            w = rest;
            continue;
        }
        let mut j = [0; 4];
        let mut a = [0.0; 4];
        for k in 0..4 {
            match w {
                [0xff, rest @ ..] => {
                    w = rest;
                    break;
                }
                [joint, lo, hi, rest @ ..] => {
                    j[k] = *joint;
                    a[k] = weight(*lo, *hi);
                    w = rest;
                }
                _ => {
                    w = &[];
                    break;
                }
            }
        }
        // Every complete influence is positive. A single one normalizes to
        // exactly 1, just like the default for an empty vertex.
        if a[1] == 0.0 {
            a = FULL;
        } else {
            let sum: f32 = a.iter().sum();
            if sum != 1.0 {
                a = a.map(|v| v / sum);
            }
        }
        joints.push(j);
        weights.push(a);
    }
    if joints.len() != num_verts || !w.is_empty() {
        log::warn!("mesh face {face_index}: vertex weight count does not match vertex count");
        joints.resize(num_verts, [0; 4]);
        weights.resize(num_verts, FULL);
    }
    (joints, weights)
}

/// Skin binding (port of `LLMeshSkinInfo`). See the module docs for matrix conventions.
#[derive(Debug, Clone, PartialEq)]
pub struct SkinInfo {
    pub joint_names: Vec<String>,
    pub inverse_bind: Vec<Mat4>,
    pub bind_shape: Mat4,
    pub alt_inverse_bind: Vec<Mat4>,
    pub pelvis_offset: f32,
    pub lock_scale_if_joint_position: bool,
}

impl Default for SkinInfo {
    fn default() -> Self {
        Self {
            joint_names: Vec::new(),
            inverse_bind: Vec::new(),
            bind_shape: Mat4::IDENTITY,
            alt_inverse_bind: Vec::new(),
            pelvis_offset: 0.0,
            lock_scale_if_joint_position: false,
        }
    }
}

impl SkinInfo {
    /// LL's `mBindPoseMatrix[i]` (bind shape followed by inverse bind), in
    /// column-vector form: `inverse_bind[i] * bind_shape`.
    pub fn bind_pose(&self, i: usize) -> Option<Mat4> {
        self.inverse_bind.get(i).map(|ib| *ib * self.bind_shape)
    }
}

/// 16 LLSD reals (LL row-major, row-vector convention) to a glam matrix.
fn mat4_from_llsd(v: &Llsd) -> Mat4 {
    let mut a = [0f32; 16];
    for (i, e) in a.iter_mut().enumerate() {
        *e = v.at(i).as_f32();
    }
    Mat4::from_cols_array(&a)
}

/// Decode a compressed skin block (port of `LLMeshSkinInfo::fromLLSD`).
pub fn decode_skin(section: &[u8]) -> Result<SkinInfo, AssetError> {
    inflate::with_skin(section, parse_skin)?
}

fn parse_skin(raw: &[u8]) -> Result<SkinInfo, AssetError> {
    let record = aurora_llsd::binary::from_binary_rows::<16, 2>(raw, &["inverse_bind_matrix", "alt_inverse_bind_matrix"], MAX_SKIN_JOINTS)
        .map_err(|e| llsd_err(e, "mesh section llsd"))?;
    let mut skin = record.fields;
    let [inverse, alternate] = record.tables;
    if !skin.is_map() {
        return Err(AssetError::invalid("mesh skin is not a map"));
    }
    let mut info = SkinInfo::default();
    let lists = ["joint_names", "inverse_bind_matrix", "alt_inverse_bind_matrix"];
    if lists.iter().any(|k| skin[*k].len() > MAX_SKIN_JOINTS) {
        return Err(AssetError::TooLarge("mesh skin joint count"));
    }

    if let Llsd::Map(map) = &mut skin
        && let Some(Llsd::Array(names)) = map.remove("joint_names")
    {
        info.joint_names = names
            .into_iter()
            .map(|name| match name {
                Llsd::String(s) | Llsd::Uri(s) => s,
                value => value.to_string_value(),
            })
            .collect();
    }

    let matrices = |rows: Option<aurora_llsd::binary::RealRows<'_, 16>>, key: &str| match rows {
        Some(table) => table.into_f32().map(|row| Mat4::from_cols_array(&row)).collect(),
        None => skin[key].as_array().iter().map(mat4_from_llsd).collect(),
    };
    if inverse.is_some() || skin.has("inverse_bind_matrix") {
        info.inverse_bind = matrices(inverse, "inverse_bind_matrix");
        if info.joint_names.len() != info.inverse_bind.len() {
            log::warn!("mesh skin: joints vs bind matrix count mismatch, dropping joint bindings");
            info.joint_names.clear();
            info.inverse_bind.clear();
        }
    }

    if skin.has("bind_shape_matrix") {
        // This matrix is baked into the vertex positions before the
        // renderer sees the joint bindings. Keep the missing-field
        // identity if a value cannot safely take part in f32 products.
        let shape = mat4_from_llsd(&skin["bind_shape_matrix"]);
        if shape.to_cols_array().iter().all(|v| v.abs() <= (1u64 << 60) as f32) {
            info.bind_shape = shape;
        }
    }

    info.alt_inverse_bind = matrices(alternate, "alt_inverse_bind_matrix");

    if skin.has("pelvis_offset") {
        info.pelvis_offset = skin["pelvis_offset"].as_f32();
    }

    info.lock_scale_if_joint_position = skin["lock_scale_if_joint_position"].as_bool();
    Ok(info)
}

/// Read helper for callers that hold the whole asset: the bytes of a section.
pub fn section_bytes(asset: &[u8], range: (usize, usize)) -> Option<&[u8]> {
    asset.get(range.0..range.0.checked_add(range.1)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_llsd::{Map, llsd_map, to_binary};
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;

    #[test]
    fn component_batches_match_each_u16_and_truncated_streams() {
        fn verify<const N: usize>(src: &[u8], count: usize, s: [f32; N], off: [f32; N]) {
            let actual = decode_components(src, count, s, off);
            assert_eq!(actual.len(), count);
            for (j, record) in actual.iter().enumerate() {
                for k in 0..N {
                    let i = 2 * (j * N + k);
                    let word = match src.get(i..i + 2) {
                        Some(b) => u16::from_le_bytes([b[0], b[1]]),
                        None => 0,
                    };
                    let value = (f32::from(word) / 65535.0) * s[k] + off[k];
                    assert_eq!(record[k].to_bits(), value.to_bits());
                }
            }
        }
        let bytes: Vec<_> = (0..=u16::MAX).flat_map(u16::to_le_bytes).collect();
        for src in [&bytes[..], &bytes[1..]] {
            for n in 0..=83 {
                for count in 0..=19 {
                    verify(&src[..n], count, [2.0, -0.5], [-1.0, 0.25]);
                    verify(&src[..n], count, [1.25, 4.0, 7.3], [-1.0, 0.125, -2.5]);
                }
            }
            verify(src, 32768, [1.0; 2], [0.0; 2]);
            verify(src, 21846, [2.0; 3], [-1.0; 3]);
            verify(src, 21846, [1.0; 3], [-0.5; 3]);
        }
    }

    fn zip(v: &Llsd) -> Vec<u8> {
        let mut e = ZlibEncoder::new(Vec::new(), Compression::default());
        e.write_all(&to_binary(v)).unwrap();
        e.finish().unwrap()
    }

    fn u16s(v: &[u16]) -> Llsd {
        Llsd::Binary(v.iter().flat_map(|x| x.to_le_bytes()).collect())
    }

    fn arr(v: &[f64]) -> Llsd {
        Llsd::Array(v.iter().map(|&x| Llsd::Real(x)).collect())
    }

    fn domain(min: &[f64], max: &[f64]) -> Llsd {
        llsd_map! { "Min" => arr(min), "Max" => arr(max) }
    }

    #[test]
    fn header_offsets_are_absolute() {
        let hdr = llsd_map! {
            "version" => 1,
            "creator" => uuid::Uuid::nil(),
            "lowest_lod" => llsd_map!{ "offset" => 0, "size" => 100 },
            "low_lod" => llsd_map!{ "offset" => 100, "size" => 0 },
            "high_lod" => llsd_map!{ "offset" => 300, "size" => 400 },
            "skin" => llsd_map!{ "offset" => 700, "size" => 50 },
            "physics_convex" => llsd_map!{ "offset" => 750, "size" => 20 },
        };
        let bin = to_binary(&hdr);
        let mut asset = bin.clone();
        asset.extend(std::iter::repeat_n(0u8, 800));
        let h = parse_mesh_header(&asset).unwrap();
        let hs = bin.len();
        assert_eq!(h.header_size, hs);
        assert_eq!(h.version, 1);
        assert_eq!(h.lods, [Some((hs, 100)), None, None, Some((hs + 300, 400))]);
        assert_eq!(h.skin, Some((hs + 700, 50)));
        assert_eq!(h.physics_convex, Some((hs + 750, 20)));
        assert_eq!(h.actual_lod(2), Some(0));
        assert_eq!(h.actual_lod(3), Some(3));
        assert!(h.creator.is_nil());

        let uploader = uuid::Uuid::from_u128(0x1234);
        let with_creator = llsd_map! { "creator" => uploader, "high_lod" => llsd_map!{ "offset" => 0, "size" => 1 } };
        let mut asset = to_binary(&with_creator);
        asset.push(0);
        assert_eq!(
            parse_mesh_header(&asset).unwrap().creator,
            uploader,
            "the uploader, read for the export rights"
        );

        // Legacy textual header prefix is skipped and counted.
        let mut legacy = b"<? LLSD/Binary ?>\n".to_vec();
        legacy.extend_from_slice(&bin);
        assert_eq!(parse_mesh_header(&legacy).unwrap().header_size, hs + 18);

        assert!(parse_mesh_header(&bin[..bin.len() / 2]).is_err());
        assert!(parse_mesh_header(b"garbage!").is_err());
        let v = llsd_map! { "version" => 1000, "high_lod" => llsd_map!{ "offset" => 0, "size" => 1 } };
        assert!(matches!(parse_mesh_header(&to_binary(&v)), Err(AssetError::Unsupported(_))));
        let v = llsd_map! { "version" => 1 };
        assert!(parse_mesh_header(&to_binary(&v)).is_err());
    }

    #[test]
    fn short_attributes_pad_only_missing_words_and_bad_triangles_do_not_shift_the_rest() {
        let face = llsd_map! {
            "Position" => u16s(&[0; 9]),
            "TriangleList" => u16s(&[0, 1, 2, 0, 3, 1, 2, 1, 0, 2]),
            "Normal" => Llsd::Binary(vec![0, 0, 255, 255, 0, 0, 255, 255, 66]),
            "TexCoord0" => Llsd::Binary(vec![255, 255, 23]),
            "TexCoord0Domain" => domain(&[0.0, -0.5], &[2.0, 0.5])
        };
        let face = decode_face(0, &face, [None; 5]).unwrap();
        assert_eq!(face.indices, [0, 1, 2, 2, 1, 0]);
        assert_eq!(face.normals, [[-1.0, 1.0, -1.0], [1.0, -1.0, -1.0], [-1.0; 3]]);
        assert_eq!(face.uvs, [[2.0, -0.5], [0.0, -0.5], [0.0, -0.5]]);
    }

    #[test]
    fn short_weight_records_respect_terminators_and_normalize_only_complete_pairs() {
        let bytes = [
            0xff, // empty, followed by a two-joint vertex
            12, 0xff, 0x7f, 4, 0x00, 0x80, 0xff, 1, 0x00, 0x00, 2, 0xff, 0xff, 0xff, // both clamps
            3, 0xff, 0xff, 0xff, // one joint, all three bytes are ff
            4, 0x80, 0, 5, 0, 1, 0xff, // not normalized
            6, 0, 1, 7, 0xff, // truncated
        ];
        let (joints, weights) = unpack_weights(0, &bytes, 6);
        assert_eq!(
            joints,
            [[0; 4], [12, 4, 0, 0], [1, 2, 0, 0], [3, 0, 0, 0], [4, 5, 0, 0], [6, 0, 0, 0]]
        );
        for i in [0, 3, 5] {
            assert_eq!(weights[i], [1.0, 0.0, 0.0, 0.0]);
        }
        for (i, x, y) in [(1, 32767, 32768), (2, 0, 65535), (4, 128, 256)] {
            let [x, y] = [x, y].map(|v| (v as f32 / 65535.0).clamp(0.001, 0.999));
            let sum = x + y;
            assert_eq!(weights[i].map(f32::to_bits), [x / sum, y / sum, 0.0, 0.0].map(f32::to_bits));
        }
    }

    #[test]
    fn weights_keep_influence_order_clamping_and_truncated_tail_defaults() {
        let data = [
            255, // no influences
            2, 0, 0, 255, // a single zero weight
            4, 0, 0, 3, 255, 255, 5, 0, 1, 255, // three weights including both clamps
            7, 0, 1, 8, 0, 1, 9, 0, 1, 6, 0, 1, // no terminator at four
            11, 0, 2, 12, 1, // truncated in the second weight
        ];
        let (joints, weights) = unpack_weights(0, &data, 6);
        assert_eq!(joints, [[0; 4], [2, 0, 0, 0], [4, 3, 5, 0], [7, 8, 9, 6], [11, 0, 0, 0], [0; 4]]);
        for i in [0, 1, 4, 5] {
            assert_eq!(weights[i], [1.0, 0.0, 0.0, 0.0]);
        }
        let third = 256.0f32 / 65535.0;
        let sum = 0.001 + 0.999 + third;
        assert_eq!(
            weights[2].map(f32::to_bits),
            [0.001 / sum, 0.999 / sum, third / sum, 0.0].map(f32::to_bits)
        );
        assert_eq!(weights[3], [0.25; 4]);
    }

    #[test]
    fn decode_lod_roundtrip() {
        // Face 0: a rigged triangle; face 1: NoGeometry; face 2: unrigged quad without normals.
        let mut weights = Vec::new();
        // v0: one influence (joint 2, full weight), terminated
        weights.extend_from_slice(&[2, 0xFF, 0xFF, 0xFF]);
        // v1: two influences, terminated
        weights.extend_from_slice(&[0, 0x00, 0x80, 1, 0x00, 0x80, 0xFF]);
        // v2: four influences, no terminator
        for j in 0..4u8 {
            weights.extend_from_slice(&[j, 0x00, 0x40]);
        }
        let f0 = llsd_map! {
            "Position" => u16s(&[0, 0, 0, 65535, 0, 0, 0, 65535, 65535]),
            "PositionDomain" => domain(&[-1.0, -2.0, -3.0], &[1.0, 2.0, 3.0]),
            "Normal" => u16s(&[32768, 32768, 65535, 0, 32768, 32768, 65535, 65535, 65535]),
            "TexCoord0" => u16s(&[0, 0, 65535, 0, 0, 65535]),
            "TexCoord0Domain" => domain(&[0.0, 0.0], &[2.0, 1.0]),
            "TriangleList" => u16s(&[0, 1, 2, 2]),
            "Weights" => Llsd::Binary(weights),
            "NormalizedScale" => arr(&[2.0, 4.0, 6.0]),
        };
        let f1 = llsd_map! { "NoGeometry" => true };
        let f2 = llsd_map! {
            "Position" => u16s(&[0, 0, 0, 65535, 0, 0, 65535, 65535, 0, 0, 65535, 0]),
            "PositionDomain" => domain(&[0.0, 0.0, 0.0], &[1.0, 1.0, 1.0]),
            "TriangleList" => u16s(&[0, 1, 2, 0, 2, 3, 0, 2, 9]),
        };
        let lod = Llsd::Array(vec![f0, f1, f2]);
        let faces = decode_mesh_lod(&zip(&lod)).unwrap();
        assert_eq!(faces.len(), 3);
        assert_eq!(mesh_lod_face_count(&zip(&lod)).unwrap(), faces.len());

        let f = &faces[0];
        assert_eq!(f.indices, vec![0, 1, 2]);
        assert_eq!(f.positions[0], [-1.0, -2.0, -3.0]);
        assert_eq!(f.positions[1], [1.0, -2.0, -3.0]);
        assert_eq!(f.positions[2], [-1.0, 2.0, 3.0]);
        assert!((f.normals[0][2] - 1.0).abs() < 1e-6);
        assert!((f.normals[1][0] + 1.0).abs() < 1e-6);
        assert_eq!(f.uvs[1], [2.0, 0.0]);
        assert_eq!(f.uvs[2], [0.0, 1.0]);
        assert_eq!(f.joints[0][0], 2);
        assert!((f.weights[0][0] - 1.0).abs() < 1e-6);
        assert_eq!(&f.joints[1][..2], &[0, 1]);
        assert!((f.weights[1][0] - 0.5).abs() < 1e-4 && (f.weights[1][1] - 0.5).abs() < 1e-4);
        assert_eq!(f.joints[2], [0, 1, 2, 3]);
        assert_eq!(f.normalized_scale, Some([2.0, 4.0, 6.0]));
        for w in &f.weights {
            assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        }

        assert!(faces[1].is_empty());
        assert!(faces[1].positions.is_empty());

        let f = &faces[2];
        assert!(f.normals.is_empty() && f.uvs.is_empty() && f.joints.is_empty());
        assert_eq!(f.normalized_scale, None);
        assert_eq!(f.indices, vec![0, 1, 2, 0, 2, 3]); // triangle with index 9 dropped
        assert_eq!(f.positions[2], [1.0, 1.0, 0.0]);
    }

    #[test]
    fn borrowed_blobs_and_the_full_tree_decode_the_same_faces() {
        let triangle = llsd_map! {
            "Position" => u16s(&[0, 0, 0, 65535, 0, 0, 0, 65535, 65535]),
            "PositionDomain" => domain(&[-1.0; 3], &[1.0; 3]),
            "TriangleList" => u16s(&[0, 1, 2]),
            "Weights" => Llsd::Binary(Vec::new()),
            "Normal" => Llsd::String("short".to_owned()),
            "TexCoord0" => u16s(&[0, 65535, 0]),
        };
        let expected = decode_face(0, &triangle, [None; 5]).unwrap();
        assert_eq!(expected.joints.len(), 3);
        for count in [1, MAX_MESH_FACES, MAX_MESH_FACES + 1] {
            let data = zip(&Llsd::Array(vec![triangle.clone(); count]));
            let faces = decode_mesh_lod(&data).unwrap();
            assert_eq!(faces.len(), count.min(MAX_MESH_FACES));
            assert!(faces.iter().all(|face| *face == expected));
        }
        let mixed = zip(&Llsd::Array(vec![Llsd::Undef, triangle]));
        assert_eq!(decode_mesh_lod(&mixed).unwrap(), [MeshFace::default(), expected]);
    }

    #[test]
    fn lod_rejects_garbage() {
        assert!(decode_mesh_lod(&[]).is_err());
        assert!(decode_mesh_lod(b"not zlib at all").is_err());
        let z = zip(&Llsd::Array(vec![]));
        assert!(decode_mesh_lod(&z).is_err());
        let z = zip(&llsd_map! { "a" => 1 });
        assert!(decode_mesh_lod(&z).is_err());
        // truncated zlib stream
        let z = zip(&Llsd::Array(vec![llsd_map! { "NoGeometry" => true }]));
        assert!(decode_mesh_lod(&z[..z.len() - 4]).is_err());
        // garbage inside a valid face must not panic
        let f = llsd_map! {
            "Position" => Llsd::Binary(vec![1, 2, 3]),
            "TriangleList" => u16s(&[0, 1, 2]),
            "Weights" => Llsd::Binary(vec![5, 1]),
        };
        let faces = decode_mesh_lod(&zip(&Llsd::Array(vec![f]))).unwrap();
        assert!(faces[0].is_empty());
    }

    #[test]
    fn decompression_bomb_is_capped() {
        let big = vec![0u8; MAX_DECOMPRESSED_SIZE + 1024];
        let mut e = ZlibEncoder::new(Vec::new(), Compression::fast());
        e.write_all(&big).unwrap();
        let z = e.finish().unwrap();
        assert!(matches!(decode_mesh_lod(&z), Err(AssetError::TooLarge(_))));
    }

    fn zip_raw(raw: &[u8]) -> Vec<u8> {
        let mut e = ZlibEncoder::new(Vec::new(), Compression::best());
        e.write_all(raw).unwrap();
        e.finish().unwrap()
    }

    /// A block whose parsed tree would be far larger than its inflated size
    /// stops at the parse budget, reported as too large.
    #[test]
    fn sections_stop_at_the_parse_budget() {
        let n = 4usize << 20;
        let mut raw = vec![b'['];
        raw.extend_from_slice(&(n as u32).to_be_bytes());
        raw.resize(5 + n, b'!');
        raw.push(b']');
        let z = zip_raw(&raw);
        assert!(z.len() < 64 * 1024, "{}", z.len());
        assert!(matches!(decode_mesh_lod(&z), Err(AssetError::TooLarge(_))));
        assert!(matches!(decode_skin(&z), Err(AssetError::TooLarge(_))));
    }

    #[test]
    fn te_count_accepts_binary_lod_preambles() {
        let lod = to_binary(&Llsd::Array(vec![llsd_map! { "NoGeometry" => true }; 5]));
        for whitespace in [0, 3, 150] {
            let mut raw = b"<? LLSD/Binary ?>".to_vec();
            raw.extend(std::iter::repeat_n(b' ', whitespace));
            raw.extend_from_slice(&lod);
            assert_eq!(mesh_lod_face_count(&zip_raw(&raw)).unwrap(), 5);
        }
        assert!(mesh_lod_face_count(&zip_raw(b"[\0\0\0\x07!]")).is_err());
    }

    #[test]
    fn faces_past_the_texture_entry_limit_are_left_out() {
        let lod = Llsd::Array(vec![llsd_map! { "NoGeometry" => true }; MAX_MESH_FACES + 10]);
        assert_eq!(decode_mesh_lod(&zip(&lod)).unwrap().len(), MAX_MESH_FACES);
        assert_eq!(mesh_lod_face_count(&zip(&lod)).unwrap(), MAX_MESH_FACES);
    }

    #[test]
    fn faces_with_more_vertices_than_u16_indices_fail_the_lod() {
        let face = |verts: usize| {
            llsd_map! {
                "Position" => Llsd::Binary(vec![0; verts * 6]),
                "PositionDomain" => domain(&[0.0, 0.0, 0.0], &[1.0, 1.0, 1.0]),
                "TriangleList" => u16s(&[0, 1, 2]),
            }
        };
        let ok = decode_mesh_lod(&zip(&Llsd::Array(vec![face(MAX_FACE_VERTICES)]))).unwrap();
        assert_eq!(ok[0].positions.len(), MAX_FACE_VERTICES);
        let lod = Llsd::Array(vec![face(3), face(MAX_FACE_VERTICES + 1)]);
        assert!(matches!(decode_mesh_lod(&zip(&lod)), Err(AssetError::TooLarge(_))));
        // The size in its array header is only a declaration until the
        // geometry decoder checks the positions in the body.
        assert_eq!(mesh_lod_face_count(&zip(&lod)).unwrap(), 2);
    }

    #[test]
    fn dense_skin_matrices_match_llsd_and_irregular_rows_still_convert() {
        let mut values = (0..16).map(|i| Llsd::Real(0.1 * (i as f64 - 6.))).collect::<Vec<_>>();
        values[0] = Llsd::Real(-0.);
        values[3] = Llsd::Real(f64::from_bits(0xfff8_0000_1234_5678));
        let dense = Llsd::Array(values);
        let short = Llsd::Array(vec![Llsd::Integer(3), Llsd::String("2.5".into())]);
        let names = Llsd::Array(vec![Llsd::Uri("mPelvis".into()), Llsd::Integer(7)]);
        let block = llsd_map! {
            "joint_names" => names,
            "inverse_bind_matrix" => Llsd::Array(vec![dense.clone(); 2]),
            "alt_inverse_bind_matrix" => Llsd::Array(vec![short.clone(),dense.clone()]),
            "pelvis_offset" => 1.25,
            "lock_scale_if_joint_position" => true
        };
        let skin = decode_skin(&zip(&block)).unwrap();
        assert_eq!(skin.joint_names, ["mPelvis", "7"]);
        assert_eq!((skin.inverse_bind.len(), skin.alt_inverse_bind.len()), (2, 2));
        let bits = |m: Mat4| m.to_cols_array().map(f32::to_bits);
        assert_eq!(bits(skin.inverse_bind[1]), bits(mat4_from_llsd(&dense)));
        assert_eq!(bits(skin.alt_inverse_bind[0]), bits(mat4_from_llsd(&short)));
        assert_eq!(bits(skin.alt_inverse_bind[1]), bits(skin.inverse_bind[0]));
        assert_eq!(skin.pelvis_offset, 1.25);
        assert!(skin.lock_scale_if_joint_position);
    }

    #[test]
    fn skins_with_endless_joint_lists_are_refused() {
        let names = |n: usize| Llsd::Array(vec![Llsd::String("mPelvis".into()); n]);
        let s = decode_skin(&zip(&llsd_map! { "joint_names" => names(MAX_SKIN_JOINTS) })).unwrap();
        assert_eq!(s.joint_names.len(), MAX_SKIN_JOINTS);
        for key in ["joint_names", "inverse_bind_matrix", "alt_inverse_bind_matrix"] {
            let mut m = Map::new();
            m.insert(key.into(), Llsd::Array(vec![Llsd::Undef; MAX_SKIN_JOINTS + 1]));
            assert!(matches!(decode_skin(&zip(&Llsd::Map(m))), Err(AssetError::TooLarge(_))), "{key}");
        }
    }

    #[test]
    fn invalid_bind_shape_does_not_poison_vertex_positions() {
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX, f64::from(f32::MAX)] {
            let mut shape = [0.0; 16];
            shape[12] = invalid;
            let skin = decode_skin(&zip(&llsd_map! { "bind_shape_matrix" => arr(&shape) })).unwrap();
            assert_eq!(skin.bind_shape, Mat4::IDENTITY);
        }
    }

    #[test]
    fn skin_roundtrip() {
        let ident = [1.0, 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];
        let mut trans = ident;
        trans[12] = 1.0;
        trans[13] = 2.0;
        trans[14] = 3.0;
        let mut m = Map::new();
        m.insert("joint_names".into(), Llsd::Array(vec!["mPelvis".into(), "mTorso".into()]));
        m.insert("inverse_bind_matrix".into(), Llsd::Array(vec![arr(&ident), arr(&trans)]));
        m.insert("bind_shape_matrix".into(), arr(&trans));
        m.insert("alt_inverse_bind_matrix".into(), Llsd::Array(vec![arr(&ident)]));
        m.insert("pelvis_offset".into(), Llsd::Real(0.25));
        m.insert("lock_scale_if_joint_position".into(), Llsd::Boolean(true));
        let s = decode_skin(&zip(&Llsd::Map(m))).unwrap();
        assert_eq!(s.joint_names, vec!["mPelvis", "mTorso"]);
        assert_eq!(s.inverse_bind.len(), 2);
        assert_eq!(s.inverse_bind[0], Mat4::IDENTITY);
        // Translation lands in the w axis (column-vector form).
        assert_eq!(s.bind_shape.w_axis.truncate(), glam::Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(s.bind_shape.transform_point3(glam::Vec3::ZERO), glam::Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(s.alt_inverse_bind.len(), 1);
        assert_eq!(s.pelvis_offset, 0.25);
        assert!(s.lock_scale_if_joint_position);
        assert_eq!(
            s.bind_pose(1).unwrap().transform_point3(glam::Vec3::ZERO),
            glam::Vec3::new(2.0, 4.0, 6.0)
        );

        // Count mismatch drops bindings like LL.
        let m = llsd_map! {
            "joint_names" => Llsd::Array(vec!["a".into()]),
            "inverse_bind_matrix" => Llsd::Array(vec![]),
        };
        let s = decode_skin(&zip(&m)).unwrap();
        assert!(s.joint_names.is_empty() && s.inverse_bind.is_empty());
        assert_eq!(s.bind_shape, Mat4::IDENTITY);

        assert!(decode_skin(&zip(&Llsd::Array(vec![]))).is_err());
        assert!(decode_skin(b"\x78\x9c garbage").is_err());
    }

    /// The triangles stay the same, each with its winding; the two of one
    /// card come together whatever order the asset gave them in, as the
    /// vertex cache wants; a face it cannot reorder is left as it is.
    #[test]
    fn faces_draw_their_triangles_in_the_legacy_viewers_order() {
        // two cards (quads 0-3 and 4-7), their triangles interleaved
        let mut indices = vec![0u16, 1, 2, 4, 5, 6, 0, 2, 3, 4, 6, 7];
        let before = indices.clone();
        legacy_triangle_order(&mut indices, 8);
        let canonical = |t: &[u16]| {
            // a triangle's rotation that starts at its smallest index
            let k = (0..3).min_by_key(|&k| t[k]).unwrap_or(0);
            [t[k], t[(k + 1) % 3], t[(k + 2) % 3]]
        };
        let mut a: Vec<_> = before.chunks(3).map(canonical).collect();
        let mut b: Vec<_> = indices.chunks(3).map(canonical).collect();
        let card = |t: &[u16; 3]| t[0] / 4;
        assert_eq!(card(&b[0]), card(&b[1]), "{indices:?}");
        assert_eq!(card(&b[2]), card(&b[3]), "{indices:?}");
        a.sort_unstable();
        b.sort_unstable();
        assert_eq!(a, b);

        let mut out_of_range = vec![0u16, 1, 2, 0, 2, 9];
        legacy_triangle_order(&mut out_of_range, 4);
        assert_eq!(out_of_range, [0, 1, 2, 0, 2, 9]);
    }

    #[test]
    fn adaptive_order_matches_the_legacy_order_on_every_platform() {
        // Interleave the triangles of 16 cards so the operation changes
        // the input even when the platform always takes the fallback.
        let mut indices: Vec<_> = (0u16..16).flat_map(|i| [4 * i, 4 * i + 1, 4 * i + 2]).collect();
        indices.extend((0u16..16).flat_map(|i| [4 * i, 4 * i + 2, 4 * i + 3]));
        let mut expected = indices.clone();
        legacy_triangle_order(&mut expected, 64);
        assert_ne!(indices, expected);
        let handled = adaptive_triangle_order(&mut indices, 64);
        assert_eq!(handled, cfg!(all(target_arch = "x86_64", target_os = "windows")));
        assert_eq!(indices, expected);
    }
}
