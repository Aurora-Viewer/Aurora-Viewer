//! Reuse tangents, seam splits and GPU triangle order. Positions,
//! texture coordinates and skin weights come from the current job.
//! The original corner format remains the fallback when a compact
//! representation would take more bytes.

mod prepared;

use super::jobs::order_mesh;
use super::tangents::{self, Layout, Welded};
use crate::cache;
use aurora_assets::MeshFace;
use aurora_render::Vertex;
use glam::Mat4;
use image::EncodableLayout;
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, Weak};

// Bump for changes to the indexed frame generator, input transforms,
// normal quantization or pack_tangent.
const FORMAT: &[u8; 5] = b"AUTG\x06";
// Overflows use one code per source vertex. No split map is needed.
const ORIGINAL: &[u8; 5] = b"AUTG\x05";
const MAX_VERTICES: usize = u16::MAX as usize + 1;
const HEADER: usize = FORMAT.len() + 32;
const MIN_CORNERS: usize = 3 * 128;
const DISK_CORNERS: usize = 3 * 4096;
const MAX_CORNERS: usize = 4 << 20;
const MEMORY_BYTES: usize = 2 << 20;
const MEMORY_FACES: usize = 256;

// Share the byte budget across workers and sessions, including in-progress
// reads and encodes. Publication uses the same sealed store as textures.
static WRITER: LazyLock<Option<cache::Writer>> = LazyLock::new(|| cache::Writer::start("aurora-tangents", 16 << 20));

// The disk buffer lives until all overlapping users have taken their
// codes. One writer reservation covers the shared buffer.
struct Pending {
    codes: OnceLock<Option<Vec<u8>>>,
    charge: cache::Reservation,
}

impl Pending {
    fn publish(self: Arc<Self>, writer: &cache::Writer, path: PathBuf) {
        if let Some(last) = Arc::into_inner(self)
            && let Some(Some(bytes)) = last.codes.into_inner()
        {
            writer.write_reserved(path, bytes, last.charge);
        }
    }
}

type Key = [u8; 32];
type Slot = Arc<OnceLock<Option<CachedFace>>>;
type Entry = (Key, usize, Slot);

// Leave room for all deque entries, OnceLocks and Arc counters. As for
// other byte budgets this excludes the allocator's own bookkeeping.
const MEMORY_DATA: usize = MEMORY_BYTES
    - size_of::<Store>()
    - MEMORY_FACES * (size_of::<Entry>() + size_of::<OnceLock<Option<CachedFace>>>() + 2 * size_of::<usize>());

pub(super) fn ordered(mut welded: Welded) -> Welded {
    order_mesh(&mut welded.indices, welded.vertices.len());
    welded
}

enum CachedFace {
    // At most one welded vertex per original corner. Separate boxed
    // slices avoid padding between the source index and tangent byte.
    Welded {
        indices: Box<[u16]>,
        sources: Box<[u16]>,
        tangents: Box<[i8]>,
    },
    // Large faces in forced memory mode still cost one byte per corner.
    Corners(Box<[u8]>),
    Original(Box<[u8]>),
}

impl CachedFace {
    fn charge(n: usize) -> usize {
        if n < DISK_CORNERS { 5 * n } else { n }
    }

    fn capture(welded: &mut Welded) -> Self {
        // The triangle order switch is process-wide and immutable. The
        // per-corner format, including on disk, always uses asset order.
        let corners = (welded.indices.len() >= DISK_CORNERS).then(|| packed(welded).collect());
        order_mesh(&mut welded.indices, welded.vertices.len());
        if let Some(codes) = corners {
            return Self::Corners(codes);
        }
        Self::from_ordered(welded)
    }

    fn from_ordered(welded: &Welded) -> Self {
        Self::Welded {
            indices: welded.indices.as_slice().into(),
            sources: welded.sources.as_slice().into(),
            tangents: welded.vertices.iter().map(|v| v.normal[3]).collect(),
        }
    }

    fn from_original(vertices: &[Vertex]) -> Self {
        Self::Original(vertices.iter().map(|v| v.normal[3] as u8).collect())
    }

    fn replay(&self, vertices: &mut [Vertex], original: &[u16]) -> Option<Layout> {
        match self {
            Self::Corners(codes) => tangents::weld_packed(vertices, original, codes).map(ordered).map(Layout::Indexed),
            Self::Original(codes) => apply_original(vertices, codes),
            Self::Welded {
                indices,
                sources,
                tangents,
            } => {
                let vertices = sources
                    .iter()
                    .zip(tangents)
                    .map(|(&source, &code)| {
                        let mut v = vertices[usize::from(source)];
                        v.normal[3] = code;
                        v
                    })
                    .collect();
                Some(Layout::Indexed(Welded {
                    vertices,
                    indices: indices.to_vec(),
                    sources: sources.to_vec(),
                }))
            }
        }
    }
}

