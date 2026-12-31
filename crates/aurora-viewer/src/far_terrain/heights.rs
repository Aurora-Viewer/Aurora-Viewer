//! The heights of the regions seen, kept small on this PC.
//!
//! Nothing new is asked of the grid: each region whose land has come
//! (LayerData) leaves a 33 x 33 grid of its heights in the cache store
//! (`crate::cache`, folder `terrain`), about 2 KB, named by grid and region.

use crate::world::terrain::Heightmap;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Samples along a region's side: one every 8 m, the far edge included.
pub const SAMPLES: usize = 33;
/// Metres between two samples.
pub const STEP: u32 = 8;
/// A region's place on the grid (256 m units).
pub type Cell = (u32, u32);

const MAGIC: [u8; 4] = *b"AFTH";
/// Raised when the format changes: an older file is a miss.
const VERSION: u16 = 1;
const HEADER: usize = 4 + 2 + 2 + 8 + 8 + 8 + 3 * 4;
/// Cells read in one background job at most.
const BATCH: usize = 256;

#[derive(Debug, Clone, PartialEq)]
pub struct RegionHeights {
    pub water: f32,
    min: f32,
    max: f32,
    /// When the land was last seen (seconds since 1970).
    pub seen: u64,
    /// From `min` (0) to `max` (65535), row by row from the south-west.
    samples: Vec<u16>,
}

impl RegionHeights {
    /// `heights`: `SAMPLES` x `SAMPLES`, south-west first.
    pub fn new(heights: &[f32], water: f32, seen: u64) -> Option<RegionHeights> {
        if heights.len() != SAMPLES * SAMPLES || !water.is_finite() || heights.iter().any(|h| !h.is_finite()) {
            return None;
        }
        let (min, max) = heights.iter().fold((f32::MAX, f32::MIN), |(lo, hi), &h| (lo.min(h), hi.max(h)));
        let span = (max - min).max(1e-3);
        Some(RegionHeights {
            water,
            min,
            max,
            seen,
            samples: heights.iter().map(|h| ((h - min) / span * 65535.0).round() as u16).collect(),
        })
    }

    /// The whole land of a 256 m region, once all of it has come. OpenSim's
    /// larger regions are left out of the prototype.
    pub fn of_region(land: &Heightmap, water: f32, seen: u64) -> Option<RegionHeights> {
        if (land.size_x, land.size_y) != (256, 256) || !land.patch_received.iter().all(|r| *r) {
            return None;
        }
        let mut heights = Vec::with_capacity(SAMPLES * SAMPLES);
        for j in 0..SAMPLES as i32 {
            for i in 0..SAMPLES as i32 {
                // a little smoothed: nothing under 8 m shows from afar
                let (x, y) = (i * STEP as i32, j * STEP as i32);
                let mut sum = 0.0;
                for (dx, dy) in [(0, 0), (-3, 0), (3, 0), (0, -3), (0, 3)] {
                    sum += land.height(x + dx, y + dy);
                }
                heights.push(sum / 5.0);
            }
        }
        RegionHeights::new(&heights, water, seen)
    }

    pub fn at(&self, i: usize, j: usize) -> f32 {
        let k = self
            .samples
            .get(j.min(SAMPLES - 1) * SAMPLES + i.min(SAMPLES - 1))
            .copied()
            .unwrap_or_default();
        self.min + f32::from(k) / 65535.0 * (self.max - self.min)
    }

    /// Between the samples, at a place of the region (m).
    pub fn between(&self, x: f32, y: f32) -> f32 {
        let ((i, fx), (j, fy)) = (super::survey::sample_at(x), super::survey::sample_at(y));
        let a = self.at(i, j) + (self.at(i + 1, j) - self.at(i, j)) * fx;
        let b = self.at(i, j + 1) + (self.at(i + 1, j + 1) - self.at(i, j + 1)) * fx;
        a + (b - a) * fy
    }

    /// The lake the region holds over the area's sea level `sea` (a dam, a
    /// mountain lake): its own water, when that is over `sea` by more than
    /// `RAISED`. From afar the far land's patches use `sea`, so such a lake
    /// is drawn as its bed filled up to it.
    pub fn lake(&self, sea: f32) -> Option<f32> {
        (self.water > sea + RAISED).then_some(self.water)
    }
}

