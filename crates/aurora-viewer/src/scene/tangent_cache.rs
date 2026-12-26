//! The tangents of the mesh levels, kept with the vertices that they split at
//! seams and the order of the triangles: made at the first visit, read back at the
//! next ones. They take two thirds of the 241 ns that a triangle takes from the
//! bytes of its asset to the card, on a processor of 2012; in a level that is read
//! back it takes 95 in all (a Core i3-3240, 2026-12-24).
//!
//! One record has all the faces of a level, small ones too: once it is there, a
//! face of fifty triangles comes back twenty times faster than it is made. It
//! goes to the pack of the meshes (`mesh_pack.rs`), which writes it from a thread
//! of its own and has it in memory until then: nothing else keeps it here.
//!
//! The name of a record comes from all that its tangents are made of
//! (`face_key.rs`): the same geometry under other asset ids, or for several levels
//! of one mesh, is kept once, and a level that is generated again finds what was
//! kept of it. What comes back is, to the bit, what would be made. A record that
//! cannot be read, or not used, is made again.

mod face_key;
mod prepared;

use super::jobs::{mesh_order_name, order_mesh};
use super::mesh_pack;
use super::tangents::{self, Welded};
use aurora_assets::MeshFace;
use aurora_render::Vertex;
use aurora_texture_pack::{Lent, Pack};
use face_key::{Content, Secret};
use glam::Mat4;
use std::collections::VecDeque;
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

/// Goes up with any change of what is kept: how `prepared.rs` writes it, the
/// generator of the tangents, the vertices that it is given, the way a normal or a
/// tangent is packed, the order of the triangles. What was kept before then has
/// other names.
const FORMAT: u32 = 7;
/// A level of fewer corners is made in the time that it takes to read it: 230
/// triangles on the processor of 2012, from the disk. They have 4 % of the
/// triangles.
const CORNERS: usize = 3 * 256;
/// Without a pack, the last records stay in memory for the session.
const MEMORY: usize = 2 << 20;
const MEMORY_RECORDS: usize = 256;

pub(super) fn ordered(mut welded: Welded) -> Welded {
    order_mesh(&mut welded.indices, welded.vertices.len());
    welded
}

#[derive(Default)]
enum Keeper {
    #[default]
    Nothing,
    Session(Mutex<Recent>),
    Pack(Arc<Pack>),
}

impl Keeper {
    /// `mode`: `AURORA_TANGENT_CACHE`.
    fn new(mode: &str, pack: Option<Arc<Pack>>) -> Self {
        match (mode, pack) {
            ("off", _) | ("disk", None) => Keeper::Nothing,
            ("memory", _) | (_, None) => Keeper::Session(Mutex::default()),
            (_, Some(pack)) => Keeper::Pack(pack),
        }
    }
}

#[derive(Default)]
struct Recent {
    records: VecDeque<(u128, Arc<Vec<u8>>)>,
    bytes: usize,
}

impl Recent {
    fn find(&self, name: u128) -> Option<Arc<Vec<u8>>> {
        let record = self.records.iter().find(|(of, _)| *of == name);
        record.map(|(_, record)| record.clone())
    }

    fn keep(&mut self, name: u128, record: Vec<u8>) {
        if record.len() > MEMORY || self.find(name).is_some() {
            return;
        }
        self.bytes += record.len();
        self.records.push_back((name, Arc::new(record)));
        while self.bytes > MEMORY || self.records.len() > MEMORY_RECORDS {
            let Some((_, oldest)) = self.records.pop_front() else { break };
            self.bytes -= oldest.len();
        }
    }
}

#[derive(Default)]
pub(super) struct Store {
    pub(super) dir: PathBuf,
    keeper: Keeper,
    computed: AtomicU64,
    memory_hits: AtomicU64,
    disk_hits: AtomicU64,
}

impl Store {
    pub(super) fn new(dir: PathBuf, pack: Option<Arc<Pack>>) -> Self {
        let mode = std::env::var("AURORA_TANGENT_CACHE").unwrap_or_default();
        Self {
            dir,
            keeper: Keeper::new(&mode.to_ascii_lowercase(), pack),
            ..Self::default()
        }
    }