#[derive(Default)]
struct Recent {
    entries: VecDeque<Entry>,
    bytes: usize,
}

impl Recent {
    fn find(&self, key: &Key) -> Option<Slot> {
        self.entries.iter().find(|(k, _, _)| k == key).map(|(_, _, slot)| slot.clone())
    }

    // Disk-backed faces can use spare space. Put them first in line
    // for eviction and never evict a smaller face to make room.
    fn spare(&mut self, key: Key, count: usize) -> Option<Slot> {
        self.reclaim(count);
        if self.entries.len() >= MEMORY_FACES || self.bytes + count > MEMORY_DATA || self.find(&key).is_some() {
            return None;
        }
        let slot = Arc::new(OnceLock::new());
        self.entries.push_front((key, count, slot.clone()));
        self.bytes += count;
        Some(slot)
    }

    // A pending face reserves one vertex per corner. Under pressure
    // charge finished entries only for their immutable slices.
    fn reclaim(&mut self, count: usize) {
        if self.bytes + count > MEMORY_DATA {
            for (_, size, slot) in &mut self.entries {
                if let Some(Some(CachedFace::Welded {
                    indices,
                    sources,
                    tangents,
                })) = slot.get()
                {
                    let actual = 2 * (indices.len() + sources.len()) + tangents.len();
                    self.bytes -= *size - actual;
                    *size = actual;
                }
            }
        }
    }

    fn slot(&mut self, key: Key, count: usize) -> Option<Slot> {
        if let Some(slot) = self.find(&key) {
            return Some(slot);
        }
        self.reclaim(count);
        // Workers hold a strong reference during generation and replay.
        // Never reuse their reservation until they have dropped the slot.
        while self.entries.len() >= MEMORY_FACES || self.bytes + count > MEMORY_DATA {
            let free = self.entries.iter().position(|(_, _, slot)| Arc::strong_count(slot) == 1)?;
            let (_, size, _) = self.entries.remove(free)?;
            self.bytes -= size;
        }
        let slot = Arc::new(OnceLock::new());
        self.entries.push_back((key, count, slot.clone()));
        self.bytes += count;
        Some(slot)
    }
}

#[derive(Default)]
pub(super) struct Store {
    pub(super) dir: PathBuf,
    memory: bool,
    disk: bool,
    recent: Mutex<Recent>,
    pending: Mutex<Vec<(Key, Weak<Pending>)>>,
    computed: AtomicU64,
    memory_hits: AtomicU64,
    disk_hits: AtomicU64,
}

impl Store {
    pub(super) fn new(dir: PathBuf) -> Self {
        let mode = std::env::var("AURORA_TANGENT_CACHE").unwrap_or_default().to_ascii_lowercase();
        Self {
            memory: !matches!(mode.as_str(), "off" | "disk"),
            disk: !dir.as_os_str().is_empty() && !matches!(mode.as_str(), "off" | "memory"),
            dir,
            ..Self::default()
        }
    }

    /// Eligible faces computed, replayed from memory and replayed from disk.
    pub(super) fn stats(&self) -> (u64, u64, u64) {
        (
            self.computed.load(Relaxed),
            self.memory_hits.load(Relaxed),
            self.disk_hits.load(Relaxed),
        )
    }