/// How far over the area's sea level a region's water is a lake of its own
/// (m): sea levels differ by a few centimetres between regions.
pub const RAISED: f32 = 0.5;

/// The void water's height while the far terrain is drawn (m): always the
/// agent region's water height, so a region edge joins as it does with far
/// terrain off (LLVOVoidWater). `area_sea` is the far land's shared sea
/// from [`most_shared`]; it still shapes patches and lakes, and is not
/// used for the void water plane.
pub fn void_water_height(region_water: f32, _area_sea: f32) -> f32 {
    region_water
}

/// The sea level most of `levels` share (to the decimetre), the one nearest
/// `near` among as many; None without any.
pub fn most_shared(levels: impl Iterator<Item = f32>, near: f32) -> Option<f32> {
    let mut counts: HashMap<i32, u32> = HashMap::new();
    for level in levels.filter(|l| l.is_finite()) {
        *counts.entry((level * 10.0).round() as i32).or_default() += 1;
    }
    let at = |d: i32| d as f32 / 10.0;
    counts
        .into_iter()
        .max_by(|(a, n), (b, m)| n.cmp(m).then((at(*b) - near).abs().total_cmp(&(at(*a) - near).abs())))
        .map(|(d, _)| at(d))
}

impl Store<RegionHeights> {
    /// The sea level of the area: the one most of the regions kept within
    /// `reach` regions of `around` share, `near` (the agent region's) among
    /// as many; None while none of them is kept.
    pub fn sea_level(&self, around: Cell, reach: u32, near: f32) -> Option<f32> {
        let close = |c: &Cell| c.0.abs_diff(around.0) <= reach && c.1.abs_diff(around.1) <= reach;
        let levels = self.cells.iter().filter(|(c, _)| close(c)).filter_map(|(_, e)| match e {
            Entry::Loaded(Some(h)) => Some(h.water),
            _ => None,
        });
        most_shared(levels, near)
    }
}

/// What the store keeps of a region.
pub trait Kept: Sized + Send + Sync + 'static {
    /// Its files' extension.
    const EXTENSION: &'static str;
    /// `key`: the grid's.
    fn encode(&self, key: u64, handle: u64) -> Vec<u8>;
    /// None for another version, another region or damaged data.
    fn decode(data: &[u8], key: u64, handle: u64) -> Option<Self>;
    /// Whether it draws the same.
    fn same(&self, other: &Self) -> bool;
}

impl Kept for RegionHeights {
    const EXTENSION: &'static str = "far";

    fn encode(&self, key: u64, handle: u64) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER + self.samples.len() * 2);
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&(SAMPLES as u16).to_le_bytes());
        out.extend_from_slice(&key.to_le_bytes());
        out.extend_from_slice(&handle.to_le_bytes());
        out.extend_from_slice(&self.seen.to_le_bytes());
        for v in [self.water, self.min, self.max] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for s in &self.samples {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    fn decode(data: &[u8], key: u64, handle: u64) -> Option<RegionHeights> {
        let mut at = 0;
        let mut take = |n: usize| {
            let part = data.get(at..at + n)?;
            at += n;
            Some(part)
        };
        let u16_of = |b: &[u8]| Some(u16::from_le_bytes(b.try_into().ok()?));
        let u64_of = |b: &[u8]| Some(u64::from_le_bytes(b.try_into().ok()?));
        let f32_of = |b: &[u8]| Some(f32::from_le_bytes(b.try_into().ok()?)).filter(|v| v.is_finite());
        if take(4)? != MAGIC || u16_of(take(2)?)? != VERSION || usize::from(u16_of(take(2)?)?) != SAMPLES {
            return None;
        }
        if u64_of(take(8)?)? != key || u64_of(take(8)?)? != handle {
            return None;
        }
        let seen = u64_of(take(8)?)?;
        let (water, min, max) = (f32_of(take(4)?)?, f32_of(take(4)?)?, f32_of(take(4)?)?);
        let body = take(SAMPLES * SAMPLES * 2)?;
        (min <= max).then(|| RegionHeights {
            water,
            min,
            max,
            seen,
            samples: body.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect(),
        })
    }

    fn same(&self, other: &Self) -> bool {
        self.samples == other.samples && (self.min, self.max, self.water) == (other.min, other.max, other.water)
    }
}