    /// Faces of the levels that are kept: made, taken back from memory, taken back
    /// from the pack.
    pub(super) fn stats(&self) -> (u64, u64, u64) {
        (
            self.computed.load(Relaxed),
            self.memory_hits.load(Relaxed),
            self.disk_hits.load(Relaxed),
        )
    }

    /// The bytes of a level, inflated, up to which its faces can be made one by one
    /// as they are read: a longer one may be kept, and its name takes them all.
    pub(super) fn one_by_one(&self) -> usize {
        match self.keeper {
            Keeper::Nothing => 128 << 10,
            _ => size_of::<u16>() * CORNERS,
        }
    }

    /// A level that is about to be made, with what is kept of it. None: it goes
    /// without the cache. On a worker: it reads the disk.
    pub(super) fn level(self: &Arc<Self>, faces: &[MeshFace], bind: Option<Mat4>) -> Option<Level> {
        // (two systems, or two kinds of processors, may round differently; and
        // `AURORA_MESH_ORDER` never finds the order of another choice)
        static SECRET: LazyLock<Secret> = LazyLock::new(|| {
            let (os, arch, order) = (std::env::consts::OS, std::env::consts::ARCH, mesh_order_name());
            Secret::new(crate::cache::key().seed(), &format!("tangents {FORMAT} {os} {arch} {order}"))
        });
        let corners: usize = faces.iter().map(|face| face.indices.len()).sum();
        if matches!(self.keeper, Keeper::Nothing) || corners < CORNERS {
            return None;
        }
        let contents = faces.iter().map(|face| Content {
            positions: &face.positions,
            normals: &face.normals,
            uvs: &face.uvs,
            indices: &face.indices,
            scale: face.normalized_scale.unwrap_or([1.0; 3]),
        });
        let name = SECRET.name(contents, bind.map(|m| m.to_cols_array()).as_ref())?;
        let record = match &self.keeper {
            Keeper::Nothing => None,
            Keeper::Session(recent) => {
                let recent = recent.lock().unwrap_or_else(|e| e.into_inner());
                recent.find(name).map(Record::Kept)
            }
            Keeper::Pack(pack) => mesh_pack::named(pack, name, |bytes| split(bytes, faces.len()).is_some()).map(Record::Lent),
        };
        Some(Level {
            store: self.clone(),
            name,
            record,
            made: faces.iter().map(|_| OnceLock::new()).collect(),
        })
    }

    #[cfg(test)]
    pub(super) fn memory() -> Self {
        Self {
            keeper: Keeper::Session(Mutex::default()),
            ..Self::default()
        }
    }
}

/// The bytes of a record. Those of the pack go back to it with this.
enum Record {
    Kept(Arc<Vec<u8>>),
    Lent(Lent),
}

impl Deref for Record {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match self {
            Record::Kept(bytes) => bytes,
            Record::Lent(bytes) => bytes,
        }
    }
}

/// A record: where the part of each face ends (u32, little endian) in what
/// follows, then the parts. An empty one is of a face without tangents.
fn together(parts: &[&[u8]]) -> Vec<u8> {
    let len: usize = parts.iter().map(|part| part.len()).sum();
    let mut record = Vec::with_capacity(4 * parts.len() + len);
    let mut end = 0;
    for part in parts {
        // (an asset is far too short for 4 GB of them)
        end += part.len() as u32;
        record.extend(end.to_le_bytes());
    }
    parts.iter().for_each(|part| record.extend_from_slice(part));
    record
}

/// The ends and the parts of a record of so many faces.
fn split(record: &[u8], faces: usize) -> Option<(&[[u8; 4]], &[u8])> {
    let (ends, parts) = record.split_at_checked(4 * faces)?;
    let ends = ends.as_chunks().0;
    let whole = ends.last().is_some_and(|&end| u32::from_le_bytes(end) as usize == parts.len());
    whole.then_some((ends, parts))
}

/// A level that is being made, face by face, by one worker or several.
pub(super) struct Level {
    store: Arc<Store>,
    name: u128,
    record: Option<Record>,
    /// What there is to keep of the faces that the record did not have.
    made: Box<[OnceLock<Vec<u8>>]>,
}

