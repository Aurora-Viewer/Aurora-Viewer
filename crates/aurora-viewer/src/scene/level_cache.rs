//! The levels of detail the viewer made for a mesh, kept in the disk cache
//! (`MeshStreamer`, "Repair poor levels of detail" and "Lighten dense
//! meshes seen from a distance"): a mesh seen again, after a teleport, a
//! relog or in a later session, takes its generated levels back instead of
//! simplifying it again. Aurora's own: the reference viewers draw the
//! levels as uploaded.
//!
//! A generated level only holds vertices of the level it was made from
//! (`aurora_assets::mesh_lod`: collapses onto existing vertices), with
//! normals of its own (smoothed over the width of detail its error does
//! not show). So a file holds, for each vertex, its number in its source
//! face and its normal, and the triangles: some 6 bytes a vertex and 6 a
//! triangle before deflating, where the vertex as drawn takes 32 to 52.
//! The source is decoded again from the asset, which is held.
//!
//! One file a level, in the meshes' folder of the store beside the asset
//! (`<name>.lv<level><version>`, `cache::path`), under the store's size
//! limit like the rest. It holds `AULV`, the version of this format, that of
//! the simplifier (`aurora_assets::mesh_lod::VERSION`), the error the
//! level was made within, a byte: 0 for a level drawn as uploaded (nothing
//! was worth generating), 1 for one made from the uploaded level itself, 2
//! from the high level; then, deflated, the number of faces and each face
//! as its vertex and index counts, a byte (1: with normals), the source
//! number of each vertex, its normal (octahedral, two signed 16-bit
//! values) and the indices (little endian). An asset id never names other
//! bytes, so the file stays right while its format, the simplifier and the
//! error do.

use std::borrow::Cow;
use std::io::{Read, Write};
use std::path::Path;

use aurora_assets::MeshFace;

const MAGIC: &[u8; 4] = b"AULV";
/// The format of these files.
const FORMAT: u16 = 1;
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

/// What a file holds for a level.
pub enum Kept {
    /// Drawn as uploaded.
    Uploaded,
    /// Made from `Source`: `Made::faces` puts it back together.
    Made(Source, Made),
}

/// A generated level as read, waiting for its source.
pub struct Made(Vec<u8>);

/// The file of level `lod` (variant `alt`) of mesh `id` in the store `dir`;
/// none with `AURORA_LOD_CACHE=off` (each level made again, to time the
/// jobs or compare).
pub fn path(dir: &Path, id: &uuid::Uuid, lod: u8, alt: u8) -> Option<std::path::PathBuf> {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    let off = *OFF.get_or_init(|| std::env::var("AURORA_LOD_CACHE").is_ok_and(|v| v.eq_ignore_ascii_case("off")));
    (!off).then(|| crate::cache::path(dir, "mesh", id, &format!("lv{lod}{alt}")))
}

/// The level kept at `path` for the error `max_error`; `None` when there is
/// none, it is damaged, or was made for another error or simplifier.
pub fn load(path: &Path, max_error: f32) -> Option<Kept> {
    let bytes = crate::cache::read_touch(path).ok()?;
    decode(&bytes, max_error, aurora_assets::mesh_lod::VERSION)
}