    pub(super) fn weld(&self, face: &MeshFace, vertices: &mut [Vertex], bind: Option<Mat4>) -> Option<Welded> {
        let n = face.indices.len();
        let disk = self.disk && n >= DISK_CORNERS;
        let memory = self.memory && !disk && n <= MEMORY_DATA;
        if !(MIN_CORNERS..=MAX_CORNERS).contains(&n)
            || !(memory || disk)
            || vertices.len() != face.positions.len()
            || vertices.len() > MAX_VERTICES
            || !cacheable(face, bind)
        {
            return tangents::generate(face, vertices, bind).map(ordered);
        }
        let compute = |v: &mut [Vertex]| {
            self.computed.fetch_add(1, Relaxed);
            tangents::calculate(face, v, bind)
        };
        if memory {
            let key = fingerprint(face, bind);
            let slot = self
                .recent
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .slot(key, CachedFace::charge(n));
            let Some(slot) = slot else {
                return compute(vertices).and_then(Layout::welded).map(ordered);
            };
            // Only a leaf CPU calculation can hold this slot. No nested
            // jobs, disk, staging or GPU work while another worker waits.
            let mut first = None;
            let cached = slot.get_or_init(|| {
                first = Some(compute(vertices));
                Some(match first.as_mut()?.as_mut()? {
                    Layout::Indexed(welded) => CachedFace::capture(welded),
                    Layout::Original => CachedFace::from_original(vertices),
                })
            });
            if let Some(result) = first {
                return result.and_then(Layout::welded);
            }
            if let Some(cached) = cached
                && let Some(layout) = cached.replay(vertices, &face.indices)
            {
                self.memory_hits.fetch_add(1, Relaxed);
                return layout.welded();
            }
            return compute(vertices).and_then(Layout::welded).map(ordered);
        }
        let key = fingerprint(face, bind);
        // Keep at most a quarter of the session budget per disk-backed
        // face. No lock covers the disk access, ordering or slice copies.
        if self.memory {
            let slot = self.recent.lock().unwrap_or_else(|e| e.into_inner()).find(&key);
            if let Some(Some(saved)) = slot.as_ref().and_then(|s| s.get())
                && let Some(layout) = saved.replay(vertices, &face.indices)
            {
                self.memory_hits.fetch_add(1, Relaxed);
                return layout.welded();
            }
        }
        // (a code for each corner, or for each vertex of the original order)
        let size = HEADER + n.max(vertices.len());
        let Some((writer, charge)) = WRITER.as_ref().and_then(|w| w.reserve(size).map(|charge| (w, charge))) else {
            return compute(vertices).and_then(Layout::welded).map(ordered);
        };
        let finish = |layout: Layout, vertices: &[Vertex]| {
            let count = match &layout {
                Layout::Indexed(w) => 2 * w.indices.len() + 3 * w.sources.len(),
                Layout::Original => vertices.len(),
            };
            if self.memory && count <= MEMORY_DATA / 4 {
                let slot = self.recent.lock().unwrap_or_else(|e| e.into_inner()).spare(key, count);
                if let Some(slot) = slot {
                    let saved = match &layout {
                        Layout::Indexed(w) => CachedFace::from_ordered(w),
                        Layout::Original => CachedFace::from_original(vertices),
                    };
                    let _ = slot.set(Some(saved));
                }
            }
            layout.welded()
        };
        let path = file_path(&self.dir, &key);
        if let Some(record) = read(&path, &key, n, vertices.len()) {
            let codes = &record[HEADER..];
            // Migrate on the first hit when we can save room and future
            // sorts. The existing corner codes replace tangent generation.
            if record.starts_with(FORMAT) && n <= prepared::MAX_CORNERS && super::jobs::legacy_triangle_order() {
                if let Some(mut welded) = tangents::weld_packed(vertices, &face.indices, codes) {
                    let bytes = capture(face, &key, &mut welded);
                    if bytes.len() < HEADER + n {
                        writer.write_reserved(path, bytes, charge);
                    }
                    self.disk_hits.fetch_add(1, Relaxed);
                    return finish(Layout::Indexed(welded), vertices);
                }
            } else if let Some(layout) = restore(face, vertices, &record) {
                self.disk_hits.fetch_add(1, Relaxed);
                return finish(layout, vertices);
            }
        }
        // Share concurrent misses only after disk I/O. Only a leaf CPU
        // calculation can hold this slot while another worker waits.
        let slot = self.missing(key, charge);
        let mut first = None;
        let bytes = slot.codes.get_or_init(|| {
            first = Some(compute(vertices));
            Some(match first.as_mut()?.as_mut()? {
                Layout::Indexed(welded) => capture(face, &key, welded),
                Layout::Original => {
                    let mut record = Vec::with_capacity(HEADER + vertices.len());
                    record.extend_from_slice(ORIGINAL);
                    record.extend_from_slice(&key);
                    record.extend(vertices.iter().map(|v| v.normal[3] as u8));
                    record
                }
            })
        });
        let result = if let Some(result) = first {
            result
        } else if let Some(bytes) = bytes
            && let Some(layout) = restore(face, vertices, bytes)
        {
            self.memory_hits.fetch_add(1, Relaxed);
            Some(layout)
        } else {
            compute(vertices).map(|layout| match layout {
                Layout::Indexed(w) => Layout::Indexed(ordered(w)),
                Layout::Original => Layout::Original,
            })
        };
        slot.publish(writer, path);
        result.and_then(|layout| finish(layout, vertices))
    }

    fn missing(&self, key: Key, charge: cache::Reservation) -> Arc<Pending> {
        let start = || {
            Arc::new(Pending {
                codes: OnceLock::new(),
                charge,
            })
        };
        if !self.memory {
            return start();
        }
        let mut entries = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        entries.retain(|(_, slot)| slot.strong_count() > 0);
        if let Some(slot) = entries.iter().find(|(k, _)| k == &key).and_then(|(_, slot)| slot.upgrade()) {
            return slot;
        }
        let slot = start();
        entries.push((key, Arc::downgrade(&slot)));
        slot
    }

    #[cfg(test)]
    pub(super) fn memory() -> Self {
        Self {
            memory: true,
            ..Self::default()
        }
    }

    #[cfg(test)]
    pub(super) fn disk(dir: PathBuf) -> Self {
        Self {
            disk: !dir.as_os_str().is_empty(),
            dir,
            ..Self::default()
        }
    }
}

