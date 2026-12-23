// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llmath/llvolume.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llprimitive/llmodel.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llprimitive/llprimitive.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from October
// 2026 on (dates in the Git history). LGPL 2.1 code is distributed here under
// GPL-3.0-or-later.
// See NOTICE.md.

//! The faces of a LOD section, and their number alone.
//!
//! Follows `LLVolume::unpackVolumeFacesInternal` (Second Life viewer, indra/llmath/llvolume.cpp, originally LGPL 2.1).

use crate::llsd::{LlsdError, Node, Reader, Stream, View, are_reals, header_len, is_only_header, marks, reals};
use crate::unpack::{Domain, NORMAL_DOMAIN, copy_indices, unpack};
use crate::{COSTS, DecodeError, MAP_ENTRY_COST, SECTION, VALUE_COST, weights};
use std::borrow::Cow;

/// Faces past this number are validated, not decoded.
const MAX_FACES: usize = 255;
/// Vertices a `u16` index can name.
const MAX_VERTICES: usize = 65_535;
/// The most faces an inflated section of 32 MiB can hold: a header, their tags, the closing mark.
const MAX_PROBED_FACES: u32 = 33_554_426;

/// One submesh (texture entry) of a mesh LOD.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MeshFace {
    pub positions: Vec<[f32; 3]>,
    /// Empty when the asset has no normals.
    pub normals: Vec<[f32; 3]>,
    /// Empty when the asset has no texture coordinates.
    pub uvs: Vec<[f32; 2]>,
    /// Triangle list.
    pub indices: Vec<u16>,
    /// Per-vertex joint indices into [`SkinInfo::joint_names`](crate::SkinInfo); empty if not rigged.
    pub joints: Vec<[u8; 4]>,
    /// Per-vertex weights matching `joints`, normalized to sum to 1.
    pub weights: Vec<[f32; 4]>,
    /// The scale the uploader took out to normalize the mesh (`NormalizedScale`, LLModel::writeModel): its tangents are found in these
    /// proportions (LLVolumeFace::cacheOptimize). `None` for 1.
    pub normalized_scale: Option<[f32; 3]>,
}

/// What a section has wrong without being refused, for the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Warning {
    /// This many faces, of which the first 255 are kept.
    TooManyFaces(usize),
    /// Indices past the last whole triangle.
    PartialTriangle {
        face: usize,
        indices: usize,
    },
    NoVertices {
        face: usize,
    },
    /// More vertices than the indices reach: the section is refused.
    TooManyVertices {
        face: usize,
        vertices: usize,
    },
    /// Triangles that name a vertex the face does not have.
    BadTriangles {
        face: usize,
        dropped: usize,
    },
    Weights {
        face: usize,
        vertices: usize,
        read: weights::Read,
    },
}

impl MeshFace {
    /// True for `NoGeometry` placeholder faces and faces whose data was unusable.
    pub fn is_empty(&self) -> bool {
        self.indices.is_empty() || self.positions.is_empty()
    }

    fn clear(&mut self) {
        let Self {
            positions,
            normals,
            uvs,
            indices,
            joints,
            weights,
            normalized_scale,
        } = self;
        positions.clear();
        normals.clear();
        uvs.clear();
        indices.clear();
        joints.clear();
        weights.clear();
        *normalized_scale = None;
    }
}

/// `raw` is the inflated LOD section.
pub fn decode_lod(raw: &[u8]) -> Result<Vec<MeshFace>, DecodeError> {
    decode_lod_with(raw, &mut |_| {})
}

/// [`decode_lod`], what is wrong with the faces reported to `warn`. A section may warn, then be refused.
pub fn decode_lod_with(raw: &[u8], warn: &mut dyn FnMut(Warning)) -> Result<Vec<MeshFace>, DecodeError> {
    let mut faces = Vec::new();
    read_faces(raw, warn, |i, count, picked, warn| {
        if i == 0 {
            faces.reserve_exact(count);
        }
        let mut face = MeshFace::default();
        let read = picked.decode(i, &mut face, warn);
        faces.push(face);
        read
    })?;
    Ok(faces)
}

/// Decodes section after section into the same memory: for a caller that is done with the faces of one before the next, which
/// saves up to six allocations per face.
#[derive(Debug, Default)]
pub struct LodDecoder {
    face: MeshFace,
}