pub(super) fn handle(cell: Cell) -> u64 {
    aurora_net::origin_to_handle(cell.0 * 256, cell.1 * 256)
}

/// The grid's mark in its files.
pub(super) fn grid_key(grid: &str) -> u64 {
    hash(grid.as_bytes(), 0)
}

/// Whose a heights file is, without the rest of it: the grid's mark, the
/// region and when its land was seen. None for another version or a file
/// too short.
pub(super) fn heights_header(data: &[u8]) -> Option<(u64, Cell, u64)> {
    let u64_at = |at: usize| Some(u64::from_le_bytes(data.get(at..at + 8)?.try_into().ok()?));
    if data.get(..4)? != MAGIC || data.get(4..6)? != VERSION.to_le_bytes() || data.len() < HEADER {
        return None;
    }
    let (x, y) = aurora_net::handle_to_origin(u64_at(16)?);
    Some((u64_at(8)?, (x / 256, y / 256), u64_at(24)?))
}

/// FNV-1a.
fn hash(data: &[u8], seed: u64) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325 ^ seed, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// How many times each kept file was forgotten (Saved regions › Forget).
/// A write queued before a Forget and run after it would bring the file
/// back: `Store::put` reads the count, `write_kept` writes only if it has
/// not moved. With it, whether the file was written since its last Forget:
/// that Forget's deletion, run late, leaves such a file (`remove_kept`).
static FORGOTTEN: std::sync::LazyLock<std::sync::Mutex<HashMap<PathBuf, (u64, bool)>>> = std::sync::LazyLock::new(Default::default);
/// The forgotten files whose deletion failed: still there, and listed again
/// (`deleting`) so that they can be forgotten once more.
static UNDELETED: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<PathBuf>>> = std::sync::LazyLock::new(Default::default);
/// Held while a kept file is written or deleted, so that the two never
/// cross (background threads only: the frame never waits for it).
static KEPT_FILES: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The writes of each kept file: how many were queued, and the number of
/// the last one written. Each write is a whole file made on its own thread:
/// one queued earlier and run later would put the older file back over the
/// newer (`write_kept` leaves it).
static WRITES: std::sync::LazyLock<std::sync::Mutex<HashMap<PathBuf, (u64, u64)>>> = std::sync::LazyLock::new(Default::default);

/// A write of a kept file, as it was queued (`queue`).
#[derive(Clone, Copy)]
pub(super) struct Queued {
    /// How many times the file was forgotten then.
    forgotten: u64,
    /// How many times its cache was cleared then.
    cleared: u64,
    /// Its place among the file's writes.
    order: u64,
}

/// How many times each cache was cleared (Clear cache), by its folder: what
/// was queued before is not written after, as for a Forget.
static CLEARED: std::sync::Mutex<Vec<(PathBuf, u64)>> = std::sync::Mutex::new(Vec::new());

/// The cache in `dir` is being cleared: no write queued so far puts a file
/// back in it (`write_kept`).
pub fn kept_cleared(dir: &Path) {
    let mut caches = CLEARED.lock().unwrap_or_else(|e| e.into_inner());
    match caches.iter_mut().find(|(d, _)| d == dir) {
        Some((_, count)) => *count += 1,
        None => caches.push((dir.to_owned(), 1)),
    }
}

/// Waits for the write of a kept file under way, if any: called by the
/// cache's thread before it deletes the files, once `kept_cleared` lets no
/// other start.
pub fn kept_settled() {
    drop(KEPT_FILES.lock().unwrap_or_else(|e| e.into_inner()));
}

/// How many times the cache a kept file is in was cleared so far.
fn cleared(file: &Path) -> u64 {
    let caches = CLEARED.lock().unwrap_or_else(|e| e.into_inner());
    caches.iter().find(|(dir, _)| file.starts_with(dir)).map_or(0, |c| c.1)
}