fn cacheable(face: &MeshFace, bind: Option<Mat4>) -> bool {
    let count = face.positions.len();
    // Reduce each contiguous stream without branching per coordinate.
    // A bitwise AND lets the compiler check several floats at a time.
    let finite = |values: &[f32]| values.iter().fold(true, |good, v| good & v.is_finite());
    face.normals.len() == count
        && face.uvs.len() == count
        && face.indices.len().is_multiple_of(3)
        && bind.is_none_or(|m| m.is_finite())
        && face.normalized_scale.is_none_or(|s| s.iter().all(|v| v.is_finite() && *v > 0.0))
        && face.indices.iter().copied().max().is_some_and(|i| usize::from(i) < count)
        && finite(face.positions.as_flattened())
        && finite(face.normals.as_flattened())
        && finite(face.uvs.as_flattened())
}

// Hash the exact decoded inputs, including the normals of generated
// levels. Skin weights are applied later. Both encodings share the key.
fn fingerprint(face: &MeshFace, bind: Option<Mat4>) -> Key {
    let mut hash = Sha256::new();
    hash.update(FORMAT);
    // Platform math (in particular atan2) can round at a code boundary.
    hash.update(std::env::consts::OS);
    hash.update([0]);
    hash.update(std::env::consts::ARCH);
    hash.update([0]);
    hash.update((face.positions.len() as u64).to_le_bytes());
    hash.update((face.indices.len() as u64).to_le_bytes());
    // EncodableLayout exposes the native f32 and u16 slices without a
    // temporary conversion buffer. Keep different byte orders disjoint.
    hash.update([u8::from(bind.is_some()), u8::from(cfg!(target_endian = "big"))]);
    if let Some(m) = bind {
        hash.update(m.to_cols_array().as_bytes());
    }
    hash.update(face.normalized_scale.unwrap_or([1.0; 3]).as_bytes());
    hash.update(face.positions.as_flattened().as_bytes());
    hash.update(face.normals.as_flattened().as_bytes());
    hash.update(face.uvs.as_flattened().as_bytes());
    hash.update(face.indices.as_bytes());
    hash.finalize().into()
}

// Capture before the triangle order changes.
fn packed(welded: &Welded) -> impl Iterator<Item = u8> + '_ {
    welded.indices.iter().map(|&i| welded.vertices[i as usize].normal[3] as u8)
}

fn file_path(dir: &Path, key: &Key) -> PathBuf {
    let id = uuid::Uuid::from_bytes(*key.first_chunk().expect("SHA-256 has 32 bytes"));
    cache::path(dir, "mesh", &id, "tg")
}

/// Capture against the original triangle order, then leave the result
/// sorted for this draw. Baseline and adaptive sorting give the same order,
/// or the adaptive one leaves the face as it is: a record that the other
/// made then replays the sorted order.
/// The optional asset-order comparison can ignore a saved permutation.
fn capture(face: &MeshFace, key: &Key, welded: &mut Welded) -> Vec<u8> {
    let corners = face.indices.len();
    let raw = |w: &Welded| {
        let mut bytes = Vec::with_capacity(HEADER + corners);
        bytes.extend_from_slice(FORMAT);
        bytes.extend_from_slice(key);
        bytes.extend(packed(w));
        bytes
    };
    if corners > prepared::MAX_CORNERS || !super::jobs::legacy_triangle_order() {
        let bytes = raw(welded);
        order_mesh(&mut welded.indices, welded.vertices.len());
        return bytes;
    }
    let (sorted, sources) = super::jobs::order_mesh_for_cache(&welded.indices, welded.vertices.len());
    let bytes = prepared::encode(key, face.positions.len(), &face.indices, welded, &sorted, sources).unwrap_or_else(|| raw(welded));
    welded.indices = sorted;
    bytes
}

fn apply_original(vertices: &mut [Vertex], codes: &[u8]) -> Option<Layout> {
    if vertices.len() != codes.len() {
        return None;
    }
    for (v, &code) in vertices.iter_mut().zip(codes) {
        v.normal[3] = code as i8;
    }
    Some(Layout::Original)
}

fn restore(face: &MeshFace, vertices: &mut [Vertex], record: &[u8]) -> Option<Layout> {
    let codes = record.get(HEADER..)?;
    if record.starts_with(ORIGINAL) {
        return apply_original(vertices, codes);
    }
    let welded = if record.starts_with(FORMAT) {
        tangents::weld_packed(vertices, &face.indices, codes).map(ordered)?
    } else {
        prepared::restore(vertices, &face.indices, codes, super::jobs::legacy_triangle_order())?
    };
    Some(Layout::Indexed(welded))
}