impl Level {
    fn part(&self, slot: usize) -> Option<&[u8]> {
        let (ends, parts) = split(self.record.as_deref()?, self.made.len())?;
        let end = |slot: usize| u32::from_le_bytes(ends[slot]) as usize;
        parts.get(slot.checked_sub(1).map_or(0, end)..end(slot))
    }

    /// The face number `slot` of the level with its tangents, its triangles in the
    /// order in which they are drawn. None: it has the vertices of the asset, each
    /// with its tangent if there is one, and its triangles are still to be sorted.
    pub(super) fn weld(&self, slot: usize, face: &MeshFace, vertices: &mut [Vertex], bind: Option<Mat4>) -> Option<Welded> {
        if let Some(part) = self.part(slot)
            && let Some(layout) = prepared::restore(part, vertices, &face.indices)
        {
            let hits = match self.store.keeper {
                Keeper::Pack(_) => &self.store.disk_hits,
                _ => &self.store.memory_hits,
            };
            hits.fetch_add(1, Relaxed);
            return layout.welded();
        }
        let mut layout = tangents::calculate(face, vertices, bind)?;
        self.store.computed.fetch_add(1, Relaxed);
        let _ = self.made[slot].set(prepared::keep(vertices, &face.indices, &mut layout));
        layout.welded()
    }