/// How many times a kept file was forgotten so far.
fn forgotten(file: &Path) -> u64 {
    let counts = FORGOTTEN.lock().unwrap_or_else(|e| e.into_inner());
    counts.get(file).map_or(0, |c| c.0)
}

/// A write of a kept file queued now, for `write_kept`.
pub(super) fn queue(file: &Path) -> Queued {
    let (forgotten, cleared) = (forgotten(file), cleared(file));
    let mut writes = WRITES.lock().unwrap_or_else(|e| e.into_inner());
    let write = writes.entry(file.to_owned()).or_default();
    write.0 += 1;
    Queued {
        forgotten,
        cleared,
        order: write.0,
    }
}

/// Whether a kept file was forgotten and not written since: nothing is
/// read of it, even before its deletion has run (a far terrain started
/// meanwhile would take the forgotten file, and write it back with its
/// next picture).
pub(super) fn gone(file: &Path) -> bool {
    let counts = FORGOTTEN.lock().unwrap_or_else(|e| e.into_inner());
    counts.get(file).is_some_and(|c| c.0 > 0 && !c.1)
}

/// A kept file is forgotten from now on: what was queued for it before is
/// not written. Its deletion follows, in the background (`remove_kept`,
/// with the count returned here).
pub(super) fn forget_file(file: &Path) -> u64 {
    UNDELETED.lock().unwrap_or_else(|e| e.into_inner()).remove(file);
    let mut counts = FORGOTTEN.lock().unwrap_or_else(|e| e.into_inner());
    let count = counts.entry(file.to_owned()).or_default();
    *count = (count.0 + 1, false);
    count.0
}

/// Writes a kept file, unless it was forgotten, or its cache cleared, since
/// the write was queued (`queue`), or a write queued after it has been written already. Whether
/// it was written.
pub(super) fn write_kept(file: &Path, queued: Queued, data: &[u8]) -> std::io::Result<bool> {
    let _files = KEPT_FILES.lock().unwrap_or_else(|e| e.into_inner());
    let was = queued.forgotten;
    if forgotten(file) != was || cleared(file) != queued.cleared {
        return Ok(false);
    }
    let newer = |writes: &HashMap<PathBuf, (u64, u64)>| writes.get(file).is_some_and(|w| w.1 > queued.order);
    if newer(&WRITES.lock().unwrap_or_else(|e| e.into_inner())) {
        return Ok(false);
    }
    crate::cache::write(file, data)?;
    if let Some(write) = WRITES.lock().unwrap_or_else(|e| e.into_inner()).get_mut(file) {
        write.1 = queued.order;
    }
    let mut counts = FORGOTTEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(count) = counts.get_mut(file).filter(|c| c.0 == was) {
        count.1 = true;
    }
    Ok(true)
}

/// Deletes a kept file for the Forget numbered `at` (`forget_file`), after
/// any write of it under way. Not if it was written since that Forget (the
/// region pictured again before this ran: that file is the new one), nor
/// if it was forgotten again since (that Forget's own deletion follows).
pub(super) fn remove_kept(file: &Path, at: u64) -> std::io::Result<()> {
    let _files = KEPT_FILES.lock().unwrap_or_else(|e| e.into_inner());
    let now = FORGOTTEN.lock().unwrap_or_else(|e| e.into_inner()).get(file).copied();
    if now != Some((at, false)) {
        return Ok(());
    }
    let removed = crate::cache::remove(file);
    if removed.is_err() {
        UNDELETED.lock().unwrap_or_else(|e| e.into_inner()).insert(file.to_owned());
    }
    removed
}

/// Whether a kept file is forgotten and its deletion still to run: the
/// Saved regions window does not list it. Not once the deletion failed:
/// nothing is read of the file (`gone`), but it is there, and listed, to be
/// forgotten again.
pub(super) fn deleting(file: &Path) -> bool {
    gone(file) && !UNDELETED.lock().unwrap_or_else(|e| e.into_inner()).contains(file)
}

/// The cache file of a region: the store's names come from ids, so grid and
/// region make one.
pub(super) fn path(dir: &Path, grid: &str, cell: Cell, extension: &str) -> PathBuf {
    let mut name = grid.as_bytes().to_vec();
    name.extend_from_slice(&handle(cell).to_le_bytes());
    let id = u128::from(hash(&name, 0)) << 64 | u128::from(hash(&name, 0x5eed));
    crate::cache::path(dir, "terrain", &uuid::Uuid::from_u128(id), extension)
}