impl LodDecoder {
    /// Hands the faces of `raw` to `each` one after the other, all decoded into the same
    /// vectors: what a caller derives from one is made while it is still in the processor's caches.
    ///
    /// The document is validated as it goes. On an error, met perhaps after many faces, all that was derived has to be dropped.
    pub fn decode_each(&mut self, raw: &[u8], warn: &mut dyn FnMut(Warning), each: &mut dyn FnMut(&MeshFace)) -> Result<(), DecodeError> {
        let face = &mut self.face;
        read_faces(raw, warn, |i, _, picked, warn| {
            face.clear();
            picked.decode(i, face, warn)?;
            each(face);
            Ok(())
        })?;
        Ok(())
    }
}

/// The number of faces [`decode_lod`] gives, with the same refusals, without unpacking any.
pub fn lod_face_count(raw: &[u8]) -> Result<usize, DecodeError> {
    read_faces(raw, &mut |_| {}, |_, _, picked, _| picked.size().accepted())
}

/// What the start of an inflated section says of its number of faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaceCount {
    Known(usize),
    /// The section has to be inflated whole and given to [`lod_face_count`].
    NeedsWhole,
}

/// `prefix` is the start of an inflated section that goes on after it. A section that is already whole (its stream ended within
/// the probe) is for [`lod_face_count`] instead.
pub fn probe_face_count(prefix: &[u8]) -> Result<FaceCount, DecodeError> {
    let rest = &prefix[header_len(prefix)..];
    // (perhaps a second header line, which the reader of the whole refuses)
    if is_only_header(rest) {
        return Ok(FaceCount::NeedsWhole);
    }
    match *rest {
        [b'[', a, b, c, d, ..] => match u32::from_be_bytes([a, b, c, d]) {
            1..=MAX_PROBED_FACES => Ok(FaceCount::Known((u32::from_be_bytes([a, b, c, d]) as usize).min(MAX_FACES))),
            _ => Err(DecodeError::Invalid("invalid mesh face count")),
        },
        [] | [b'[', ..] => Ok(FaceCount::NeedsWhole),
        _ => Err(DecodeError::Invalid("mesh LOD is not an array")),
    }
}

/// The values of one face, where they stand in the document.
#[derive(Clone, Copy, Default)]
struct Picked<'a> {
    no_geometry: bool,
    position: View<'a>,
    position_domain: Domain<3>,
    normal: View<'a>,
    uv: View<'a>,
    uv_domain: Domain<2>,
    triangles: View<'a>,
    normalized_scale: Option<View<'a>>,
    weights: Option<View<'a>>,
}

/// Validates the whole section and gives each face to `each` (its number, the number of faces, what it has). An error of the
/// document wins over one of a face, even of a face that stands before it: the first of the latter is kept until the end.
fn read_faces<'a>(
    raw: &'a [u8],
    warn: &mut dyn FnMut(Warning),
    mut each: impl FnMut(usize, usize, &Picked<'a>, &mut dyn FnMut(Warning)) -> Result<(), DecodeError>,
) -> Result<usize, DecodeError> {
    let fail = |e| DecodeError::llsd(e, SECTION);
    let mut reader = Reader::new(raw, COSTS).map_err(fail)?;
    let root = reader.enter(0).map_err(fail)?;
    let Node::Array(all) = root else {
        reader.finish(root, 0).map_err(fail)?;
        return Err(DecodeError::Invalid("mesh LOD is not an array"));
    };
    let all = all as usize;
    let count = all.min(MAX_FACES);
    let mut refused = None;
    for i in 0..count {
        let picked = pick(&mut reader).map_err(fail)?;
        if refused.is_none() {
            refused = each(i, count, &picked, warn).err();
        }
    }
    for _ in count..all {
        reader.value(1).map_err(fail)?;
    }
    reader.leave_array().map_err(fail)?;
    if all == 0 {
        return Err(DecodeError::Invalid("mesh LOD has no faces"));
    }
    if all > count {
        warn(Warning::TooManyFaces(all));
    }
    if let Some(e) = refused {
        return Err(e);
    }
    Ok(count)
}

