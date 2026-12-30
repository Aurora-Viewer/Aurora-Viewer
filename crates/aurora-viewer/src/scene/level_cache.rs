//! The levels of detail the viewer made for a mesh, kept in the disk cache
//! (`MeshStreamer`, "Repair poor levels of detail" and "Lighten dense
//! meshes seen from a distance"): a mesh seen again, after a teleport, a
//! relog or in a later session, takes its generated levels back instead of
//! simplifying it again. Aurora's own: the reference viewers draw the
//! levels as uploaded.
//!
//! Each generated level uses vertices of the level it came from. Usually
//! the file lists their source numbers, any changes to their positions (the
//! layers of `mesh_lod`) and normals, and the triangles. A small variant or
//! repair made from the high level can carry its own vertices instead. On a
//! return visit this saves decoding the high level for the job. Both forms
//! restore the positions and normals bit for bit, so the tangents computed on
//! the first visit still apply.
//!
//! One record per level in the store's pack of meshes (`mesh_pack.rs`), beside
//! the asset; without a pack, one sealed file, subject to the same size
//! limit. The asset id identifies immutable bytes. Check the
//! file format, simplifier and error separately. See `prepare` for the
//! little-endian layout.

use super::mesh_pack;
use std::borrow::Cow;
use std::path::Path;

use aurora_assets::MeshFace;

mod direct;

const MAGIC: &[u8; 4] = b"AULV";
const FORMAT: u16 = 4;
/// A level made within a finer error than asked is taken back, down to
/// this share of the error asked (a window a little taller since): it is
/// as right, a little heavier. Finer still, or coarser, it is made again.
const FINEST_KEPT: f32 = 0.75;
/// Bounds that no level written here reaches: a damaged file is refused.
const MAX_FACES: usize = 4096;
const MAX_VERTICES: usize = 1 << 16;
const MAX_INDICES: usize = 3 << 20;

/// The level a generated one was made from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The uploaded level it replaces (a lighter version of it).
    Level,
    /// The high level of the mesh.
    High,
}

/// The source faces and the vertex numbers used to gather the new level.
/// Keep the simplifier's order until the cache write, including empty faces.
pub struct Origin<'a> {
    pub faces: Cow<'a, [MeshFace]>,
    pub vertices: Vec<Vec<u32>>,
}

/// Limit the decoder even if the file is truncated or its counts are corrupt.
const MAX_RAW: usize = 32 << 20;
const MAX_READY: usize = 768 << 10;
const HEADER: usize = 4 + 2 + 4 + 4 + 1;
const WORN: u8 = 0x80;
const WORN_BYTES: usize = 3 * 4 + 4 + 32;
const BLOCK_HEADER: usize = 4 + 4; // decoded size and CRC32

/// Measurements of the original high level, before a collapse can change
/// its extent or take away the last vertex of a joint. Re-evaluate the
/// size with the current skin and skeleton, even for a self-contained file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct WornBounds {
    pub scale: [f32; 3],
    pub extent: f32,
    pub joints: [u8; 32],
}

impl WornBounds {
    fn valid(&self) -> bool {
        self.extent.is_finite() && self.extent > 0.0 && self.scale.iter().all(|v| v.is_finite() && *v > 0.0)
    }
}

/// The high block used for a lighter version of itself or a repair.
/// Only the former needs bounds to bypass decoding the requested level.
#[derive(Clone, Copy)]
pub(super) struct High {
    pub bytes: usize,
    pub worn: Option<WornBounds>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Uploaded,
    Made(Source),
    Ready(Source),
}

/// The file as read. Expand its payload only after checking the required
/// error and, for a list of source numbers, decoding the source.
pub(super) struct Kept {
    pub kind: Kind,
    pub worn: Option<WornBounds>,
    error: f32,
    bytes: Vec<u8>,
}

/// The file of level `lod` (variant `alt`) of mesh `id` in the store `dir`;
/// none with `AURORA_LOD_CACHE=off` (each level made again, to time the
/// jobs or compare).
pub fn path(dir: &Path, id: &uuid::Uuid, lod: u8, alt: u8) -> Option<std::path::PathBuf> {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let off = *OFF.get_or_init(|| std::env::var("AURORA_LOD_CACHE").is_ok_and(|v| v.eq_ignore_ascii_case("off")));
    (!off).then(|| crate::cache::path(dir, "mesh", id, &format!("lv{lod}{alt}")))
}

pub(super) fn load(path: &Path) -> Option<Kept> {
    let largest = HEADER + WORN_BYTES + BLOCK_HEADER + lz4_flex::block::get_maximum_output_size(MAX_RAW);
    mesh_pack::made(path, HEADER..=largest, |bytes| decode(bytes, aurora_assets::mesh_lod::VERSION))
}