/// The record of a face of `count` corners and `vertices` vertices.
fn read(path: &Path, key: &Key, count: usize, vertices: usize) -> Option<Vec<u8>> {
    let mut reader = cache::reader(path).ok()?;
    let len = usize::try_from(reader.len()).ok()?.checked_sub(HEADER)?;
    if len == 0 || len > count.max(vertices) {
        return None;
    }
    let mut header = [0; HEADER];
    reader.read_exact(&mut header).ok()?;
    if header[FORMAT.len()..] != key[..] {
        return None;
    }
    // A compact record is strictly shorter than a corner stream.
    // The tags keep truncated records from masquerading as other layouts.
    let original = header.starts_with(ORIGINAL);
    let valid = if original {
        len == vertices
    } else if len == count {
        header.starts_with(FORMAT)
    } else {
        len < count && header.starts_with(prepared::TAG)
    };
    if !valid {
        return None;
    }
    let mut bytes = vec![0; HEADER + len];
    bytes[..HEADER].copy_from_slice(&header);
    reader.read_exact(&mut bytes[HEADER..]).ok()?;
    crate::disk_io::read(crate::disk_io::Origin::Meshes, bytes.len());
    // The compact reader validates its own tangent section.
    if (len == count || original) && bytes[HEADER..].contains(&128) {
        return None;
    }
    cache::touch_reader(reader);
    Some(bytes)
}