/// Validates one element of the root and notes the values it is made of; one that is not a map has none.
#[inline(always)]
fn pick<'a>(reader: &mut Reader<'a>) -> Result<Picked<'a>, LlsdError> {
    let mut picked = Picked::default();
    let node = reader.enter(1)?;
    let Node::Map(count) = node else {
        reader.finish(node, 1)?;
        return Ok(picked);
    };
    let mut left = count;
    // Uploaders write the keys in alphabetical order, the streams as binaries: these steps read such a face without looking a
    // key up. They stop fitting at the first entry that differs, which the loop below takes up from there.
    macro_rules! step {
        ($read:expr => $value:ident, $set:expr) => {
            if left > 0
                && let Some($value) = $read
            {
                $set;
                left -= 1;
            }
        };
    }
    step!(reader.binary_of(&const { marks::<12>("Normal", Some(b'b')) }) => v, picked.normal = v);
    step!(reader.binary_of(&const { marks::<14>("Position", Some(b'b')) }) => v, picked.position = v);
    step!(reader.key_is(&const { marks::<19>("PositionDomain", None) }) => _v, picked.position_domain = pick_domain(reader)?);
    step!(reader.binary_of(&const { marks::<15>("TexCoord0", Some(b'b')) }) => v, picked.uv = v);
    step!(reader.key_is(&const { marks::<20>("TexCoord0Domain", None) }) => _v, picked.uv_domain = pick_domain(reader)?);
    step!(reader.binary_of(&const { marks::<18>("TriangleList", Some(b'b')) }) => v, picked.triangles = v);
    step!(reader.binary_of(&const { marks::<13>("Weights", Some(b'b')) }) => v, picked.weights = Some(v));
    for _ in 0..left {
        // The last of repeated keys wins.
        match reader.key()? {
            b"Position" => picked.position = reader.value(2)?,
            b"PositionDomain" => picked.position_domain = pick_domain(reader)?,
            b"Normal" => picked.normal = reader.value(2)?,
            b"TexCoord0" => picked.uv = reader.value(2)?,
            b"TexCoord0Domain" => picked.uv_domain = pick_domain(reader)?,
            b"TriangleList" => picked.triangles = reader.value(2)?,
            b"Weights" => picked.weights = Some(reader.value(2)?),
            b"NormalizedScale" => picked.normalized_scale = Some(reader.value(2)?),
            known => {
                picked.no_geometry |= known == b"NoGeometry";
                reader.value(2)?;
            }
        }
    }
    reader.leave_map()?;
    Ok(picked)
}

/// The value of a domain key: a map of two arrays of `N` numbers, `Min` and `Max`; 0 for what is missing.
#[inline(always)]
fn pick_domain<const N: usize>(reader: &mut Reader<'_>) -> Result<Domain<N>, LlsdError> {
    // Every uploader writes the same bytes around the numbers.
    if N == 3
        && let Some(b) = reader.known::<88>(PLAIN_DOMAIN_COST + 6 * VALUE_COST, |b| is_plain_domain(b, 3))
    {
        return Ok(Domain::new(reals(&b[59..]), reals(&b[18..])));
    }
    if N == 2
        && let Some(b) = reader.known::<70>(PLAIN_DOMAIN_COST + 4 * VALUE_COST, |b| is_plain_domain(b, 2))
    {
        return Ok(Domain::new(reals(&b[50..]), reals(&b[18..])));
    }
    let (mut min, mut max) = ([0.0; N], [0.0; N]);
    let node = reader.enter(2)?;
    let Node::Map(count) = node else {
        reader.finish(node, 2)?;
        return Ok(Domain::new(min, max));
    };
    for _ in 0..count {
        match reader.key()? {
            b"Min" => min = reader.value(3)?.as_f32s(),
            b"Max" => max = reader.value(3)?.as_f32s(),
            _ => drop(reader.value(3)?),
        }
    }
    reader.leave_map()?;
    Ok(Domain::new(min, max))
}

/// Two entries and their keys.
const PLAIN_DOMAIN_COST: usize = 2 * (MAP_ENTRY_COST + 3);

/// `{` 2, `k` 3 `Max`, `[` n, n reals, `]`, `k` 3 `Min`, `[` n, n reals, `]`, `}`.
#[inline(always)]
fn is_plain_domain<const LEN: usize>(b: &[u8; LEN], n: usize) -> bool {
    let array = 18;
    let second = array + n * 9;
    let first = second + 14;
    let mut start = *b"{\0\0\0\x02k\0\0\0\x03Max[\0\0\0\0";
    let mut middle = *b"]k\0\0\0\x03Min[\0\0\0\0";
    start[17] = n as u8;
    middle[13] = n as u8;
    LEN == first + n * 9 + 2
        && b[..18] == start
        && b[second..first] == middle
        && are_reals(&b[array..second])
        && are_reals(&b[first..first + n * 9])
        && b[LEN - 2..] == *b"]}"
}