/// Keep only a compact description while the writer is busy. The
/// source faces (often a dense high level) can go before the file is
/// compressed, sealed and written. No disk work delays the upload.
pub(super) fn save(
    jobs: Option<&super::jobs::Jobs>,
    path: &Path,
    max_error: f32,
    made: Option<(Source, &[MeshFace], &Origin<'_>)>,
    high: Option<High>,
) -> bool {
    let Some(file) = prepare(max_error, made, high, aurora_assets::mesh_lod::VERSION) else {
        return false;
    };
    if let Some(jobs) = jobs {
        let path = path.to_owned();
        jobs.save_mesh(file.header.capacity() + file.raw.capacity(), move || {
            let _ = file.write(&path);
        });
        true
    } else {
        file.write(path)
    }
}

/// Whether a level made within `made` serves where `asked` is allowed.
fn fits(made: f32, asked: f32) -> bool {
    made.is_finite() && made > 0.0 && asked.is_finite() && made <= asked && made >= asked * FINEST_KEPT
}

const NORMALS: u8 = 1;
const UVS: u8 = 2;
const SKIN: u8 = 4;
const SCALE: u8 = 8;
const ORIGINAL_NORMALS: u8 = 16;
const MOVED: u8 = 32;
/// No level moves a vertex this far on an axis: past it, the source number
/// is not the vertex's. (The rounding of the two positions comes on top.)
const FARTHEST: f32 = aurora_assets::mesh_lod::FARTHEST * 1.001;

fn finite(values: &[f32]) -> bool {
    values.iter().fold(true, |valid, x| valid & x.is_finite())
}

fn flags(f: &MeshFace) -> Option<u8> {
    let n = f.positions.len();
    let mut flags = 0;
    for (count, flag) in [(f.normals.len(), NORMALS), (f.uvs.len(), UVS), (f.weights.len(), SKIN)] {
        if count != 0 {
            if count != n {
                return None;
            }
            flags |= flag;
        }
    }
    if f.joints.len() != f.weights.len() {
        return None;
    }
    if f.normalized_scale.is_some() {
        flags |= SCALE;
    }
    Some(flags)
}

/// Never turn a large generated level into another copy of the asset.
/// Charge uncompressed vertices and indices, so the decision needs only
/// the counts. One encoding, including for poorly compressible data.
fn with_vertices_len(faces: &[MeshFace], tags: &[u8], high: High) -> Option<usize> {
    let limit = (high.bytes / 2).min(MAX_READY);
    let header = HEADER + BLOCK_HEADER + if high.worn.is_some() { WORN_BYTES } else { 0 };
    let mut bytes = 4;
    for (f, &bits) in faces.iter().zip(tags) {
        bytes += direct::size(f.positions.len(), f.indices.len(), bits);
        if header + bytes > limit {
            return None;
        }
    }
    Some(bytes)
}

fn write_floats<const N: usize>(out: &mut Vec<u8>, values: &[[f32; N]]) {
    out.extend(values.as_flattened().iter().flat_map(|x| x.to_le_bytes()));
}

/// Both predictors wrap at 2^16. Source numbers tend to be near their
/// predecessor. Output vertices follow first use, so a new index costs
/// zero and a repeat often a small distance. Keeping the high bytes
/// together gives the compressor long runs and the reader a fixed stride.
fn write_numbers(out: &mut Vec<u8>, values: impl ExactSizeIterator<Item = u16>, source: bool) {
    let n = values.len();
    let start = out.len();
    out.resize(start + 2 * n, 0);
    let (low, high) = out[start..].split_at_mut(n);
    let mut next = 0u16;
    for ((lo, hi), value) in low.iter_mut().zip(high).zip(values) {
        let code = if source {
            let diff = value.wrapping_sub(next) as i16;
            next = value;
            ((diff << 1) ^ (diff >> 15)) as u16
        } else {
            let distance = next.wrapping_sub(value);
            next = next.wrapping_add(u16::from(distance == 0));
            distance
        };
        [*lo, *hi] = code.to_le_bytes();
    }
}

/// Keep each byte of a float alongside the same byte of the other
/// components. Smoothing usually changes only the low bits of a normal, and
/// few positions move.
fn write_changes(out: &mut Vec<u8>, made: &[[f32; 3]], src: &[[f32; 3]], numbers: &[u32]) {
    let stride = numbers.len() * 3;
    let offset = out.len();
    out.resize(offset + 4 * stride, 0);
    for (i, (&index, value)) in numbers.iter().zip(made).enumerate() {
        let original = src[index as usize];
        for k in 0..3 {
            let change = value[k].to_bits() ^ original[k].to_bits();
            for (j, b) in change.to_le_bytes().into_iter().enumerate() {
                out[offset + j * stride + 3 * i + k] = b;
            }
        }
    }
}

/// Confirm the simplifier kept these source attributes, in its own
/// order. An empty face still occupies its material slot.
fn check_face(f: &MeshFace, src: &MeshFace, numbers: &[u32]) -> Option<u8> {
    let n = f.positions.len();
    let mut bits = flags(f)?;
    let source = flags(src)?;
    if numbers.len() != n
        || n > src.positions.len()
        || src.positions.len() > MAX_VERTICES
        || f.indices.len() > MAX_INDICES
        || !f.indices.len().is_multiple_of(3)
        || f.indices.iter().copied().max().is_some_and(|i| usize::from(i) >= n)
        || !finite(f.positions.as_flattened())
        || !finite(f.normals.as_flattened())
        || !finite(f.uvs.as_flattened())
        || !finite(f.weights.as_flattened())
        || f.normalized_scale.is_some_and(|s| s.iter().any(|v| !v.is_finite() || *v <= 0.0))
        || (n > 0 && (bits ^ source) & (UVS | SKIN) != 0)
        || (bits & NORMALS != 0 && source & NORMALS == 0)
        || f.normalized_scale.map(|s| s.map(f32::to_bits)) != src.normalized_scale.map(|s| s.map(f32::to_bits))
    {
        return None;
    }
    let mut same = bits & NORMALS != 0;
    for (i, &number) in numbers.iter().enumerate() {
        let j = number as usize;
        let (at, from) = (f.positions[i], *src.positions.get(j)?);
        if at.map(f32::to_bits) != from.map(f32::to_bits) {
            bits |= MOVED;
        }
        if at.iter().zip(&from).any(|(a, b)| (a - b).abs() > FARTHEST)
            || (bits & UVS != 0 && f.uvs[i].map(f32::to_bits) != src.uvs[j].map(f32::to_bits))
            || (bits & SKIN != 0 && (f.joints[i] != src.joints[j] || f.weights[i].map(f32::to_bits) != src.weights[j].map(f32::to_bits)))
        {
            return None;
        }
        if same {
            same = f.normals[i].map(f32::to_bits) == src.normals[j].map(f32::to_bits);
        }
    }
    if same {
        bits |= ORIGINAL_NORMALS;
    }
    Some(bits)
}

struct Prepared {
    header: Vec<u8>,
    raw: Vec<u8>,
}

impl Prepared {
    fn write(self, path: &Path) -> bool {
        let Some(bytes) = self.encode() else { return false };
        mesh_pack::keep_made(path, bytes).is_none_or(|bytes| crate::cache::write_queued(path, &bytes).is_ok())
    }

    fn encode(self) -> Option<Vec<u8>> {
        let Self { header: mut out, raw } = self;
        if raw.is_empty() {
            return Some(out);
        }
        out.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        out.extend_from_slice(&crc32fast::hash(&raw).to_le_bytes());
        let bound = lz4_flex::block::get_maximum_output_size(raw.len());
        let start = out.len();
        out.try_reserve_exact(bound).ok()?;
        out.resize(start + bound, 0);
        let len = lz4_flex::block::compress_into(&raw, &mut out[start..]).ok()?;
        out.truncate(start + len);
        Some(out)
    }
}

#[cfg(test)]
fn encode(max_error: f32, made: Option<(Source, &[MeshFace], &Origin<'_>)>, high: Option<High>, simplifier: u32) -> Option<Vec<u8>> {
    prepare(max_error, made, high, simplifier)?.encode()
}

/// AULV, format, simplifier, error and kind, then optional worn bounds.
/// A decision ends here. A generated level continues with the raw size
/// and CRC32 followed by an LZ4 block of the faces in material order.
fn prepare(max_error: f32, made: Option<(Source, &[MeshFace], &Origin<'_>)>, high: Option<High>, simplifier: u32) -> Option<Prepared> {
    if !max_error.is_finite() || max_error <= 0.0 {
        return None;
    }
    let header = |kind: u8, high: Option<High>| {
        let worn = high.and_then(|h| h.worn).filter(WornBounds::valid);
        let mut out = Vec::with_capacity(HEADER + WORN_BYTES * usize::from(worn.is_some()));
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&FORMAT.to_le_bytes());
        out.extend_from_slice(&simplifier.to_le_bytes());
        out.extend_from_slice(&max_error.to_le_bytes());
        out.push(kind | if worn.is_some() { WORN } else { 0 });
        if let Some(bounds) = worn {
            write_floats(&mut out, &[bounds.scale]);
            out.extend_from_slice(&bounds.extent.to_le_bytes());
            out.extend_from_slice(&bounds.joints);
        }
        out
    };
    let Some((source, faces, origin)) = made else {
        return Some(Prepared {
            header: header(0, high),
            raw: Vec::new(),
        });
    };
    let from = origin.faces.as_ref();
    let order = &origin.vertices;
    if faces.is_empty() || faces.len() > MAX_FACES || faces.len() != from.len() || faces.len() != order.len() {
        return None;
    }
    let rows = faces.iter().zip(from).zip(order);
    let mut tags = Vec::with_capacity(faces.len());
    let mut size = 4;
    for ((f, src), numbers) in rows.clone() {
        let bits = check_face(f, src, numbers)?;
        // Counts and flags, source numbers, triangle indices, then the
        // residuals of the positions and normals only when one changed.
        size += 9 + 2 * f.positions.len() + 2 * f.indices.len();
        if bits & MOVED != 0 {
            size += 12 * f.positions.len();
        }
        if bits & (NORMALS | ORIGINAL_NORMALS) == NORMALS {
            size += 12 * f.normals.len();
        }
        if size > MAX_RAW {
            return None;
        }
        tags.push(bits);
    }
    let high = high.map(|mut h| {
        if source == Source::High {
            h.worn = None;
        }
        h
    });
    let complete = high.and_then(|h| with_vertices_len(faces, &tags, h));
    let direct = complete.is_some();
    let size = complete.unwrap_or(size);
    let kind = match (source, direct) {
        (Source::High, false) => 2,
        (Source::High, true) => 4,
        (Source::Level, false) => 1,
        (Source::Level, true) => 3,
    };
    let out = header(kind, high.filter(|_| direct));
    let mut raw = Vec::new();
    raw.try_reserve_exact(size).ok()?;
    raw.extend_from_slice(&(faces.len() as u32).to_le_bytes());
    for (((f, src), numbers), bits) in rows.zip(tags) {
        raw.extend_from_slice(&(f.positions.len() as u32).to_le_bytes());
        raw.extend_from_slice(&(f.indices.len() as u32).to_le_bytes());
        if direct {
            raw.push(bits & !(ORIGINAL_NORMALS | MOVED));
            direct::write(&mut raw, f, bits);
        } else {
            raw.push(bits);
            write_numbers(&mut raw, numbers.iter().map(|&i| i as u16), true);
            if bits & MOVED != 0 {
                write_changes(&mut raw, &f.positions, &src.positions, numbers);
            }
            if bits & (NORMALS | ORIGINAL_NORMALS) == NORMALS {
                write_changes(&mut raw, &f.normals, &src.normals, numbers);
            }
        }
        write_numbers(&mut raw, f.indices.iter().copied(), false);
    }
    debug_assert!(raw.len() <= size);
    Some(Prepared { header: out, raw })
}

/// A checked little-endian reader for one cache file.
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn xyz(&mut self) -> Option<[f32; 3]> {
        Some(self.take(12)?.as_chunks::<4>().0.first_chunk::<3>()?.map(f32::from_le_bytes))
    }

    fn floats<const N: usize>(&mut self, count: usize) -> Option<Vec<[f32; N]>> {
        let words = self.take(count * 4 * N)?.as_chunks::<4>().0;
        let values: Vec<_> = words.as_chunks::<N>().0.iter().map(|row| row.map(f32::from_le_bytes)).collect();
        finite(values.as_flattened()).then_some(values)
    }

    fn numbers(&mut self, count: usize, limit: usize, source: bool) -> Option<Vec<u16>> {
        let low = self.take(count)?;
        let high = self.take(count)?;
        let mut next = 0u16;
        let values: Vec<_> = low
            .iter()
            .zip(high)
            .map(|(&lo, &hi)| {
                let code = u16::from_le_bytes([lo, hi]);
                if source {
                    let diff = (code >> 1) ^ 0u16.wrapping_sub(code & 1);
                    next = next.wrapping_add(diff);
                    next
                } else {
                    let value = next.wrapping_sub(code);
                    next = next.wrapping_add(u16::from(code == 0));
                    value
                }
            })
            .collect();
        if values.iter().copied().max().is_some_and(|i| usize::from(i) >= limit) {
            return None;
        }
        Some(values)
    }

    /// The values of `write_changes`.
    fn changed(&mut self, src: &[[f32; 3]], numbers: &[u16]) -> Option<Vec<[f32; 3]>> {
        let n = numbers.len();
        let bytes = self.take(12 * n)?.as_chunks::<3>().0;
        let (lo, rest) = bytes.split_at(n);
        let (mid, rest) = rest.split_at(n);
        let (hi, top) = rest.split_at(n);
        let values: Vec<[f32; 3]> = numbers
            .iter()
            .enumerate()
            .map(|(i, &index)| {
                let original = src[usize::from(index)];
                std::array::from_fn(|k| {
                    let change = u32::from_le_bytes([lo[i][k], mid[i][k], hi[i][k], top[i][k]]);
                    f32::from_bits(original[k].to_bits() ^ change)
                })
            })
            .collect();
        finite(values.as_flattened()).then_some(values)
    }

    fn gather(&mut self, src: &MeshFace, n: usize, bits: u8) -> Option<MeshFace> {
        let source = flags(src)?;
        if n > src.positions.len()
            || bits & !(source | ORIGINAL_NORMALS | MOVED) != 0
            || (bits & ORIGINAL_NORMALS != 0 && bits & NORMALS == 0)
            || (n > 0 && (bits ^ source) & (UVS | SKIN) != 0)
            || (bits ^ source) & SCALE != 0
        {
            return None;
        }
        let numbers = self.numbers(n, src.positions.len(), true)?;
        let each = || numbers.iter().map(|&i| usize::from(i));
        let mut f = MeshFace {
            positions: if bits & MOVED != 0 {
                self.changed(&src.positions, &numbers)?
            } else {
                each().map(|i| src.positions[i]).collect()
            },
            normalized_scale: src.normalized_scale,
            ..MeshFace::default()
        };
        if bits & UVS != 0 {
            f.uvs = each().map(|i| src.uvs[i]).collect();
        }
        if bits & SKIN != 0 {
            f.joints = each().map(|i| src.joints[i]).collect();
            f.weights = each().map(|i| src.weights[i]).collect();
        }
        if bits & ORIGINAL_NORMALS != 0 {
            f.normals = each().map(|i| src.normals[i]).collect();
        } else if bits & NORMALS != 0 {
            f.normals = self.changed(&src.normals, &numbers)?;
        }
        Some(f)
    }
}

fn decode(bytes: Vec<u8>, simplifier: u32) -> Option<Kept> {
    let mut c = Cursor(&bytes);
    if c.take(4)? != MAGIC {
        return None;
    }
    let format = u16::from_le_bytes(c.take(2)?.try_into().ok()?);
    if c.u32()? != simplifier {
        return None;
    }
    let error = f32::from_bits(c.u32()?);
    let tag = c.byte()?;
    if !error.is_finite() || error <= 0.0 {
        return None;
    }
    // The v1 decision contained no geometry. It is still exact.
    if format != FORMAT && !(format == 1 && tag == 0) {
        return None;
    }
    let kind = match tag & !WORN {
        0 => Kind::Uploaded,
        1 => Kind::Made(Source::Level),
        2 => Kind::Made(Source::High),
        3 => Kind::Ready(Source::Level),
        4 => Kind::Ready(Source::High),
        _ => return None,
    };
    let worn = if tag & WORN != 0 {
        let scale = c.xyz()?;
        let extent = f32::from_bits(c.u32()?);
        let bounds = WornBounds {
            scale,
            extent,
            joints: c.take(32)?.try_into().ok()?,
        };
        if !matches!(kind, Kind::Ready(Source::Level) | Kind::Uploaded) || !bounds.valid() {
            return None;
        }
        Some(bounds)
    } else {
        None
    };
    if (kind == Kind::Uploaded) != c.0.is_empty() {
        return None;
    }
    Some(Kept { kind, worn, error, bytes })
}

impl Kept {
    pub fn fits(&self, asked: f32) -> bool {
        fits(self.error, asked)
    }

    fn expand(&self) -> Option<Vec<u8>> {
        let mut c = Cursor(&self.bytes);
        c.take(HEADER + if self.worn.is_some() { WORN_BYTES } else { 0 })?;
        let count = c.u32()? as usize;
        let limit = if matches!(self.kind, Kind::Ready(_)) { MAX_READY } else { MAX_RAW };
        if !(4..=limit).contains(&count) {
            return None;
        }
        let checksum = c.u32()?;
        if c.0.is_empty() || c.0.len() > lz4_flex::block::get_maximum_output_size(count) {
            return None;
        }
        let mut raw = Vec::new();
        raw.try_reserve_exact(count).ok()?;
        raw.resize(count, 0);
        let written = lz4_flex::block::decompress_into(c.0, &mut raw).ok()?;
        (written == count && crc32fast::hash(&raw) == checksum).then_some(raw)
    }

    /// Restore the faces, with no source only for a complete variant.
    pub fn faces(&self, from: Option<&[MeshFace]>) -> Option<Vec<MeshFace>> {
        if !matches!((self.kind, from), (Kind::Made(_), Some(_)) | (Kind::Ready(_), None)) {
            return None;
        }
        let raw = self.expand()?;
        let mut c = Cursor(&raw);
        let count = c.u32()? as usize;
        if !(1..=MAX_FACES).contains(&count) || from.is_some_and(|src| src.len() != count) {
            return None;
        }
        let mut faces = Vec::with_capacity(count);
        let mut room = MAX_READY - 4;
        for i in 0..count {
            let (n, indices) = (c.u32()? as usize, c.u32()? as usize);
            if n > MAX_VERTICES || indices > MAX_INDICES || !indices.is_multiple_of(3) {
                return None;
            }
            let bits = c.byte()?;
            let mut face = match from {
                Some(src) => c.gather(&src[i], n, bits)?,
                None => {
                    room = room.checked_sub(direct::size(n, indices, bits))?;
                    c.direct(n, bits)?
                }
            };
            face.indices = c.numbers(indices, n, false)?;
            faces.push(face);
        }
        c.0.is_empty().then_some(faces)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A face of `n` vertices on a curve, rigged or not.
    fn source(n: usize, skin: bool) -> MeshFace {
        let mut f = MeshFace::default();
        for i in 0..n {
            let t = i as f32 / n as f32 * std::f32::consts::TAU;
            f.positions.push([t.cos(), t.sin(), i as f32 * 0.01]);
            f.normals.push([t.cos(), t.sin(), 0.0]);
            f.uvs.push([t, 0.5]);
            if skin {
                f.joints.push([1, 2, 0, 0]);
                f.weights.push([0.75, 0.25, 0.0, 0.0]);
            }
        }
        for i in 1..n - 1 {
            f.indices.extend_from_slice(&[0, i as u16, i as u16 + 1]);
        }
        f.normalized_scale = skin.then_some([2.0, 1.0, 0.5]);
        f
    }

    /// A level of `src` as the simplifier makes it: some of its vertices,
    /// with normals of their own.
    fn level(src: &MeshFace) -> MeshFace {
        let keep = [0usize, 3, 5, 7];
        let mut f = MeshFace {
            positions: keep.iter().map(|&i| src.positions[i]).collect(),
            normals: keep.iter().map(|&i| [src.normals[i][0], src.normals[i][1], 0.3]).collect(),
            uvs: keep.iter().map(|&i| src.uvs[i]).collect(),
            indices: vec![0, 1, 2, 0, 2, 3],
            normalized_scale: src.normalized_scale,
            ..MeshFace::default()
        };
        let len = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        f.normals.iter_mut().for_each(|n| *n = n.map(|v| v / len(*n)));
        if !src.joints.is_empty() {
            f.joints = keep.iter().map(|&i| src.joints[i]).collect();
            f.weights = keep.iter().map(|&i| src.weights[i]).collect();
        }
        f
    }

    fn origin(from: &[MeshFace]) -> Origin<'_> {
        Origin {
            faces: Cow::Borrowed(from),
            vertices: from
                .iter()
                .map(|f| if f.positions.is_empty() { Vec::new() } else { vec![0, 3, 5, 7] })
                .collect(),
        }
    }

    fn cached(max_error: f32, src: Source, faces: &[MeshFace], origin: &Origin<'_>) -> Option<Vec<u8>> {
        encode(max_error, Some((src, faces, origin)), None, 7)
    }

    fn back(bytes: &[u8], asked: f32, from: &[MeshFace]) -> Option<Vec<MeshFace>> {
        let file = decode(bytes.to_vec(), 7)?;
        file.fits(asked).then_some(())?;
        file.faces(Some(from))
    }

    #[test]
    fn only_a_valid_level_is_published() {
        let dir = std::env::temp_dir().join(format!("aurora-level-{}", uuid::Uuid::new_v4()));
        let path = dir.join("test.lv31");
        let from = [source(12, false)];
        let mut made = [level(&from[0])];
        // No parent directory yet.
        assert!(!save(None, &path, 0.002, Some((Source::Level, &made, &origin(&from))), None));
        std::fs::create_dir(&dir).unwrap();
        made[0].positions[0][0] += 1.0;
        assert!(!save(None, &path, 0.002, Some((Source::Level, &made, &origin(&from))), None));
        assert!(!path.exists());
        made[0] = level(&from[0]);
        assert!(save(None, &path, 0.002, Some((Source::Level, &made, &origin(&from))), None));
        assert_eq!(load(&path).unwrap().kind, Kind::Made(Source::Level));
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn duplicate_vertices_keep_the_number_selected_by_the_simplifier() {
        for (n, skin) in [(8, true), (8, false), (24, true), (24, false)] {
            let mut src = source(n, skin);
            src.positions[7] = src.positions[0];
            src.uvs[7] = src.uvs[0];
            let made = level(&src);
            let from = [src];
            let mut selected = origin(&from);
            let faces = [made];
            let bytes = cached(0.002, Source::Level, &faces, &selected).unwrap();
            // The old writer used the first identical position, UV and skin.
            // Normals are stored separately and may differ at the two indices.
            selected.vertices[0][3] = 0;
            let old = cached(0.002, Source::Level, &faces, &selected).unwrap();
            assert_eq!(back(&bytes, 0.002, &from).unwrap(), back(&old, 0.002, &from).unwrap());
            let raw = decode(bytes, 7).unwrap().expand().unwrap();
            let mut c = Cursor(&raw);
            assert_eq!(c.u32(), Some(1));
            assert_eq!(c.u32(), Some(4));
            assert_eq!(c.u32(), Some(6));
            assert_eq!(c.byte().unwrap() & (NORMALS | ORIGINAL_NORMALS), NORMALS);
            assert_eq!(c.numbers(4, n, true).unwrap(), [0, 3, 5, 7]);
        }
    }

    #[test]
    fn last_source_number_round_trips_without_wrapping() {
        let from = [source(MAX_VERTICES, false)];
        let mut origin = origin(&from);
        let mut made = [level(&from[0])];
        let last = MAX_VERTICES - 1;
        made[0].positions[0] = from[0].positions[last];
        made[0].uvs[0] = from[0].uvs[last];
        origin.vertices[0][0] = last as u32;
        let bytes = cached(0.002, Source::Level, &made, &origin).unwrap();
        assert_eq!(back(&bytes, 0.002, &from).unwrap()[0].positions, made[0].positions);
    }

    #[test]
    fn wrong_source_numbers_or_attributes_are_refused() {
        let from = [source(12, true)];
        let mut origin = origin(&from);
        let mut made = [level(&from[0])];
        let accepts = |faces: &[MeshFace], origin: &Origin<'_>| cached(0.002, Source::Level, faces, origin).is_some();
        assert!(accepts(&made, &origin));
        made[0].weights[0][0] = 0.125;
        assert!(!accepts(&made, &origin));
        made[0] = level(&from[0]);
        made[0].joints[1][0] = 2;
        assert!(!accepts(&made, &origin));
        made[0] = level(&from[0]);
        made[0].uvs[2][0] = 0.0;
        assert!(!accepts(&made, &origin));
        made[0] = level(&from[0]);
        for bad in [2, 12, 65536, u32::MAX] {
            origin.vertices[0][0] = bad;
            assert!(!accepts(&made, &origin));
        }
        origin.vertices[0][0] = 0;
        origin.vertices[0].pop();
        assert!(!accepts(&made, &origin));
        origin.vertices.clear();
        assert!(!accepts(&made, &origin));
    }

    /// A restored level has exactly the normals its first tangent job saw.
    #[test]
    fn a_level_comes_back_as_made() {
        let from = [source(12, false), source(10, true), source(9, false), MeshFace::default()];
        let mut made = [level(&from[0]), level(&from[1]), level(&from[2]), MeshFace::default()];
        made[2].normals.clear();
        let bytes = cached(0.002, Source::High, &made, &origin(&from)).expect("encoded");
        assert_eq!(decode(bytes.clone(), 7).unwrap().kind, Kind::Made(Source::High));
        let faces = back(&bytes, 0.002, &from).expect("read");
        assert_eq!(faces.len(), made.len());
        for (a, b) in faces.iter().zip(&made) {
            assert_eq!(a.positions, b.positions);
            assert_eq!(a.uvs, b.uvs);
            assert_eq!(a.indices, b.indices);
            assert_eq!(a.joints, b.joints);
            assert_eq!(a.weights, b.weights);
            assert_eq!(a.normalized_scale, b.normalized_scale);
            assert_eq!(a.normals.len(), b.normals.len());
            for (n, m) in a.normals.iter().zip(&b.normals) {
                assert_eq!(n.map(f32::to_bits), m.map(f32::to_bits));
            }
        }
        let uploaded = encode(0.002, None, None, 7).expect("encoded");
        assert_eq!(decode(uploaded, 7).unwrap().kind, Kind::Uploaded);
    }

    /// A layer put back over the one it covers (`mesh_lod::layers`).
    #[test]
    fn moved_vertices_come_back_where_they_were_put() {
        for (n, high) in [
            (12, None),
            (
                12,
                Some(High {
                    bytes: 1 << 20,
                    worn: None,
                }),
            ),
            (300, None),
        ] {
            let from = [source(n, true), source(n, false)];
            let mut made = [level(&from[0]), level(&from[1])];
            made[1].positions[2][1] += 0.0004;
            made[1].positions[3][0] -= 0.0013;
            made[1].positions[1][2] += aurora_assets::mesh_lod::FARTHEST;
            let bytes = encode(0.002, Some((Source::Level, &made, &origin(&from))), high, 7).expect("encoded");
            let file = decode(bytes, 7).unwrap();
            assert_eq!(file.kind == Kind::Ready(Source::Level), high.is_some());
            let faces = file.faces(high.is_none().then_some(&from[..])).expect("read");
            for (a, b) in faces.iter().zip(&made) {
                for (x, y) in a.positions.iter().chain(&a.normals).zip(b.positions.iter().chain(&b.normals)) {
                    assert_eq!(x.map(f32::to_bits), y.map(f32::to_bits));
                }
                assert_eq!((&a.uvs, &a.indices, &a.weights), (&b.uvs, &b.indices, &b.weights));
            }
        }
    }

    #[test]
    fn old_decisions_still_work_but_old_geometry_is_replaced() {
        let mut bytes = encode(0.002, None, None, 7).expect("decision");
        assert_eq!(bytes.len(), HEADER);
        bytes[4..6].copy_from_slice(&1u16.to_le_bytes());
        let file = decode(bytes.clone(), 7).unwrap();
        assert_eq!(file.kind, Kind::Uploaded);
        assert!(file.fits(0.002));
        assert!(!file.fits(0.001));
        assert!(decode(bytes.clone(), 8).is_none());
        bytes.push(0);
        assert!(decode(bytes, 7).is_none());
        let from = [source(12, true)];
        let mut old = cached(0.002, Source::Level, &[level(&from[0])], &origin(&from)).unwrap();
        old[4..6].copy_from_slice(&1u16.to_le_bytes());
        assert!(decode(old, 7).is_none());
    }

    #[test]
    fn small_high_variants_keep_exact_inputs_without_the_original() {
        let bounds = WornBounds {
            extent: 1.5,
            scale: [2.0, 0.5, 1.0],
            joints: [19; 32],
        };
        let from = [source(12, false), source(11, true), MeshFace::default()];
        let mut made = [level(&from[0]), level(&from[1]), MeshFace::default()];
        made[0].normals[1] = [-0.0, 0.0, -1.0];
        let make = |bytes, source| {
            let high = High { bytes, worn: Some(bounds) };
            encode(0.002, Some((source, &made, &origin(&from))), Some(high), 7).unwrap()
        };
        let bytes = make(64 << 10, Source::Level);
        let direct = decode(bytes.clone(), 7).unwrap();
        assert_eq!(direct.kind, Kind::Ready(Source::Level));
        assert_eq!(direct.worn, Some(bounds));
        assert!(direct.faces(Some(&from)).is_none());
        let faces = direct.faces(None).unwrap();
        assert_eq!(faces, made);
        assert_eq!(faces[0].normals[1][0].to_bits(), (-0.0f32).to_bits());
        let small = decode(make(60, Source::Level), 7).unwrap();
        assert_eq!(small.kind, Kind::Made(Source::Level));
        assert!(small.worn.is_none());
        assert!(small.faces(None).is_none());
        let back = small.faces(Some(&from)).unwrap();
        assert_eq!(back, made);
        assert_eq!(back[0].normals[1][0].to_bits(), (-0.0f32).to_bits());
        let repair = decode(make(64 << 10, Source::High), 7).unwrap();
        assert_eq!(repair.kind, Kind::Ready(Source::High));
        assert_eq!(repair.worn, None);
        assert!(repair.faces(Some(&from)).is_none());
        assert_eq!(repair.faces(None).unwrap(), made);
        assert_eq!(decode(make(60, Source::High), 7).unwrap().kind, Kind::Made(Source::High));
        for cut in 0..bytes.len() {
            assert!(decode(bytes[..cut].to_vec(), 7).and_then(|f| f.faces(None)).is_none());
        }
    }

    #[test]
    fn a_small_packed_payload_cannot_expand_past_the_direct_limit() {
        let mut raw = 1u32.to_le_bytes().to_vec();
        raw.extend_from_slice(&65536u32.to_le_bytes());
        raw.extend_from_slice(&0u32.to_le_bytes());
        raw.push(0);
        raw.push(1);
        raw.resize(raw.len() + 6 * 65536, 0);
        assert!(raw.len() < MAX_READY);
        let mut bytes = encode(0.002, None, None, 7).unwrap();
        bytes[HEADER - 1] = 3;
        bytes.extend_from_slice(&(raw.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&crc32fast::hash(&raw).to_le_bytes());
        bytes.extend(lz4_flex::block::compress(&raw));
        let file = decode(bytes, 7).unwrap();
        assert_eq!(file.expand().unwrap(), raw);
        assert!(file.faces(None).is_none());
    }

    #[test]
    fn only_a_valid_cost_and_finite_geometry_can_be_kept() {
        for error in [0., -0.003, f32::NAN, f32::INFINITY] {
            assert!(encode(error, None, None, 7).is_none());
            let mut data = encode(0.001, None, None, 7).unwrap();
            data[10..14].copy_from_slice(&error.to_le_bytes());
            assert!(decode(data, 7).is_none());
        }
        let from = [source(12, true)];
        let mut made = [level(&from[0])];
        made[0].normals[1][1] = f32::NAN;
        assert!(cached(0.002, Source::Level, &made, &origin(&from)).is_none());
        let mut from = from;
        from[0].weights[0][0] = f32::INFINITY;
        let made = [level(&from[0])];
        assert!(cached(0.002, Source::Level, &made, &origin(&from)).is_none());
    }

    #[test]
    fn a_worn_decision_has_no_geometry_and_keeps_the_bounds() {
        let bounds = WornBounds {
            scale: [2., 3., 1.],
            extent: 4.5,
            joints: [7; 32],
        };
        let high = High {
            bytes: 1000,
            worn: Some(bounds),
        };
        let mut bytes = encode(0.002, None, Some(high), 7).unwrap();
        assert_eq!(bytes.len(), HEADER + WORN_BYTES);
        let got = decode(bytes.clone(), 7).unwrap();
        assert_eq!(got.kind, Kind::Uploaded);
        assert_eq!(got.worn, Some(bounds));
        assert!(got.faces(None).is_none());
        for cut in 0..bytes.len() {
            assert!(decode(bytes[..cut].to_vec(), 7).is_none());
        }
        for offset in [HEADER, HEADER + 12] {
            let mut bad = bytes.clone();
            bad[offset..offset + 4].copy_from_slice(&f32::NAN.to_le_bytes());
            assert!(decode(bad, 7).is_none());
        }
        bytes.push(0);
        assert!(decode(bytes, 7).is_none());
    }

    #[test]
    fn both_index_streams_keep_the_full_u16_range() {
        let mut words = (0..=u16::MAX).collect::<Vec<u16>>();
        words.extend([0, u16::MAX, 1, 32769, 32768, 0, 500, 300]);
        for source in [false, true] {
            let mut bytes = Vec::new();
            write_numbers(&mut bytes, words.iter().copied(), source);
            let mut c = Cursor(&bytes);
            assert_eq!(c.numbers(words.len(), MAX_VERTICES, source).unwrap(), words);
            assert!(c.0.is_empty());
            assert!(Cursor(&bytes).numbers(words.len(), MAX_VERTICES - 1, source).is_none());
        }
        for len in 0..4 {
            assert!(Cursor(&[0; 4][..len]).numbers(2, 1, true).is_none());
        }
    }

    #[test]
    fn unchanged_normals_need_no_residual_and_bad_streams_are_refused() {
        let from = [source(9, false)];
        let origin = origin(&from);
        let mut made = level(&from[0]);
        made.normals = origin.vertices[0].iter().map(|&i| from[0].normals[i as usize]).collect();
        let made = [made];
        let bytes = cached(0.002, Source::Level, &made, &origin).unwrap();
        let raw = decode(bytes.clone(), 7).unwrap().expand().unwrap();
        assert_ne!(raw[12] & ORIGINAL_NORMALS, 0);
        assert_eq!(back(&bytes, 0.002, &from).unwrap(), made);
        let mut broken = bytes.clone();
        broken[HEADER + 4] ^= 1;
        assert!(back(&broken, 0.002, &from).is_none());
        let mut broken = bytes.clone();
        broken.extend_from_slice(&[0, 0]);
        assert!(back(&broken, 0.002, &from).is_none());
        for len in [0, raw.len() - 1, raw.len() + 1, MAX_RAW + 1] {
            let mut broken = bytes.clone();
            broken[HEADER..HEADER + 4].copy_from_slice(&(len as u32).to_le_bytes());
            assert!(back(&broken, 0.002, &from).is_none());
        }
        let mut bad = bytes;
        *bad.last_mut().unwrap() ^= 1;
        assert!(back(&bad, 0.002, &from).is_none());
    }

    /// A level serves an error a little larger than its own, not a smaller
    /// one, nor one much larger; nor another simplifier's, nor another
    /// source.
    #[test]
    fn a_level_serves_only_its_error_simplifier_and_source() {
        let from = [source(12, false)];
        let bytes = cached(0.002, Source::Level, &[level(&from[0])], &origin(&from)).expect("encoded");
        assert!(back(&bytes, 0.0025, &from).is_some());
        assert!(!decode(bytes.clone(), 7).unwrap().fits(0.0019));
        assert!(!decode(bytes.clone(), 7).unwrap().fits(0.004));
        assert!(!decode(bytes.clone(), 7).unwrap().fits(f32::NAN));
        assert!(decode(bytes.clone(), 8).is_none());
        // a source too short, or with another number of faces
        assert!(back(&bytes, 0.002, &[source(5, false)]).is_none());
        assert!(back(&bytes, 0.002, &[source(12, false), source(12, false)]).is_none());
    }

    /// A level with a vertex its source does not have is not kept, and a
    /// damaged file is no level.
    #[test]
    fn a_damaged_or_foreign_level_is_refused() {
        let from = [source(12, true)];
        let mut foreign = level(&from[0]);
        foreign.positions[1][0] += 2.0 * aurora_assets::mesh_lod::FARTHEST;
        assert!(cached(0.002, Source::Level, &[foreign], &origin(&from)).is_none());
        let bytes = cached(0.002, Source::Level, &[level(&from[0])], &origin(&from)).expect("encoded");
        for cut in 0..bytes.len() {
            assert!(back(&bytes[..cut], 0.002, &from).is_none(), "cut at {cut}");
        }
        assert!(decode(b"AULV".to_vec(), 7).is_none());
    }
}