/// Keep a level made within `max_error`: `made` from `source` (`None`:
/// drawn as uploaded). A level whose vertices are not all its source's is
/// not kept. Report whether a later visit can use the saved level.
pub fn save(path: &Path, max_error: f32, made: Option<(Source, &[MeshFace], &Origin<'_>)>) -> bool {
    encode(max_error, made, aurora_assets::mesh_lod::VERSION).is_some_and(|bytes| crate::cache::write(path, &bytes).is_ok())
}

/// Whether a level made within `made` serves where `asked` is allowed.
fn fits(made: f32, asked: f32) -> bool {
    made.is_finite() && asked.is_finite() && made <= asked && made >= asked * FINEST_KEPT
}

/// A unit normal on two signed 16-bit values (octahedral mapping): within
/// a hundredth of a degree.
fn pack_normal(n: [f32; 3]) -> [i16; 2] {
    let l1 = n[0].abs() + n[1].abs() + n[2].abs();
    if !l1.is_finite() || l1 <= 0.0 {
        return [0, 0];
    }
    let (mut x, mut y) = (n[0] / l1, n[1] / l1);
    if n[2] < 0.0 {
        (x, y) = ((1.0 - y.abs()) * x.signum(), (1.0 - x.abs()) * y.signum());
    }
    [x, y].map(|v| (v.clamp(-1.0, 1.0) * 32767.0).round() as i16)
}

fn unpack_normal(p: [i16; 2]) -> [f32; 3] {
    let (x, y) = (f32::from(p[0]) / 32767.0, f32::from(p[1]) / 32767.0);
    let z = 1.0 - x.abs() - y.abs();
    let (x, y) = if z < 0.0 {
        ((1.0 - y.abs()) * x.signum(), (1.0 - x.abs()) * y.signum())
    } else {
        (x, y)
    };
    let len = (x * x + y * y + z * z).sqrt();
    if len > 0.0 { [x / len, y / len, z / len] } else { [0.0, 0.0, 1.0] }
}

fn position_uv_key(f: &MeshFace, i: usize) -> [u32; 5] {
    let [x, y, z] = f.positions[i].map(f32::to_bits);
    let [u, v] = f.uvs.get(i).copied().unwrap_or_default().map(f32::to_bits);
    [x, y, z, u, v]
}

/// The bits that tell a vertex apart from the others of its face, its
/// normal aside: the level keeps its source's position, texture
/// coordinates and skin.
fn vertex_key(f: &MeshFace, i: usize) -> [u32; 11] {
    let mut key = [0u32; 11];
    key[..5].copy_from_slice(&position_uv_key(f, i));
    if let (Some(j), Some(w)) = (f.joints.get(i), f.weights.get(i)) {
        key[5] = u32::from_le_bytes(*j);
        key[6..10].copy_from_slice(&w.map(f32::to_bits));
    }
    key[10] = 1;
    key
}

fn encode(max_error: f32, made: Option<(Source, &[MeshFace], &Origin<'_>)>, simplifier: u32) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(16);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT.to_le_bytes());
    out.extend_from_slice(&simplifier.to_le_bytes());
    out.extend_from_slice(&max_error.to_le_bytes());
    let Some((source, faces, origin)) = made else {
        out.push(0);
        return Some(out);
    };
    out.push(match source {
        Source::Level => 1,
        Source::High => 2,
    });
    let from = origin.faces.as_ref();
    let order = &origin.vertices;
    if faces.len() > MAX_FACES || faces.len() != from.len() || faces.len() != order.len() {
        return None;
    }
    // Include joint and weight bits where both skin attributes are present.
    let skinned = faces.iter().chain(from).any(|f| !f.joints.is_empty() && !f.weights.is_empty());
    let raw = if skinned {
        encode_faces(faces, from, order, vertex_key)?
    } else {
        encode_faces(faces, from, order, position_uv_key)?
    };
    let mut z = flate2::write::DeflateEncoder::new(out, flate2::Compression::fast());
    z.write_all(&raw).ok()?;
    z.finish().ok()
}

fn encode_faces<const N: usize>(
    faces: &[MeshFace],
    from: &[MeshFace],
    order: &[Vec<u32>],
    key: impl Fn(&MeshFace, usize) -> [u32; N],
) -> Option<Vec<u8>> {
    let mut raw = Vec::new();
    raw.extend_from_slice(&(faces.len() as u32).to_le_bytes());
    for ((f, src), numbers) in faces.iter().zip(from).zip(order) {
        let n = f.positions.len();
        if numbers.len() != n || n > MAX_VERTICES || f.indices.len() > MAX_INDICES || src.positions.len() > MAX_VERTICES {
            return None;
        }
        let normals = f.normals.len() == n;
        raw.extend_from_slice(&(n as u32).to_le_bytes());
        raw.extend_from_slice(&(f.indices.len() as u32).to_le_bytes());
        raw.push(u8::from(normals));
        // The simplifier already gathered these vertices in output order.
        // Confirm their source attributes before recording the indices.
        for (i, &number) in numbers.iter().enumerate() {
            if number as usize >= src.positions.len() || key(f, i) != key(src, number as usize) {
                return None;
            }
            raw.extend_from_slice(&u16::try_from(number).ok()?.to_le_bytes());
        }
        if normals {
            for n in &f.normals {
                pack_normal(*n).iter().for_each(|v| raw.extend_from_slice(&v.to_le_bytes()));
            }
        }
        f.indices.iter().for_each(|i| raw.extend_from_slice(&i.to_le_bytes()));
    }
    Some(raw)
}

/// Reads the bytes of a file, little endian.
struct Cursor<'a>(&'a [u8]);

impl Cursor<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u16s(&mut self, count: usize) -> Option<impl Iterator<Item = u16> + '_> {
        let bytes = self.take(count.checked_mul(2)?)?;
        Some(bytes.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)))
    }
}