/// Calls `f` with the bytes of `v`, which stand in the document except for a string that has to be decoded.
#[inline(always)]
fn with_stream<R>(v: View<'_>, f: impl FnOnce(Stream<'_>) -> R) -> R {
    match v.as_stream() {
        Some(s) => f(s),
        None => {
            let decoded: Cow<'_, [u8]> = v.as_binary();
            f(Stream::new(&decoded, decoded.len()))
        }
    }
}

/// How large a face is: the indices of whole triangles, those there are, and the vertices, which only a face with triangles has.
struct Size {
    indices: usize,
    all_indices: usize,
    vertices: usize,
}

impl Size {
    fn accepted(&self) -> Result<(), DecodeError> {
        if self.vertices > MAX_VERTICES {
            return Err(DecodeError::TooLarge("mesh face vertex count"));
        }
        Ok(())
    }
}

impl Picked<'_> {
    fn size(&self) -> Size {
        let mut size = Size {
            indices: 0,
            all_indices: 0,
            vertices: 0,
        };
        if self.no_geometry {
            return size;
        }
        size.all_indices = with_stream(self.triangles, |s| s.len()) / 2;
        size.indices = size.all_indices / 3 * 3;
        if size.indices > 0 {
            size.vertices = with_stream(self.position, |s| s.len()) / 6;
        }
        size
    }

    /// Fills `face`, which is empty and stays so when nothing of it can be drawn.
    fn decode(&self, i: usize, face: &mut MeshFace, warn: &mut dyn FnMut(Warning)) -> Result<(), DecodeError> {
        let size = self.size();
        if size.indices != size.all_indices {
            warn(Warning::PartialTriangle {
                face: i,
                indices: size.all_indices,
            });
        }
        if size.vertices > MAX_VERTICES {
            warn(Warning::TooManyVertices {
                face: i,
                vertices: size.vertices,
            });
        }
        size.accepted()?;
        if size.indices == 0 {
            return Ok(());
        }
        if size.vertices == 0 {
            warn(Warning::NoVertices { face: i });
            return Ok(());
        }
        let vertices = size.vertices;
        let max = with_stream(self.triangles, |s| copy_indices(s.bytes(), size.indices, &mut face.indices));
        if usize::from(max) >= vertices {
            let dropped = drop_bad_triangles(&mut face.indices, vertices);
            warn(Warning::BadTriangles { face: i, dropped });
            if face.indices.is_empty() {
                return Ok(());
            }
        }
        face.normalized_scale = self
            .normalized_scale
            .map(View::as_f32s)
            .filter(|s| s.iter().all(|v| v.is_finite() && *v > 0.0));
        with_stream(self.position, |s| unpack(s, vertices, &self.position_domain, &mut face.positions));
        with_stream(self.normal, |s| {
            if !s.is_empty() {
                unpack(s, vertices, &NORMAL_DOMAIN, &mut face.normals);
            }
        });
        with_stream(self.uv, |s| {
            if !s.is_empty() {
                unpack(s, vertices, &self.uv_domain, &mut face.uvs);
            }
        });
        if let Some(v) = self.weights {
            let read = with_stream(v, |s| weights::unpack(s, vertices, &mut face.joints, &mut face.weights));
            if read.vertices != vertices || read.left != 0 {
                warn(Warning::Weights { face: i, vertices, read });
            }
        }
        Ok(())
    }
}

/// Keeps the triangles whose three vertices exist, and says how many do not.
#[cold]
fn drop_bad_triangles(indices: &mut Vec<u16>, vertices: usize) -> usize {
    let before = indices.len();
    let mut kept = 0;
    for t in 0..before / 3 {
        let triangle = [indices[t * 3], indices[t * 3 + 1], indices[t * 3 + 2]];
        if triangle.iter().all(|&v| usize::from(v) < vertices) {
            indices[kept..kept + 3].copy_from_slice(&triangle);
            kept += 3;
        }
    }
    indices.truncate(kept);
    (before - kept) / 3
}
