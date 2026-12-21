//! Disk files contain only the signed tangent byte of each original
//! triangle corner. Faces kept locally can also reuse their seam splits
//! and draw order. Positions, UVs and skin weights are always current.

use super::jobs::order_mesh;
use super::tangents::{self, Welded};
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

// Bump for changes to bevy_mikktspace (1.0.0), its input transforms,
// normal quantization or pack_tangent.
const FORMAT: &[u8; 5] = b"AUTG\x02";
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

    fn replay(&self, vertices: &[Vertex], original: &[u16]) -> Option<Welded> {
        match self {
            Self::Corners(codes) => tangents::weld_packed(vertices, original, codes).map(ordered),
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
                Some(Welded {
                    vertices,
                    indices: indices.to_vec(),
                    sources: sources.to_vec(),
                })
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

/// A generated level is saved with octahedral normals. Wait until it is
/// restored to cache its large faces on disk: the exact inputs used for
/// shading then differ from those of the freshly generated geometry.
#[derive(Clone)]
pub(super) struct ForLevel {
    pub(super) store: Arc<Store>,
    pub(super) freshly_generated: bool,
}

impl ForLevel {
    pub(super) fn weld(&self, face: &MeshFace, vertices: &mut [Vertex], bind: Option<Mat4>) -> Option<Welded> {
        if self.freshly_generated && self.store.disk && face.indices.len() >= DISK_CORNERS {
            return tangents::generate(face, vertices, bind).map(ordered);
        }
        self.store.weld(face, vertices, bind)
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

    fn weld(&self, face: &MeshFace, vertices: &mut [Vertex], bind: Option<Mat4>) -> Option<Welded> {
        let n = face.indices.len();
        let disk = self.disk && n >= DISK_CORNERS;
        let memory = self.memory && !disk && n <= MEMORY_DATA && vertices.len() == face.positions.len();
        if !(MIN_CORNERS..=MAX_CORNERS).contains(&n) || !(memory || disk) || !cacheable(face, bind) {
            return tangents::generate(face, vertices, bind).map(ordered);
        }
        let compute = |v: &mut [Vertex]| {
            self.computed.fetch_add(1, Relaxed);
            tangents::generate(face, v, bind)
        };
        if memory {
            let key = fingerprint(face, bind);
            let slot = self
                .recent
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .slot(key, CachedFace::charge(n));
            let Some(slot) = slot else {
                return compute(vertices).map(ordered);
            };
            // Only a leaf CPU calculation can hold this slot. No nested
            // jobs, disk, staging or GPU work while another worker waits.
            let mut first = None;
            let cached = slot.get_or_init(|| {
                first = Some(compute(vertices));
                Some(CachedFace::capture(first.as_mut()?.as_mut()?))
            });
            if let Some(result) = first {
                return result;
            }
            if let Some(cached) = cached
                && let Some(welded) = cached.replay(vertices, &face.indices)
            {
                self.memory_hits.fetch_add(1, Relaxed);
                return Some(welded);
            }
            return compute(vertices).map(ordered);
        }
        let key = fingerprint(face, bind);
        // Keep at most a quarter of the session budget per disk-backed
        // face. No lock covers the disk access, ordering or slice copies.
        let reuse = self.memory && vertices.len() == face.positions.len() && 2 * n <= MEMORY_DATA / 4;
        if reuse {
            let slot = self.recent.lock().unwrap_or_else(|e| e.into_inner()).find(&key);
            if let Some(Some(saved)) = slot.as_ref().and_then(|s| s.get())
                && let Some(welded) = saved.replay(vertices, &face.indices)
            {
                self.memory_hits.fetch_add(1, Relaxed);
                return Some(welded);
            }
        }
        let size = HEADER + n;
        let Some((writer, charge)) = WRITER.as_ref().and_then(|w| w.reserve(size).map(|charge| (w, charge))) else {
            return compute(vertices).map(ordered);
        };
        let finish = |welded| {
            let welded = ordered(welded);
            let count = 2 * welded.indices.len() + 3 * welded.sources.len();
            if reuse && count <= MEMORY_DATA / 4 {
                let slot = self.recent.lock().unwrap_or_else(|e| e.into_inner()).spare(key, count);
                if let Some(slot) = slot {
                    let _ = slot.set(Some(CachedFace::from_ordered(&welded)));
                }
            }
            welded
        };
        let path = file_path(&self.dir, &key);
        if let Some(codes) = read(&path, &key, n)
            && let Some(welded) = tangents::weld_packed(vertices, &face.indices, &codes)
        {
            self.disk_hits.fetch_add(1, Relaxed);
            return Some(finish(welded));
        }
        // Share concurrent misses only after disk I/O. Only a leaf CPU
        // calculation can hold this slot while another worker waits.
        let slot = self.missing(key, charge);
        let mut first = None;
        let bytes = slot.codes.get_or_init(|| {
            first = Some(compute(vertices));
            let welded = first.as_ref()?.as_ref()?;
            let mut bytes = Vec::with_capacity(size);
            bytes.extend_from_slice(FORMAT);
            bytes.extend_from_slice(&key);
            bytes.extend(packed(welded));
            Some(bytes)
        });
        let result = if let Some(result) = first {
            result
        } else if let Some(bytes) = bytes
            && let Some(welded) = tangents::weld_packed(vertices, &face.indices, &bytes[HEADER..])
        {
            self.memory_hits.fetch_add(1, Relaxed);
            Some(welded)
        } else {
            compute(vertices)
        };
        slot.publish(writer, path);
        result.map(finish)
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

// Hash the decoded inputs, including the actual reconstructed normals of
// generated LODs. A level read back with quantized normals cannot inherit
// tangents computed before quantization. Skin weights are applied later.
fn fingerprint(face: &MeshFace, bind: Option<Mat4>) -> Key {
    generator_fingerprint(face, bind, tangents::p16_enabled())
}

fn generator_fingerprint(face: &MeshFace, bind: Option<Mat4>, p16: bool) -> Key {
    let mut hash = Sha256::new();
    hash.update(FORMAT);
    // Keep existing reference entries usable when comparing generators.
    // A P16 run must never feed its own results back to that comparison.
    if p16 {
        hash.update(b"P16\0");
    }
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

fn read(path: &Path, key: &Key, count: usize) -> Option<Vec<u8>> {
    let mut reader = cache::reader(path).ok()?;
    if reader.len() != (HEADER + count) as u64 {
        return None;
    }
    let mut header = [0; HEADER];
    reader.read_exact(&mut header).ok()?;
    if !header.starts_with(FORMAT) || header[FORMAT.len()..] != key[..] {
        return None;
    }
    let mut codes = vec![0; count];
    reader.read_exact(&mut codes).ok()?;
    crate::disk_io::read(crate::disk_io::Origin::Meshes, HEADER + count);
    // Signed -128 is outside pack_tangent's range. Zero is a valid fallback.
    if codes.contains(&128) {
        return None;
    }
    cache::touch_reader(reader);
    Some(codes)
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
    fn p16_and_reference_do_not_replay_each_others_results() {
        let face = panels(1);
        let reference = generator_fingerprint(&face, None, false);
        let p16 = generator_fingerprint(&face, None, true);
        assert_ne!(reference, p16);
        assert_eq!(fingerprint(&face, None), if tangents::p16_enabled() { p16 } else { reference });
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
    fn large_generated_levels_wait_for_their_restored_normals() {
        let f = panels(DISK_CORNERS / 12);
        let reference = prepare(&f, &Store::default());
        let access = ForLevel {
            store: Arc::new(Store {
                disk: true,
                memory: true,
                dir: std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()),
                ..Store::default()
            }),
            freshly_generated: true,
        };
        let mut v: Vec<_> = (0..f.positions.len())
            .map(|i| Vertex::new(f.positions[i], f.normals[i], f.uvs[i]))
            .collect();
        same(&reference, &access.weld(&f, &mut v, None).unwrap());
        assert_eq!(access.store.stats(), (0, 0, 0));
        let small = panels(MIN_CORNERS / 12);
        v.truncate(small.positions.len());
        access.weld(&small, &mut v, None).unwrap();
        access.weld(&small, &mut v, None).unwrap();
        assert_eq!(access.store.stats(), (1, 1, 0));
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