fn decode(bytes: &[u8], asked: f32, simplifier: u32) -> Option<Kept> {
    let mut c = Cursor(bytes);
    if c.take(4)? != MAGIC || c.take(2)? != FORMAT.to_le_bytes() || c.u32()? != simplifier {
        return None;
    }
    let made = f32::from_le_bytes(c.take(4)?.try_into().ok()?);
    if !fits(made, asked) {
        return None;
    }
    let source = match c.take(1)? {
        [0] => return Some(Kept::Uploaded),
        [1] => Source::Level,
        [2] => Source::High,
        _ => return None,
    };
    let mut raw = Vec::new();
    flate2::read::DeflateDecoder::new(c.0).read_to_end(&mut raw).ok()?;
    Some(Kept::Made(source, Made(raw)))
}

impl Made {
    /// The level, its vertices taken from `from` (the faces of its
    /// source); `None` when they do not match.
    pub fn faces(&self, from: &[MeshFace]) -> Option<Vec<MeshFace>> {
        let mut c = Cursor(&self.0);
        let count = c.u32()? as usize;
        if count > MAX_FACES || count != from.len() {
            return None;
        }
        let mut faces = Vec::with_capacity(count);
        for src in from {
            let (n, indices) = (c.u32()? as usize, c.u32()? as usize);
            if n > MAX_VERTICES || indices > MAX_INDICES || indices % 3 != 0 {
                return None;
            }
            let normals = match c.take(1)? {
                [0] => false,
                [1] => true,
                _ => return None,
            };
            let bytes = c.take(n * 2)?.as_chunks::<2>().0;
            let numbers = || bytes.iter().map(|&b| usize::from(u16::from_le_bytes(b)));
            let len = src.positions.len();
            if numbers().any(|i| i >= len) {
                return None;
            }
            let mut f = MeshFace {
                positions: numbers().map(|i| src.positions[i]).collect(),
                normalized_scale: src.normalized_scale,
                ..MeshFace::default()
            };
            if src.uvs.len() == len {
                f.uvs = numbers().map(|i| src.uvs[i]).collect();
            }
            if src.joints.len() == len && src.weights.len() == len {
                f.joints = numbers().map(|i| src.joints[i]).collect();
                f.weights = numbers().map(|i| src.weights[i]).collect();
            }
            if normals {
                let packed = c.take(n * 4)?.as_chunks::<4>().0;
                f.normals = packed
                    .iter()
                    .map(|&[a, b, c, d]| unpack_normal([i16::from_le_bytes([a, b]), i16::from_le_bytes([c, d])]))
                    .collect();
            }
            f.indices = c.u16s(indices)?.collect();
            if f.indices.iter().any(|&i| usize::from(i) >= n) {
                return None;
            }
            faces.push(f);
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

    fn back(bytes: &[u8], asked: f32, from: &[MeshFace]) -> Option<Vec<MeshFace>> {
        match decode(bytes, asked, 7)? {
            Kept::Made(_, made) => made.faces(from),
            Kept::Uploaded => None,
        }
    }

    /// Two unit normals within 0.01° (the sine of the angle between them:
    /// its cosine is 1 in single precision).
    fn within_a_hundredth_of_a_degree(n: [f32; 3], m: [f32; 3]) -> bool {
        let c = [n[1] * m[2] - n[2] * m[1], n[2] * m[0] - n[0] * m[2], n[0] * m[1] - n[1] * m[0]];
        let same_side = n[0] * m[0] + n[1] * m[1] + n[2] * m[2] > 0.0;
        same_side && (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt() < 0.01f32.to_radians().sin()
    }

    #[test]
    fn only_a_published_level_can_defer_the_tangent_file() {
        let dir = std::env::temp_dir().join(format!("aurora-level-{}", uuid::Uuid::new_v4()));
        let path = dir.join("test.lv31");
        let from = [source(12, false)];
        let mut made = [level(&from[0])];
        // Missing parent. Failure must not suppress a separate tangent file.
        assert!(!save(&path, 0.002, Some((Source::Level, &made, &origin(&from)))));
        std::fs::create_dir(&dir).unwrap();
        made[0].positions[0][0] += 1.0;
        assert!(!save(&path, 0.002, Some((Source::Level, &made, &origin(&from)))));
        assert!(!path.exists());
        made[0] = level(&from[0]);
        assert!(save(&path, 0.002, Some((Source::Level, &made, &origin(&from)))));
        assert!(matches!(load(&path, 0.002), Some(Kept::Made(Source::Level, _))));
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
            let bytes = encode(0.002, Some((Source::Level, &faces, &selected)), 7).unwrap();
            // The old writer used the first identical position, UV and skin.
            // Normals are stored separately and may differ at the two indices.
            selected.vertices[0][3] = 0;
            let old = encode(0.002, Some((Source::Level, &faces, &selected)), 7).unwrap();
            assert_eq!(back(&bytes, 0.002, &from).unwrap(), back(&old, 0.002, &from).unwrap());
            let Kept::Made(_, made) = decode(&bytes, 0.002, 7).unwrap() else {
                panic!("generated level")
            };
            let mut c = Cursor(&made.0);
            assert_eq!(c.u32(), Some(1));
            assert_eq!(c.u32(), Some(4));
            assert_eq!(c.u32(), Some(6));
            assert_eq!(c.take(1), Some([1].as_slice()));
            assert_eq!(c.u16s(4).unwrap().collect::<Vec<_>>(), [0, 3, 5, 7]);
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
        let bytes = encode(0.002, Some((Source::Level, &made, &origin)), 7).unwrap();
        assert_eq!(back(&bytes, 0.002, &from).unwrap()[0].positions, made[0].positions);
    }

    #[test]
    fn wrong_source_numbers_or_attributes_are_refused() {
        let from = [source(12, true)];
        let mut origin = origin(&from);
        let mut made = [level(&from[0])];
        let accepts = |faces: &[MeshFace], origin: &Origin<'_>| encode(0.002, Some((Source::Level, faces, origin)), 7).is_some();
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

    /// A level comes back as it was made, its normals within a hundredth
    /// of a degree; a level drawn as uploaded comes back as such.
    #[test]
    fn a_level_comes_back_as_made() {
        let from = [source(12, false), source(10, true), MeshFace::default()];
        let made = [level(&from[0]), level(&from[1]), MeshFace::default()];
        let bytes = encode(0.002, Some((Source::High, &made, &origin(&from))), 7).expect("encoded");
        assert!(matches!(decode(&bytes, 0.002, 7), Some(Kept::Made(Source::High, _))));
        let faces = back(&bytes, 0.002, &from).expect("read");
        for (a, b) in faces.iter().zip(&made) {
            assert_eq!(a.positions, b.positions);
            assert_eq!(a.uvs, b.uvs);
            assert_eq!(a.indices, b.indices);
            assert_eq!(a.joints, b.joints);
            assert_eq!(a.weights, b.weights);
            assert_eq!(a.normalized_scale, b.normalized_scale);
            for (n, m) in a.normals.iter().zip(&b.normals) {
                assert!(within_a_hundredth_of_a_degree(*n, *m), "{n:?} {m:?}");
            }
        }
        let uploaded = encode(0.002, None, 7).expect("encoded");
        assert!(matches!(decode(&uploaded, 0.002, 7), Some(Kept::Uploaded)));
    }

    /// Normals in every direction survive their packing.
    #[test]
    fn normals_survive_their_packing() {
        for i in 0..200 {
            let z = 1.0 - 2.0 * (i as f32 + 0.5) / 200.0;
            let r = (1.0 - z * z).sqrt();
            let n = [r * (i as f32 * 2.4).cos(), r * (i as f32 * 2.4).sin(), z];
            let m = unpack_normal(pack_normal(n));
            assert!(within_a_hundredth_of_a_degree(n, m), "{n:?} {m:?}");
        }
        assert_eq!(pack_normal([0.0; 3]), [0, 0]);
        assert_eq!(pack_normal([f32::NAN; 3]), [0, 0]);
    }

    /// A level serves an error a little larger than its own, not a smaller
    /// one, nor one much larger; nor another simplifier's, nor another
    /// source.
    #[test]
    fn a_level_serves_only_its_error_simplifier_and_source() {
        let from = [source(12, false)];
        let bytes = encode(0.002, Some((Source::Level, &[level(&from[0])], &origin(&from))), 7).expect("encoded");
        assert!(back(&bytes, 0.0025, &from).is_some());
        assert!(decode(&bytes, 0.0019, 7).is_none());
        assert!(decode(&bytes, 0.004, 7).is_none());
        assert!(decode(&bytes, f32::NAN, 7).is_none());
        assert!(decode(&bytes, 0.002, 8).is_none());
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
        foreign.positions[1][0] += 0.5;
        assert!(encode(0.002, Some((Source::Level, &[foreign], &origin(&from))), 7).is_none());
        let bytes = encode(0.002, Some((Source::Level, &[level(&from[0])], &origin(&from))), 7).expect("encoded");
        for cut in 0..bytes.len() - 1 {
            assert!(back(&bytes[..cut], 0.002, &from).is_none(), "cut at {cut}");
        }
        assert!(decode(b"AULV", 0.002, 7).is_none());
    }
}