enum Entry<T> {
    Loading,
    Loaded(Option<Arc<T>>),
}

type Read<T> = (u64, Vec<(Cell, Option<T>)>);

/// What is known this session of each region, read from the cache when first
/// wanted.
pub struct Store<T> {
    grid: String,
    /// None: nothing is read nor written (the demo).
    dir: Option<PathBuf>,
    cells: HashMap<Cell, Entry<T>>,
    wanted: Vec<Cell>,
    /// Raised by a change of grid: what was read for another is dropped.
    epoch: u64,
    /// Raised at each change of a region's heights.
    pub generation: u64,
    tx: crossbeam_channel::Sender<Read<T>>,
    rx: crossbeam_channel::Receiver<Read<T>>,
}

impl<T: Kept> Store<T> {
    pub fn new(dir: Option<PathBuf>) -> Store<T> {
        let (tx, rx) = crossbeam_channel::unbounded();
        Store {
            grid: String::new(),
            dir,
            cells: HashMap::new(),
            wanted: Vec::new(),
            epoch: 0,
            generation: 1,
            tx,
            rx,
        }
    }

    /// The grid whose regions are held.
    pub fn grid(&self) -> &str {
        &self.grid
    }

    /// The grid we are on; another one starts empty. Whether it changed.
    pub fn set_grid(&mut self, grid: &str) -> bool {
        if self.grid == grid {
            return false;
        }
        grid.clone_into(&mut self.grid);
        self.cells.clear();
        self.wanted.clear();
        self.epoch += 1;
        self.generation += 1;
        true
    }

    /// Whether what is kept is `grid`'s.
    pub fn on_grid(&self, grid: &str) -> bool {
        self.grid == grid
    }

    /// What is kept of a region, None while it is read; Some(None): nothing.
    pub fn get(&mut self, cell: Cell) -> Option<Option<Arc<T>>> {
        match self.cells.get(&cell) {
            Some(Entry::Loaded(h)) => Some(h.clone()),
            Some(Entry::Loading) => None,
            None if self.dir.is_none() => Some(None),
            None => {
                self.cells.insert(cell, Entry::Loading);
                self.wanted.push(cell);
                None
            }
        }
    }

    /// Lets go of what is held of the regions not `used`: read again from the
    /// disk when next wanted. With no folder to read it from (the demo),
    /// all stays.
    pub fn let_go(&mut self, used: impl Fn(&Cell) -> bool) {
        if self.dir.is_some() {
            self.cells.retain(|cell, entry| matches!(entry, Entry::Loading) || used(cell));
        }
    }

    /// How many regions something is kept of, of those read.
    pub fn known(&self) -> usize {
        self.cells.values().filter(|e| matches!(e, Entry::Loaded(Some(_)))).count()
    }

    /// What has been read, and the next batch sent. Once a frame.
    pub fn update(&mut self) {
        while let Ok((epoch, read)) = self.rx.try_recv() {
            if epoch != self.epoch {
                continue;
            }
            for (cell, kept) in read {
                // (a region that came meanwhile is the newer one)
                if matches!(self.cells.get(&cell), Some(Entry::Loading)) {
                    self.generation += u64::from(kept.is_some());
                    self.cells.insert(cell, Entry::Loaded(kept.map(Arc::new)));
                }
            }
        }
        let Some(dir) = self.dir.clone().filter(|_| !self.wanted.is_empty()) else {
            return;
        };
        let batch: Vec<Cell> = self.wanted.drain(..self.wanted.len().min(BATCH)).collect();
        let (grid, epoch, tx) = (self.grid.clone(), self.epoch, self.tx.clone());
        rayon::spawn(move || {
            let key = hash(grid.as_bytes(), 0);
            let read = batch
                .into_iter()
                .map(|cell| {
                    // (not a file forgotten whose deletion has not run yet)
                    let file = path(&dir, &grid, cell, T::EXTENSION);
                    let kept = (!gone(&file))
                        .then(|| crate::cache::read_touch(file).ok())
                        .flatten()
                        .and_then(|data| T::decode(&data, key, handle(cell)));
                    (cell, kept)
                })
                .collect();
            let _ = tx.send((epoch, read));
        });
    }