    /// All the faces are there: what was made of them is kept.
    pub(super) fn keep(self) {
        let made: Vec<&[u8]> = self.made.iter().map(|part| part.get().map_or(&[][..], |part| part)).collect();
        if made.iter().all(|part| part.is_empty()) {
            return;
        }
        match &self.store.keeper {
            // it had one of no use: that one leaves, and the next visit keeps another
            Keeper::Pack(pack) if self.record.is_some() => mesh_pack::forget_named(pack, self.name),
            Keeper::Pack(pack) => mesh_pack::keep_named(pack, self.name, together(&made)),
            Keeper::Session(recent) => {
                let mut recent = recent.lock().unwrap_or_else(|e| e.into_inner());
                recent.keep(self.name, together(&made));
            }
            Keeper::Nothing => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::jobs::{FaceData, serial_faces};
    use super::super::mesh_pack::Bench;
    use super::*;
    use aurora_render::SkinVertex;
    use glam::Vec3;
    use std::collections::HashSet;
    use std::time::Duration;

    type Made = (Vec<FaceData>, Vec3, Vec3);

    /// Separate panels of four triangles, two islands of the texture in each: one
    /// mirrors the other, and the edge between them splits.
    fn panels(count: usize) -> MeshFace {
        let mut f = MeshFace::default();
        for panel in 0..count {
            let base = f.positions.len() as u16;
            for x in 0..=2 {
                for y in 0..=1 {
                    f.positions.push([(3 * panel + x) as f32, y as f32, 0.0]);
                    f.normals.push([0., 0., 1.]);
                    f.uvs.push([(x % 2) as f32, y as f32]);
                    f.joints.push([x as u8, y as u8, 0, 0]);
                    f.weights.push([0.75, 0.25, 0., 0.]);
                }
            }
            f.indices.extend([0, 2, 3, 0, 3, 1, 2, 4, 5, 2, 5, 3].map(|i| base + i));
        }
        f
    }

    /// Hills of `w` by `h` squares of two triangles, the texture mirrored at the
    /// middle, in rows.
    fn hills(w: u16, h: u16) -> MeshFace {
        let mut f = MeshFace::default();
        for y in 0..=h {
            for x in 0..=w {
                let (u, v) = (f32::from(x) / f32::from(w), f32::from(y) / f32::from(h));
                f.positions.push([u, v, (7. * u).sin() * (5. * v).cos() / 9.]);
                let n = Vec3::new(-(7. * u).cos(), (5. * v).sin(), 3.).normalize();
                f.normals.push(n.to_array());
                f.uvs.push([(u - 0.5).abs(), v]);
                f.joints.push([1, 0, 2, 0]);
                f.weights.push([u, 1. - u, 0., 0.]);
                if x < w && y < h {
                    let (i, below) = (y * (w + 1) + x, w + 1);
                    f.indices.extend([i, i + 1, i + below, i + below, i + 1, i + below + 1]);
                }
            }
        }
        f
    }

    /// The triangles of a face, each `step` further than the one before.
    fn mixed(mut f: MeshFace, step: usize) -> MeshFace {
        let (triangles, _) = f.indices.as_chunks::<3>();
        f.indices = (0..triangles.len()).flat_map(|i| triangles[i * step % triangles.len()]).collect();
        f
    }

    /// Triangles around one vertex, each `step` places further than the one before.
    /// Their texture turns `turns` times around it.
    fn fan(count: usize, step: usize, turns: f32) -> MeshFace {
        let mut f = MeshFace::default();
        let mut push = |position, uv| {
            f.positions.push(position);
            f.normals.push([0., 0., 1.]);
            f.uvs.push(uv);
        };
        push([0.; 3], [0.; 2]);
        for i in 0..count {
            let around = i as f32 / count as f32 * std::f32::consts::TAU;
            push([around.cos(), around.sin(), 0.3], [(turns * around).cos(), (turns * around).sin()]);
        }
        f.indices = (0..count)
            .map(|i| i * step % count)
            .flat_map(|i| [0, i + 1, (i + 1) % count + 1].map(|i| i as u16))
            .collect();
        f
    }

    /// The same triangles, no vertex shared, the first of each last.
    fn apart(f: &MeshFace) -> MeshFace {
        let (triangles, _) = f.indices.as_chunks::<3>();
        let corners: Vec<_> = triangles.iter().flat_map(|&[a, b, c]| [b, c, a]).map(usize::from).collect();
        MeshFace {
            positions: corners.iter().map(|&i| f.positions[i]).collect(),
            normals: corners.iter().map(|&i| f.normals[i]).collect(),
            uvs: corners.iter().map(|&i| f.uvs[i]).collect(),
            indices: (0..triangles.len() as u16).flat_map(|i| [2, 0, 1].map(|k| 3 * i + k)).collect(),
            ..Default::default()
        }
    }

    /// What there is in each level, and how many of its faces keep the vertices of
    /// the asset.
    fn levels() -> Vec<(&'static str, usize, Vec<MeshFace>)> {
        let one = MeshFace {
            indices: vec![0, 2, 3],
            ..panels(1)
        };
        let mut twice = hills(11, 13);
        // (vertices that nothing uses before the others, and triangles that are
        // there twice)
        for all in [&mut twice.positions, &mut twice.normals] {
            all.splice(0..0, [[0.5; 3]; 4]);
        }
        twice.uvs.splice(0..0, [[0.; 2]; 4]);
        twice.joints.splice(0..0, [[0; 4]; 4]);
        twice.weights.splice(0..0, [[1., 0., 0., 0.]; 4]);
        twice.indices.iter_mut().for_each(|i| *i += 4);
        twice.indices.extend_from_within(30..90);
        let without = |f: MeshFace| MeshFace { uvs: vec![], ..f };
        // its corners at the middle are too many to compare with one another
        let crowded = fan(20_000, 1, 2.);
        let mut spare = crowded.clone();
        spare.positions.resize(65_000, [2.; 3]);
        spare.normals.resize(65_000, [0., 0., 1.]);
        spare.uvs.resize(65_000, [0.; 2]);
        vec![
            (
                "small faces beside a larger one",
                0,
                vec![panels(64), one.clone(), MeshFace::default(), panels(2), one],
            ),
            ("rows", 0, vec![hills(12, 12)]),
            ("in any order", 0, vec![mixed(hills(40, 9), 101), mixed(panels(20), 7), twice]),
            (
                "one without tangents",
                2,
                vec![without(hills(9, 9)), hills(10, 10), without(panels(3))],
            ),
            ("more vertices than an index can name", 1, vec![panels(3), panels(8193)]),
            ("given up by the solvers", 3, vec![apart(&crowded), hills(3, 3), spare, crowded]),
            ("too many triangles at a vertex to sort", 0, vec![fan(5000, 1009, 1.)]),
            // (more triangles than 16 bits can number)
            ("large and in any order", 0, vec![mixed(hills(254, 250), 1009)]),
        ]
    }

    fn same(a: &Made, b: &Made) -> bool {
        let vertex = |v: &Vertex| (v.pos.map(f32::to_bits), v.normal, v.uv.map(f32::to_bits));
        let skin = |s: &SkinVertex| (s.joints, s.weights);
        let bounds = |made: &Made| [made.1, made.2].map(|v| v.to_array().map(f32::to_bits));
        let mut faces = a.0.iter().zip(&b.0);
        let same = faces.all(|faces| match faces {
            (None, None) => true,
            (Some(a), Some(b)) => {
                a.indices == b.indices
                    && a.vertices.iter().map(vertex).eq(b.vertices.iter().map(vertex))
                    && a.skin.is_some() == b.skin.is_some()
                    && a.skin.iter().flatten().map(skin).eq(b.skin.iter().flatten().map(skin))
            }
            _ => false,
        });
        same && a.0.len() == b.0.len() && bounds(a) == bounds(b)
    }

    fn on(pack: &Arc<Pack>) -> Arc<Store> {
        Arc::new(Store {
            keeper: Keeper::Pack(pack.clone()),
            ..Store::default()
        })
    }

    fn name(faces: &[MeshFace], bind: Option<Mat4>) -> Option<u128> {
        Arc::new(Store::memory()).level(faces, bind).map(|level| level.name)
    }

    /// The records of a pack, once it wrote all that it was given.
    fn written(bench: &Bench) -> usize {
        let pack = bench.pack();
        assert!(pack.flush(Duration::from_secs(60)));
        pack.stats().textures
    }

    /// The first time and the next ones, from memory and from the disk, with and
    /// without a skeleton.
    #[test]
    fn a_level_that_comes_back_is_the_one_that_would_be_made() {
        let bench = Bench::new();
        let mirror = Mat4::from_scale(Vec3::new(1.5, -1., 0.25));
        for (what, whole, faces) in levels() {
            let with_tangents = faces.iter().filter(|f| !f.uvs.is_empty()).count() as u64;
            for (bind, joints) in [(None, None), (Some(mirror), Some(&[4u8, 9, 2][..]))] {
                let made = |store| serial_faces(&faces, bind, joints, store);
                let right = made(None);
                let as_they_were = right.0.iter().zip(&faces).filter(|(made, face)| {
                    let uvs = face.uvs.iter().copied().chain(std::iter::repeat([0.; 2]));
                    let made = made.iter().flat_map(|made| &made.vertices);
                    made.clone().count() == face.positions.len() && made.zip(uvs).all(|(v, uv)| v.uv == uv) && !face.positions.is_empty()
                });
                assert_eq!(as_they_were.count(), whole, "{what}");
                let memory = Arc::new(Store::memory());
                let first = on(&bench.pack());
                for store in [&memory, &memory, &first, &first] {
                    assert!(same(&made(Some(store)), &right), "{what}");
                }
                assert_eq!(memory.stats(), (with_tangents, with_tangents, 0), "{what}");
                assert_eq!(first.stats(), (with_tangents, 0, with_tangents), "{what}");
                written(&bench);
                let later = on(&bench.pack());
                assert!(same(&made(Some(&later)), &right), "{what}");
                assert_eq!(later.stats(), (0, 0, with_tangents), "{what}");
            }
        }
        assert_eq!(written(&bench), 2 * levels().len());
    }

    #[test]
    fn the_name_of_a_level_has_all_that_its_tangents_are_made_of_and_nothing_else() {
        let faces = [panels(64), panels(1)];
        let mut worn = faces.clone();
        worn[1].weights.fill([1., 0., 0., 0.]);
        worn[0].joints.clear();
        worn[0].normalized_scale = Some([1.; 3]);
        assert_eq!(name(&worn, None), name(&faces, None));
        let mut names = HashSet::from([name(&faces, None)]);
        names.extend([Mat4::IDENTITY, Mat4::from_scale(Vec3::new(-1., 2., 3.))].map(|bind| name(&faces, Some(bind))));
        for face in 0..2 {
            for change in 0..5 {
                let mut other = faces.clone();
                let f = &mut other[face];
                match change {
                    0 => f.positions[2][1] += 1.,
                    1 => f.normals[1][0] = 0.00001,
                    2 => f.uvs[1][0] = -1.,
                    3 => f.indices.swap(0, 1),
                    _ => f.normalized_scale = Some([2., 1., 1.]),
                }
                names.insert(name(&other, None));
            }
        }
        assert!(names.len() == 13 && !names.contains(&None));
    }

    #[test]
    fn what_is_too_small_or_not_finite_goes_without_the_cache() {
        assert!(name(&[panels(32), panels(31)], None).is_none());
        assert!(name(&[panels(32), panels(32)], None).is_some());
        // (no level of so many bytes has the corners of one that is kept)
        assert_eq!(Store::memory().one_by_one(), 2 * 3 * 256);
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut faces = [panels(2), panels(64)];
            assert!(name(&faces, Some(Mat4::from_scale(Vec3::splat(bad)))).is_none());
            faces[1].uvs[63][1] = bad;
            assert!(name(&faces, None).is_none());
            let store = Arc::new(Store::memory());
            serial_faces(&faces, None, None, Some(&store));
            assert_eq!(store.stats(), (0, 0, 0));
        }
        let nothing = Arc::new(Store::default());
        assert!(nothing.level(&[panels(64)], None).is_none());
        assert_eq!(nothing.one_by_one(), 128 << 10);
    }

    #[test]
    fn the_variable_says_where_they_are_kept() {
        let bench = Bench::new();
        let of = |mode, there: bool| match Keeper::new(mode, there.then(|| bench.pack())) {
            Keeper::Nothing => 0,
            Keeper::Session(_) => 1,
            Keeper::Pack(_) => 2,
        };
        assert_eq!(["", "off", "memory", "disk"].map(|mode| of(mode, true)), [2, 0, 1, 2]);
        assert_eq!(["", "off", "memory", "disk"].map(|mode| of(mode, false)), [1, 0, 1, 0]);
    }

    /// The seal of the pack tells what the disk damaged; this is of one that would
    /// be written wrong.
    #[test]
    fn a_record_of_no_use_is_made_again_and_leaves_its_place() {
        let bench = Bench::new();
        let pack = bench.pack();
        let faces = [panels(80), hills(5, 5)];
        let build = || {
            let store = on(&pack);
            let made = serial_faces(&faces, None, None, Some(&store));
            (made, store.stats())
        };
        let right = serial_faces(&faces, None, None, None);
        let name = name(&faces, None).unwrap();
        let kept = || mesh_pack::named(&pack, name, |_| true).map(|bytes| bytes.to_vec());
        assert!(same(&build().0, &right));
        let good = kept().unwrap();
        let end = u32::from_le_bytes(*good.first_chunk().unwrap()) as usize;
        let harm = |at: usize, by: &[u8]| {
            let mut bytes = good.clone();
            bytes[at..at + by.len()].copy_from_slice(by);
            bytes
        };
        // (record, faces that are taken back from it)
        let harmed = [
            (vec![], 0),
            (vec![0; 7], 0),
            (good[..good.len() - 1].to_vec(), 0),
            ([&good[..], &[0]].concat(), 0),
            // the end of the first part: before its time, then after all of them
            (harm(0, &(end as u32 - 1).to_le_bytes()), 0),
            (harm(0, &u32::MAX.to_le_bytes()), 0),
            // the number of vertices of the first part, and the kind of the second
            (harm(8 + 1, &[0]), 1),
            (harm(8 + end, &[1]), 1),
        ];
        for (n, (bytes, back)) in harmed.into_iter().enumerate() {
            mesh_pack::forget_named(&pack, name);
            mesh_pack::keep_named(&pack, name, bytes);
            let (made, stats) = build();
            assert!(same(&made, &right), "{n}");
            assert_eq!(stats, (2 - back, 0, back), "{n}");
            assert!(same(&build().0, &right), "{n}");
            assert_eq!(kept().as_ref(), Some(&good), "{n}");
            assert_eq!(build().1, (0, 0, 2), "{n}");
        }
    }

    #[test]
    fn a_level_made_by_several_at_once_is_kept_once_and_one_not_finished_never() {
        let bench = Bench::new();
        let store = on(&bench.pack());
        let faces = [hills(20, 20), panels(5)];
        let level = store.level(&faces, None).unwrap();
        let mut vertices = vec![Vertex::default(); faces[1].positions.len()];
        assert!(level.weld(1, &faces[1], &mut vertices, None).is_some());
        drop(level);
        assert_eq!(written(&bench), 0);
        let right = serial_faces(&faces, None, None, None);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| assert!(same(&serial_faces(&faces, None, None, Some(&store)), &right)));
            }
        });
        assert_eq!(written(&bench), 1);
        let (computed, _, found) = store.stats();
        assert_eq!(computed + found, 1 + 4 * 2);
    }

    #[test]
    fn a_full_queue_costs_only_the_next_visit() {
        let bench = Bench::stuck();
        let store = on(&bench.pack());
        let faces = [panels(64)];
        let right = serial_faces(&faces, None, None, None);
        for _ in 0..2 {
            assert!(same(&serial_faces(&faces, None, None, Some(&store)), &right));
        }
        assert_eq!(store.stats(), (2, 0, 0));
    }

    #[test]
    fn a_session_without_a_pack_keeps_the_last_ones_within_its_bytes() {
        let mut recent = Recent::default();
        recent.keep(9, vec![9; 3]);
        recent.keep(0, vec![0; MEMORY + 1]);
        assert_eq!((recent.records.len(), recent.bytes), (1, 3));
        for name in 1..=4 {
            recent.keep(name, vec![name as u8; MEMORY / 3]);
        }
        recent.keep(4, vec![0; 5]);
        assert_eq!((recent.records.len(), recent.bytes), (3, 3 * (MEMORY / 3)));
        assert!(recent.find(1).is_none());
        assert_eq!(recent.find(4).unwrap()[0], 4);
        for name in 0..2 * MEMORY_RECORDS as u128 {
            recent.keep(100 + name, vec![0; 8]);
        }
        assert_eq!((recent.records.len(), recent.bytes), (MEMORY_RECORDS, 8 * MEMORY_RECORDS));
        assert!(recent.find(99 + 2 * MEMORY_RECORDS as u128).is_some());
    }

    /// A sheet of the kind that most meshes are: a byte for the tangent of a vertex,
    /// one or so for a triangle, and little for a seam from top to bottom.
    #[test]
    fn a_level_takes_little_room() {
        let bench = Bench::new();
        let faces = [hills(100, 100)];
        serial_faces(&faces, None, None, Some(&on(&bench.pack())));
        let record = mesh_pack::named(&bench.pack(), name(&faces, None).unwrap(), |_| true).unwrap();
        assert!(record.len() < 2 * 20_000, "{} bytes", record.len());
    }

    #[test]
    fn a_generated_level_finds_what_was_kept_when_it_was_made() {
        use crate::scene::level_cache::{self, Origin, Source};
        let dir = std::env::temp_dir().join(format!("aurora-generated-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("mesh")).unwrap();
        let path = dir.join("mesh").join("test.lv31");
        let src = MeshFace {
            joints: vec![],
            weights: vec![],
            ..mixed(hills(30, 30), 7)
        };
        // (its vertices in the order in which the triangles use them)
        let mut numbers = Vec::new();
        let mut numbering = vec![None; src.positions.len()];
        let number = |&i: &u16| {
            *numbering[usize::from(i)].get_or_insert_with(|| {
                numbers.push(u32::from(i));
                (numbers.len() - 1) as u16
            })
        };
        let indices = src.indices.iter().map(number).collect();
        let faces = [MeshFace {
            positions: numbers.iter().map(|&i| src.positions[i as usize]).collect(),
            normals: vec![[0.00012345, 0.00006789, 1.0]; numbers.len()],
            uvs: numbers.iter().map(|&i| src.uvs[i as usize]).collect(),
            indices,
            ..Default::default()
        }];
        let from = [src];
        let origin = Origin {
            faces: std::borrow::Cow::Borrowed(&from),
            vertices: vec![numbers],
        };
        let made = (Source::Level, &faces[..], &origin);
        assert!(level_cache::save(None, &path, 0.001, Some(made), None));
        let bench = Bench::new();
        let store = on(&bench.pack());
        let first = serial_faces(&faces, None, None, Some(&store));
        assert_eq!(store.stats(), (1, 0, 0));
        let again = level_cache::load(&path).unwrap().faces(Some(&from)).unwrap();
        assert!(same(&serial_faces(&again, None, None, Some(&store)), &first));
        assert_eq!(store.stats(), (1, 0, 1));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
