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

    fn encode(&self, grid: &str, cell: Cell) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER + self.samples.len() * 2);
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&(SAMPLES as u16).to_le_bytes());
        out.extend_from_slice(&hash(grid.as_bytes(), 0).to_le_bytes());
        out.extend_from_slice(&handle(cell).to_le_bytes());
        out.extend_from_slice(&self.seen.to_le_bytes());
        for v in [self.water, self.min, self.max] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for s in &self.samples {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    /// None for another version, another region or damaged data.
    fn decode(data: &[u8], grid: &str, cell: Cell) -> Option<RegionHeights> {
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
        if u64_of(take(8)?)? != hash(grid.as_bytes(), 0) || u64_of(take(8)?)? != handle(cell) {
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
}

fn handle(cell: Cell) -> u64 {
    aurora_net::origin_to_handle(cell.0 * 256, cell.1 * 256)
}

/// FNV-1a.
fn hash(data: &[u8], seed: u64) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325 ^ seed, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// The cache file of a region: the store's names come from ids, so grid and
/// region make one.
fn path(dir: &Path, grid: &str, cell: Cell) -> PathBuf {
    let mut name = grid.as_bytes().to_vec();
    name.extend_from_slice(&handle(cell).to_le_bytes());
    let id = u128::from(hash(&name, 0)) << 64 | u128::from(hash(&name, 0x5eed));
    crate::cache::path(dir, "terrain", &uuid::Uuid::from_u128(id), "far")
}

enum Entry {
    Loading,
    Loaded(Option<Arc<RegionHeights>>),
}

type Read = (u64, Vec<(Cell, Option<RegionHeights>)>);

/// The heights known this session, read from the cache when first wanted.
pub struct Store {
    grid: String,
    /// None: nothing is read nor written (the demo).
    dir: Option<PathBuf>,
    cells: HashMap<Cell, Entry>,
    wanted: Vec<Cell>,
    /// Raised by a change of grid: what was read for another is dropped.
    epoch: u64,
    /// Raised at each change of a region's heights.
    pub generation: u64,
    tx: crossbeam_channel::Sender<Read>,
    rx: crossbeam_channel::Receiver<Read>,
}

impl Store {
    pub fn new(dir: Option<PathBuf>) -> Store {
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

    /// The heights of a region, None while they are read; Some(None): never seen.
    pub fn get(&mut self, cell: Cell) -> Option<Option<Arc<RegionHeights>>> {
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

    /// What has been read, and the next batch sent. Once a frame.
    pub fn update(&mut self) {
        while let Ok((epoch, read)) = self.rx.try_recv() {
            if epoch != self.epoch {
                continue;
            }
            for (cell, heights) in read {
                // (a region that came meanwhile is the newer one)
                if matches!(self.cells.get(&cell), Some(Entry::Loading)) {
                    self.generation += u64::from(heights.is_some());
                    self.cells.insert(cell, Entry::Loaded(heights.map(Arc::new)));
                }
            }
        }
        let Some(dir) = self.dir.clone().filter(|_| !self.wanted.is_empty()) else {
            return;
        };
        let batch: Vec<Cell> = self.wanted.drain(..self.wanted.len().min(BATCH)).collect();
        let (grid, epoch, tx) = (self.grid.clone(), self.epoch, self.tx.clone());
        rayon::spawn(move || {
            let read = batch
                .into_iter()
                .map(|cell| {
                    let heights = crate::cache::read_touch(path(&dir, &grid, cell))
                        .ok()
                        .and_then(|data| RegionHeights::decode(&data, &grid, cell));
                    (cell, heights)
                })
                .collect();
            let _ = tx.send((epoch, read));
        });
    }

    /// A region's land as it is now: kept, and written in the background.
    pub fn put(&mut self, cell: Cell, heights: RegionHeights) {
        if let Some(dir) = &self.dir {
            let (file, data) = (path(dir, &self.grid, cell), heights.encode(&self.grid, cell));
            rayon::spawn(move || {
                if let Err(e) = crate::cache::write(&file, &data) {
                    log::debug!("far terrain: heights not kept: {e}");
                }
            });
        }
        let same = matches!(self.cells.get(&cell), Some(Entry::Loaded(Some(old))) if old.samples == heights.samples && old.min == heights.min && old.max == heights.max);
        self.cells.insert(cell, Entry::Loaded(Some(Arc::new(heights))));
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
    fn a_region_s_heights_come_back_from_their_file() {
        let h = hills();
        assert!((h.at(0, 0) - 20.0).abs() < 0.002);
        assert!((h.at(32, 0) - 68.0).abs() < 0.002);
        assert!((h.at(0, 32) - 4.0).abs() < 0.002);
        let data = h.encode("agni", (1000, 1001));
        assert_eq!(data.len(), HEADER + SAMPLES * SAMPLES * 2);
        assert_eq!(RegionHeights::decode(&data, "agni", (1000, 1001)), Some(h));
    }

    #[test]
    fn another_region_grid_or_version_or_a_damaged_file_is_a_miss() {
        let data = hills().encode("agni", (1000, 1001));
        assert_eq!(RegionHeights::decode(&data, "agni", (1001, 1000)), None);
        assert_eq!(RegionHeights::decode(&data, "aditi", (1000, 1001)), None);
        assert_eq!(RegionHeights::decode(&data[..data.len() - 1], "agni", (1000, 1001)), None);
        assert_eq!(RegionHeights::decode(&[], "agni", (1000, 1001)), None);
        let mut newer = data.clone();
        newer[4] = VERSION as u8 + 1;
        assert_eq!(RegionHeights::decode(&newer, "agni", (1000, 1001)), None);
        let mut broken = data;
        let water = HEADER - 12;
        broken[water..water + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        assert_eq!(RegionHeights::decode(&broken, "agni", (1000, 1001)), None);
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
        let mut store = Store::new(None);
        assert!(store.set_grid("agni"));
        assert!(!store.set_grid("agni"));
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
    fn files_are_named_by_grid_and_region() {
        let dir = Path::new("store");
        assert_ne!(path(dir, "agni", (1, 2)), path(dir, "agni", (2, 1)));
        assert_ne!(path(dir, "agni", (1, 2)), path(dir, "aditi", (1, 2)));
        assert_eq!(path(dir, "agni", (1, 2)), path(dir, "agni", (1, 2)));
    }
}