    /// A region whose files were deleted (Saved regions › Forget): nothing
    /// is kept of it from now on, until it is seen again.
    pub fn forget(&mut self, cell: Cell) {
        self.wanted.retain(|c| *c != cell);
        if !matches!(self.cells.insert(cell, Entry::Loaded(None)), Some(Entry::Loaded(None))) {
            self.generation += 1;
        }
    }

    /// A region as it is now: kept, and written in the background (not
    /// once the region was forgotten meanwhile: `write_kept`).
    pub fn put(&mut self, cell: Cell, kept: T) {
        let kept = Arc::new(kept);
        if let Some(dir) = &self.dir {
            let file = path(dir, &self.grid, cell, T::EXTENSION);
            let (key, kept) = (hash(self.grid.as_bytes(), 0), kept.clone());
            let queued = queue(&file);
            rayon::spawn(move || {
                if let Err(e) = write_kept(&file, queued, &kept.encode(key, handle(cell))) {
                    log::debug!("far terrain: {} not kept: {e}", T::EXTENSION);
                }
            });
        }
        let same = matches!(self.cells.get(&cell), Some(Entry::Loaded(Some(old))) if old.same(&kept));
        self.cells.insert(cell, Entry::Loaded(Some(kept)));
        self.generation += u64::from(!same);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hills() -> RegionHeights {
        let heights: Vec<f32> = (0..SAMPLES * SAMPLES)
            .map(|k| 20.0 + (k % SAMPLES) as f32 * 1.5 - (k / SAMPLES) as f32 * 0.5)
            .collect();
        RegionHeights::new(&heights, 20.0, 1_700_000_000).expect("heights")
    }

    #[test]
    fn what_was_queued_before_the_cache_is_cleared_is_not_written_after() {
        let root = std::env::temp_dir().join(format!("aurora-far-clear-{}", uuid::Uuid::new_v4()));
        let cache = crate::cache::DiskCache::new(root.clone(), 100);
        let file = path(&root, "agni", (1000, 1001), "survey");
        assert!(write_kept(&file, queue(&file), b"old").expect("written"));
        let (late, elsewhere) = (queue(&file), root.with_extension("other").join("terrain/x.survey"));
        let other = queue(&elsewhere);
        cache.clear();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while cache.is_clearing() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(!file.exists(), "deleted with the cache");
        assert!(!write_kept(&file, late, b"old").expect("left"), "queued before the clear");
        assert!(!file.exists());
        assert_eq!(cleared(&elsewhere), other.cleared, "another cache is not concerned");
        assert!(write_kept(&file, queue(&file), b"new").expect("written"), "seen again since");
        assert!(file.exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_region_s_heights_come_back_from_their_file() {
        let h = hills();
        assert!((h.at(0, 0) - 20.0).abs() < 0.002);
        assert!((h.at(32, 0) - 68.0).abs() < 0.002);
        assert!((h.at(0, 32) - 4.0).abs() < 0.002);
        let data = h.encode(hash(b"agni", 0), handle((1000, 1001)));
        assert_eq!(data.len(), HEADER + SAMPLES * SAMPLES * 2);
        assert_eq!(RegionHeights::decode(&data, hash(b"agni", 0), handle((1000, 1001))), Some(h));
    }

    #[test]
    fn another_region_grid_or_version_or_a_damaged_file_is_a_miss() {
        let data = hills().encode(hash(b"agni", 0), handle((1000, 1001)));
        assert_eq!(RegionHeights::decode(&data, hash(b"agni", 0), handle((1001, 1000))), None);
        assert_eq!(RegionHeights::decode(&data, hash(b"aditi", 0), handle((1000, 1001))), None);
        assert_eq!(
            RegionHeights::decode(&data[..data.len() - 1], hash(b"agni", 0), handle((1000, 1001))),
            None
        );
        assert_eq!(RegionHeights::decode(&[], hash(b"agni", 0), handle((1000, 1001))), None);
        let mut newer = data.clone();
        newer[4] = VERSION as u8 + 1;
        assert_eq!(RegionHeights::decode(&newer, hash(b"agni", 0), handle((1000, 1001))), None);
        let mut broken = data;
        let water = HEADER - 12;
        broken[water..water + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(RegionHeights::decode(&broken, hash(b"agni", 0), handle((1000, 1001))), None);
    }

    #[test]
    fn only_a_whole_region_of_256_m_is_kept() {
        let mut land = Heightmap::new(256, 256);
        land.heights.fill(33.0);
        assert!(RegionHeights::of_region(&land, 20.0, 0).is_none(), "nothing received");
        land.patch_received.fill(true);
        let h = RegionHeights::of_region(&land, 20.0, 0).expect("whole");
        assert!((h.at(16, 16) - 33.0).abs() < 1e-3);
        let mut wide = Heightmap::new(512, 512);
        wide.patch_received.fill(true);
        assert!(RegionHeights::of_region(&wide, 20.0, 0).is_none());
        land.heights[0] = f32::NAN;
        assert!(RegionHeights::of_region(&land, 20.0, 0).is_none());
    }

    #[test]
    fn the_store_keeps_each_grid_apart_and_counts_the_changes() {
        let mut store = Store::<RegionHeights>::new(None);
        assert!(store.set_grid("agni"));
        assert!(!store.set_grid("agni"));
        assert!(store.on_grid("agni") && !store.on_grid("aditi"));
        assert_eq!(store.get((1, 2)), Some(None), "never seen");
        let before = store.generation;
        store.put((1, 2), hills());
        assert!(store.generation > before);
        let same = store.generation;
        store.put((1, 2), hills());
        assert_eq!(store.generation, same, "the same land changes nothing");
        assert!(store.get((1, 2)).flatten().is_some());
        assert!(store.set_grid("aditi"));
        assert_eq!(store.get((1, 2)), Some(None));
    }

    #[test]
    fn the_area_s_sea_level_is_the_one_most_regions_share() {
        // a dam's lake among the sea's regions
        let levels = [20.0, 20.02, 19.98, 40.0, 40.0, 20.0];
        assert_eq!(most_shared(levels.into_iter(), 40.0), Some(20.0));
        // as many each side: the agent region's, or the nearest to it
        assert_eq!(most_shared([20.0, 35.0].into_iter(), 35.0), Some(35.0));
        assert_eq!(most_shared([20.0, 35.0].into_iter(), 22.0), Some(20.0));
        assert_eq!(most_shared([f32::NAN].into_iter(), 20.0), None);
        assert_eq!(most_shared(std::iter::empty(), 20.0), None);
        // a lake only over the sea, by more than a few centimetres
        let lake = RegionHeights::new(&[30.0; SAMPLES * SAMPLES], 40.0, 0).expect("heights");
        assert_eq!(lake.lake(20.0), Some(40.0));
        assert_eq!(lake.lake(39.8), None);
        assert_eq!(lake.lake(45.0), None);
    }

    #[test]
    fn void_water_follows_the_region_not_the_shared_sea() {
        // the area's sea stays the shared one for the far land's patches
        let region = 40.0;
        let sea = most_shared([20.0, 20.02, 19.98, 40.0, 40.0, 20.0].into_iter(), region).expect("shared sea");
        assert_eq!(sea, 20.0);
        // the void water joins the agent region's water at an edge
        assert_eq!(void_water_height(region, sea), region);
        assert_eq!(void_water_height(20.0, sea), 20.0);
        assert_ne!(void_water_height(region, sea), sea);
    }

    #[test]
    fn files_are_named_by_grid_and_region() {
        let dir = Path::new("store");
        assert_ne!(path(dir, "agni", (1, 2), "far"), path(dir, "agni", (2, 1), "far"));
        assert_ne!(path(dir, "agni", (1, 2), "far"), path(dir, "aditi", (1, 2), "far"));
        assert_eq!(path(dir, "agni", (1, 2), "far"), path(dir, "agni", (1, 2), "far"));
        assert_ne!(path(dir, "agni", (1, 2), "far"), path(dir, "agni", (1, 2), "survey"));
    }
}