#[cfg(test)]
pub(super) fn flush() {
    WRITER.as_ref().expect("cache writer").wait_for_writes().expect("cache barrier");
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;

    // Separate panels. Each shares an edge between two mirrored UV islands.
    fn panels(count: usize) -> MeshFace {
        let mut f = MeshFace::default();
        for panel in 0..count {
            let base = f.positions.len() as u16;
            for x in 0..=2 {
                for y in 0..=1 {
                    f.positions.push([(3 * panel + x) as f32, y as f32, 0.0]);
                    f.normals.push([0., 0., 1.]);
                    f.uvs.push([(x % 2) as f32, y as f32]);
                }
            }
            f.indices.extend([0, 2, 3, 0, 3, 1, 2, 4, 5, 2, 5, 3].map(|i| base + i));
        }
        f
    }

    fn prepare(f: &MeshFace, store: &Store) -> Welded {
        let mut v: Vec<_> = (0..f.positions.len())
            .map(|i| Vertex::new(f.positions[i], f.normals[i], f.uvs[i]))
            .collect();
        store.weld(f, &mut v, None).expect("welded")
    }

    fn same(a: &Welded, b: &Welded) {
        assert_eq!(a.indices, b.indices);
        assert_eq!(a.sources, b.sources);
        assert!(packed(a).eq(packed(b)));
    }

    #[test]
    fn concurrent_replay_uses_one_calculation_and_preserves_mirrored_splits() {
        let f = panels(MIN_CORNERS / 12);
        let reference = prepare(&f, &Store::default());
        assert_eq!(reference.vertices.len(), 8 * MIN_CORNERS / 12);
        let store = Store::memory();
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| same(&reference, &prepare(&f, &store)));
            }
        });
        assert_eq!(store.stats(), (1, 3, 0));
        let mut recent = Recent::default();
        let held = recent.slot([0; 32], MEMORY_DATA).unwrap();
        assert!(recent.slot([1; 32], MIN_CORNERS).is_none());
        assert_eq!(recent.bytes, MEMORY_DATA);
        drop(held);
        for i in 1..=MEMORY_FACES + 1 {
            recent.slot(Sha256::digest(i.to_le_bytes()).into(), MIN_CORNERS).unwrap();
        }
        assert_eq!(recent.entries.len(), MEMORY_FACES);
        assert_eq!(recent.bytes, MEMORY_FACES * MIN_CORNERS);
        assert_eq!(CachedFace::charge(MIN_CORNERS), 5 * MIN_CORNERS);
        assert_eq!(CachedFace::charge(DISK_CORNERS), DISK_CORNERS);
    }

    #[test]
    fn finished_splits_return_unused_space_before_eviction() {
        let mut recent = Recent::default();
        let slot = recent.slot([1; 32], CachedFace::charge(6)).unwrap();
        let next = MEMORY_DATA - 24;
        // The worker has not published the split count yet.
        assert!(recent.slot([2; 32], next).is_none());
        assert_eq!(recent.bytes, 30);
        let face = CachedFace::Welded {
            indices: Box::new([0, 1, 2, 0, 2, 3]),
            sources: Box::new([0, 1, 2, 3]),
            tangents: Box::new([1; 4]),
        };
        assert!(slot.set(Some(face)).is_ok());
        recent.spare([2; 32], next).unwrap();
        assert_eq!(recent.bytes, MEMORY_DATA);
        assert!(Arc::ptr_eq(&slot, &recent.find(&[1; 32]).unwrap()));
        assert!(recent.spare([3; 32], 1).is_none());
        assert_eq!(recent.entries.len(), 2);
    }

    #[test]
    fn disk_backed_entries_go_first_when_small_faces_need_room() {
        let mut recent = Recent::default();
        recent.slot([1; 32], MEMORY_DATA / 2).unwrap();
        recent.spare([2; 32], MEMORY_DATA / 4).unwrap();
        assert!(recent.spare([2; 32], 1).is_none());
        recent.slot([3; 32], MEMORY_DATA / 2).unwrap();
        assert!(recent.find(&[1; 32]).is_some());
        assert!(recent.find(&[2; 32]).is_none());
        assert!(recent.find(&[3; 32]).is_some());
    }

    #[test]
    fn key_follows_decoded_lod_and_bind_but_not_weights() {
        let mut f = panels(1);
        let key = fingerprint(&f, None);
        let bind = Mat4::from_scale(Vec3::new(-1., 2., 3.));
        assert_ne!(key, fingerprint(&f, Some(Mat4::IDENTITY)));
        assert_ne!(fingerprint(&f, Some(bind)), fingerprint(&f, Some(Mat4::IDENTITY)));
        f.weights = vec![[0.5; 4]; f.positions.len()];
        assert_eq!(key, fingerprint(&f, None));
        for change in 0..5 {
            let mut other = f.clone();
            match change {
                0 => other.positions[2][1] += 1.,
                1 => other.normals[1][0] = 0.00001,
                2 => other.uvs[1][0] = -1.,
                3 => other.indices.swap(0, 1),
                _ => other.normalized_scale = Some([2., 1., 1.]),
            }
            assert_ne!(key, fingerprint(&other, None));
        }
    }

    #[test]
    fn invalid_inputs_never_publish() {
        let store = Store::memory();
        let mut vertices = vec![Vertex::default(); 6 * (MIN_CORNERS / 12)];
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut f = panels(MIN_CORNERS / 12);
            assert!(!cacheable(&f, Some(Mat4::from_scale(Vec3::splat(bad)))));
            f.normalized_scale = Some([bad, 1., 1.]);
            assert!(!cacheable(&f, None));
            let n = f.positions.len();
            for i in [0, n / 2, n - 1] {
                for change in 0..4 {
                    let mut f = panels(MIN_CORNERS / 12);
                    match change {
                        0 => f.positions[i][0] = bad,
                        1 => f.normals[i][2] = bad,
                        2 => f.uvs[i][1] = bad,
                        _ => f.indices[i] = u16::MAX,
                    }
                    assert!(!cacheable(&f, None));
                    assert!(store.weld(&f, &mut vertices, None).is_none());
                }
            }
        }
        let mut f = panels(MIN_CORNERS / 12);
        f.normalized_scale = Some([f32::MAX, 1., 1.]);
        assert!(store.weld(&f, &mut vertices, None).is_none());
        assert!(store.weld(&f, &mut vertices, None).is_none());
        assert_eq!(store.stats(), (2, 0, 0));
    }

    #[test]
    fn a_generated_level_reuses_its_first_tangent_file() {
        use crate::scene::level_cache::{self, Origin, Source};
        let dir = std::env::temp_dir().join(format!("aurora-generated-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("mesh")).unwrap();
        let path = dir.join("mesh").join("test.lv31");
        let mut src = panels(DISK_CORNERS / 12);
        // Keep one mirrored seam and give the other panels a single UV island.
        for uvs in src.uvs.as_chunks_mut::<6>().0.iter_mut().skip(1) {
            uvs[4][0] = 2.0;
            uvs[5][0] = 2.0;
        }
        let mut numbers = Vec::new();
        let mut numbering = vec![None; src.positions.len()];
        let indices = src
            .indices
            .iter()
            .map(|&i| {
                *numbering[usize::from(i)].get_or_insert_with(|| {
                    numbers.push(u32::from(i));
                    (numbers.len() - 1) as u16
                })
            })
            .collect();
        let mut face = MeshFace {
            positions: numbers.iter().map(|&i| src.positions[i as usize]).collect(),
            normals: src.normals.clone(),
            uvs: numbers.iter().map(|&i| src.uvs[i as usize]).collect(),
            indices,
            ..Default::default()
        };
        let from = [src];
        face.normals.fill([0.00012345, 0.00006789, 1.0]);
        let origin = Origin {
            faces: std::borrow::Cow::Borrowed(&from),
            vertices: vec![numbers],
        };
        let made = (Source::Level, std::slice::from_ref(&face), &origin);
        assert!(level_cache::save(None, &path, 0.001, Some(made), None));
        let store = Store::disk(dir.clone());
        let mut vertices: Vec<_> = (0..face.positions.len())
            .map(|i| Vertex::new(face.positions[i], face.normals[i], face.uvs[i]))
            .collect();
        let first = store.weld(&face, &mut vertices, None).unwrap();
        flush();
        assert_eq!(store.stats(), (1, 0, 0));

        let key = fingerprint(&face, None);
        let file = file_path(&dir, &key);
        let data = cache::read(&file).unwrap();
        assert!(data.starts_with(prepared::TAG));
        assert!(data.len() < HEADER + face.indices.len());
        let restored = level_cache::load(&path).unwrap().faces(Some(&from)).unwrap();
        let reopened = Store::disk(dir.clone());
        same(&first, &prepare(&restored[0], &reopened));
        assert_eq!(reopened.stats(), (0, 0, 1));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn overlapping_disk_misses_return_spare_reservations_and_separate_keys() {
        let held = Arc::new(AtomicU64::new(0));
        let reserve = || cache::Reservation::claim(&held, 100, 200).unwrap();
        let store = Store::memory();
        let a = store.missing([1; 32], reserve());
        let b = store.missing([1; 32], reserve());
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(held.load(Relaxed), 100);
        let c = store.missing([2; 32], reserve());
        assert!(!Arc::ptr_eq(&a, &c));
        assert_eq!(held.load(Relaxed), 200);
        drop((a, b, c));
        assert_eq!(held.load(Relaxed), 0);
    }

    #[test]
    fn large_overlapping_misses_write_the_shared_codes_after_the_last_replay() {
        let dir = std::env::temp_dir().join(format!("aurora-shared-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("mesh")).unwrap();
        let store = Store {
            memory: true,
            ..Store::disk(dir.clone())
        };
        let face = panels(DISK_CORNERS / 12);
        let reference = prepare(&face, &Store::default());
        let key = fingerprint(&face, None);
        let path = file_path(&dir, &key);
        let writer = WRITER.as_ref().unwrap();
        // Keep one participant alive, even on a single-core machine.
        let hold = store.missing(key, writer.reserve(HEADER + face.indices.len()).unwrap());
        std::thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| same(&reference, &prepare(&face, &store)));
            }
        });
        assert_eq!(store.stats(), (1, 2, 0));
        flush();
        assert!(!path.exists());
        hold.publish(writer, path.clone());
        flush();
        same(&reference, &prepare(&face, &store));
        assert_eq!(store.stats(), (1, 3, 0));
        let reopened = Store {
            memory: true,
            ..Store::disk(dir.clone())
        };
        same(&reference, &prepare(&face, &reopened));
        assert_eq!(reopened.stats(), (0, 0, 1));
        std::fs::remove_file(path).unwrap();
        same(&reference, &prepare(&face, &reopened));
        assert_eq!(reopened.stats(), (0, 1, 1));
        std::fs::remove_dir(dir.join("mesh")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn old_corner_files_can_upgrade_without_generating_tangents() {
        let dir = std::env::temp_dir().join(format!("aurora-order-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("mesh")).unwrap();
        let mut f = panels(DISK_CORNERS / 12);
        for uvs in f.uvs.as_chunks_mut::<6>().0 {
            uvs[4][0] = 2.0;
            uvs[5][0] = 2.0;
        }
        let mut vertices: Vec<_> = (0..f.positions.len())
            .map(|i| Vertex::new(f.positions[i], f.normals[i], f.uvs[i]))
            .collect();
        let natural = tangents::generate(&f, &mut vertices, None).unwrap();
        let key = fingerprint(&f, None);
        let path = file_path(&dir, &key);
        let mut raw = Vec::from(FORMAT.as_slice());
        raw.extend_from_slice(&key);
        raw.extend(packed(&natural));
        cache::write(&path, &raw).unwrap();
        let reference = ordered(natural);
        let store = Store::disk(dir.clone());
        same(&reference, &prepare(&f, &store));
        flush();
        let file = cache::read(&path).unwrap();
        assert!(file.starts_with(prepared::TAG));
        assert!(file.len() < raw.len());
        same(&reference, &prepare(&f, &store));
        assert_eq!(store.stats(), (0, 0, 2));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn original_vertex_frames_are_shared_and_replayed_from_disk() {
        let dir = std::env::temp_dir().join(format!("aurora-original-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("mesh")).unwrap();
        let face = panels(8193);
        let vertices: Vec<_> = (0..face.positions.len())
            .map(|i| Vertex::new(face.positions[i], face.normals[i], face.uvs[i]))
            .collect();
        let get = |store: &Store| {
            let mut out = vertices.clone();
            assert!(store.weld(&face, &mut out, None).is_none());
            out.into_iter().map(|v| v.normal[3]).collect::<Vec<_>>()
        };
        let memory = Store::memory();
        let expected = get(&memory);
        assert!(expected.iter().any(|&v| v != 0));
        assert_eq!(get(&memory), expected);
        assert_eq!(memory.stats(), (1, 1, 0));

        let store = Store {
            memory: true,
            ..Store::disk(dir.clone())
        };
        assert_eq!(get(&store), expected);
        assert_eq!(get(&store), expected);
        flush();
        assert_eq!(store.stats(), (1, 1, 0));
        let key = fingerprint(&face, None);
        let path = file_path(&dir, &key);
        let bytes = cache::read(&path).unwrap();
        assert!(bytes.starts_with(ORIGINAL));
        assert_eq!(bytes.len(), HEADER + vertices.len());

        let reopened = Store::disk(dir.clone());
        assert_eq!(get(&reopened), expected);
        assert_eq!(reopened.stats(), (0, 0, 1));
        for change in 0..3 {
            let mut broken = bytes.clone();
            match change {
                0 => {
                    broken.pop();
                }
                1 => broken[HEADER] = 128,
                _ => broken[..FORMAT.len()].copy_from_slice(FORMAT),
            }
            cache::write(&path, &broken).unwrap();
            assert_eq!(get(&reopened), expected);
            flush();
            assert_eq!(cache::read(&path).unwrap(), bytes);
        }
        assert_eq!(reopened.stats(), (3, 0, 1));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The faces that stay in their original order without having too many
    /// vertices: their corners were too many to compare with one another. As
    /// many vertices as corners, fewer or more, their record is read back.
    #[test]
    fn a_face_given_up_by_the_solvers_is_replayed_from_disk() {
        const COUNT: u16 = 20_000;
        let dir = std::env::temp_dir().join(format!("aurora-given-up-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("mesh")).unwrap();
        let point = |i: u16| {
            let (y, x) = (f32::from(i % COUNT) / f32::from(COUNT) * std::f32::consts::TAU).sin_cos();
            // (the texture turns twice)
            ([x, y, 0.3], [x * x - y * y, 2. * x * y])
        };
        let mut shared = MeshFace::default();
        let push = |face: &mut MeshFace, (position, uv)| {
            face.positions.push(position);
            face.uvs.push(uv);
            face.normals.push([0., 0., 1.]);
        };
        push(&mut shared, ([0.; 3], [0.; 2]));
        for i in 0..COUNT {
            push(&mut shared, point(i));
            shared.indices.extend([0, i + 1, (i + 1) % COUNT + 1]);
        }
        let mut spare = shared.clone();
        for _ in 0..45_000 {
            push(&mut spare, ([2.; 3], [0.; 2]));
        }
        // its vertices not in the order of its corners
        let mut separate = MeshFace::default();
        for i in 0..COUNT {
            push(&mut separate, point(i + 1));
            push(&mut separate, ([0.; 3], [0.; 2]));
            push(&mut separate, point(i));
            separate.indices.extend([3 * i + 1, 3 * i + 2, 3 * i]);
        }
        let store = Store::disk(dir.clone());
        for (name, face) in [("shared", shared), ("spare", spare), ("separate", separate)] {
            let vertices: Vec<_> = (0..face.positions.len())
                .map(|i| Vertex::new(face.positions[i], face.normals[i], face.uvs[i]))
                .collect();
            let get = |store: &Store| {
                let mut out = vertices.clone();
                assert!(store.weld(&face, &mut out, None).is_none(), "{name}");
                out.into_iter().map(|v| v.normal[3]).collect::<Vec<_>>()
            };
            let expected = get(&store);
            flush();
            let path = file_path(&dir, &fingerprint(&face, None));
            let record = cache::read(&path).unwrap();
            assert!(record.starts_with(ORIGINAL), "{name}");
            assert_eq!(record.len(), HEADER + vertices.len(), "{name}");
            let reopened = Store::disk(dir.clone());
            assert_eq!(get(&reopened), expected, "{name}");
            assert_eq!(reopened.stats(), (0, 0, 1), "{name}");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn disk_replays_only_complete_matching_faces() {
        let dir = std::env::temp_dir().join(format!("aurora-tangents-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(dir.join("mesh")).unwrap();
        let store = Store::disk(dir.clone());
        let f = panels(DISK_CORNERS / 12);
        let reference = prepare(&f, &Store::default());
        same(&reference, &prepare(&f, &store));
        flush();
        let reopened = Store::disk(dir.clone());
        same(&reference, &prepare(&f, &reopened));
        assert_eq!(reopened.stats(), (0, 0, 1));
        let key = fingerprint(&f, None);
        let path = file_path(&dir, &key);
        let valid = cache::read(&path).unwrap();
        // A prior generator tag cannot supply this face, even with
        // a matching key or an otherwise well-formed payload.
        let mut previous = Vec::from(b"AUTG\x02".as_slice());
        previous.extend_from_slice(&key);
        previous.resize(HEADER + f.indices.len(), 1);
        cache::write(&path, &previous).unwrap();
        assert!(read(&path, &key, f.indices.len(), f.positions.len()).is_none());
        for i in [0, FORMAT.len(), HEADER, valid.len()] {
            let mut broken = valid.clone();
            if i == valid.len() {
                broken.pop();
            } else {
                broken[i] = if i == HEADER { 128 } else { broken[i] ^ 1 };
            }
            cache::write(&path, &broken).unwrap();
            same(&reference, &prepare(&f, &reopened));
            flush();
            assert_eq!(cache::read(&path).unwrap(), valid);
        }
        assert_eq!(reopened.stats(), (4, 0, 1));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
