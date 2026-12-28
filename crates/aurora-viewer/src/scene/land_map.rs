//! One coarse map of the land round the camera, out to about a kilometre:
//! the lowest and the highest ground of each 16 m cell, from the connected
//! regions' land and, past them, from the heights Far Terrain kept, or, of
//! a region never visited, from the land it draws there (flat, told from the
//! sea by the map picture).
//!
//! Two things read it:
//! - the far sea (water_far.rs): the waves calm towards distant shores and
//!   behind distant land, instead of running over it as open sea;
//! - the water's draws (water.rs): a patch wholly under land that is drawn
//!   is not drawn.
//!
//! Aurora's own: the Second Life viewer's flat water lies under all the
//! land, drawn whether it shows or not.

use crate::far_terrain::heights::{Cell, RegionHeights, SAMPLES, STEP};
use crate::world::World;
use crate::world::terrain::Heightmap;
use aurora_render::far_terrain::FarPatch;
use glam::{Vec2, Vec3};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The side of a cell (m): a patch of a region's land.
pub const CELL: f32 = 16.0;
/// Cells along a 256 m block's side, and blocks along the map's.
const ACROSS: usize = 16;
const BLOCKS: usize = 8;
/// Cells along the map's side.
pub const SIDE: usize = ACROSS * BLOCKS;
/// The map's side (m).
pub const EXTENT: f32 = SIDE as f32 * CELL;
/// How far past the middle of its two middle blocks (m) the camera goes
/// before the map follows it.
const HOLD: f32 = 128.0 + 40.0;
/// How long a region's land is waited for as a whole, as the sea round the
/// camera does (water_land.rs `WHOLE_WAIT`).
const WHOLE_WAIT: Duration = Duration::from_secs(12);
/// Blocks read again in one frame at most (some 0.1 ms each).
const PER_FRAME: usize = 4;

/// How far over the water (m) the lowest land about must be for the water
/// under it to be left out: more than the swash runs up (1.6 m) and than the
/// far land's coarser triangles stray from the heights here.
const OVER: f32 = 3.0;
/// How many cells around count as "about": the waves lean over their
/// crests by some metres, and the far land's points are up to 64 m apart.
const ABOUT: usize = 3;

/// Of a region never visited, ground that far under the water (m) is not
/// taken: the far land gives its sea a depth of its own (build.rs `SEA`),
/// where the waves are the open sea's.
const GUESSED: f32 = 5.0;

/// A step (m) between two cells side by side that is no slope: they share
/// their border's points, unless two sheets of land meet there.
const SEAM: f32 = 1.0;

/// A cell's lowest and highest ground; None: not known.
type Ground = Option<[f32; 2]>;

/// What a block was read from.
#[derive(Clone, Default)]
struct Source {
    /// The connected region over it: its handle, its land's revision.
    live: Option<(u64, u64)>,
    saved: Option<Arc<RegionHeights>>,
    /// With neither, the far land drawn over it: its side (m), its id, and
    /// the water's height it was read by (its bits).
    drawn: Option<(u32, u64, u32)>,
}

impl Source {
    fn same(&self, other: &Source) -> bool {
        let saved = match (&self.saved, &other.saved) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        saved && self.live == other.live && self.drawn == other.drawn
    }
}

struct Block {
    source: Source,
    cells: Vec<Ground>,
    guessed: Option<Arc<RegionHeights>>,
}

/// The map as it is now (`LandMap::land`).
#[derive(Clone)]
pub struct Land {
    /// Its south-west block, in 256 m squares of the grid (below 0 at the
    /// grid's edge).
    pub corner: (i64, i64),
    /// Row by row from the south-west.
    pub cells: Arc<[Ground]>,
    /// Each block's water height.
    pub levels: [f32; BLOCKS * BLOCKS],
    /// The land Far Terrain draws of the blocks never visited (every 8 m,
    /// for the sea near us: water_land.rs).
    pub guessed: Arc<[Option<Arc<RegionHeights>>]>,
    /// Another number each time anything in it changes.
    pub version: u64,
}

impl Land {
    /// Its corner in the world's coordinates, our region being at `main`
    /// (m on the grid).
    pub fn origin(&self, main: (u32, u32)) -> Vec2 {
        Vec2::new(
            (self.corner.0 * 256 - i64::from(main.0)) as f32,
            (self.corner.1 * 256 - i64::from(main.1)) as f32,
        )
    }

    /// The ground of the cell at `at` (the world's coordinates).
    pub fn ground(&self, main: (u32, u32), at: Vec2) -> Ground {
        let cell = ((at - self.origin(main)) / CELL).floor();
        let inside = cell.cmpge(Vec2::ZERO).all() && cell.cmplt(Vec2::splat(SIDE as f32)).all();
        inside.then(|| self.cells[cell.y as usize * SIDE + cell.x as usize]).flatten()
    }

    /// The height of the land Far Terrain draws at `at` (the world's
    /// coordinates), of a region never visited.
    pub fn guessed(&self, main: (u32, u32), at: Vec2) -> Option<f32> {
        let from = at - self.origin(main);
        let block = (from / 256.0).floor();
        let inside = block.cmpge(Vec2::ZERO).all() && block.cmplt(Vec2::splat(BLOCKS as f32)).all();
        let heights = inside.then(|| self.guessed[block.y as usize * BLOCKS + block.x as usize].as_ref())??;
        let p = from - block * 256.0;
        Some(heights.between(p.x, p.y))
    }

    /// The water's height over cell `i`.
    fn level(&self, i: usize) -> f32 {
        self.levels[i / SIDE / ACROSS * BLOCKS + i % SIDE / ACROSS]
    }

    /// How deep the water is over each cell's highest ground (m), None
    /// where the ground is not known.
    pub fn depths(&self) -> Vec<Option<f32>> {
        (0..SIDE * SIDE)
            .map(|i| self.cells[i].map(|[_, high]| self.level(i) - high))
            .collect()
    }
}

/// The map, kept up to date once a frame.
#[derive(Default)]
pub struct LandMap {
    blocks: HashMap<(i64, i64), Block>,
    /// The regions whose land has not all come, and since when.
    coming: HashMap<u64, Instant>,
    land: Option<Land>,
    /// Something changed, and the rest of it is still to be read.
    stale: bool,
    version: u64,
}

impl LandMap {
    pub fn land(&self) -> Option<&Land> {
        self.land.as_ref()
    }

    /// Takes in what came since the last frame. `saved`: the heights Far
    /// Terrain kept of the regions around; `far`: the land it drew last;
    /// `void`: the water's height out of the connected regions.
    pub fn update(
        &mut self,
        world: &World,
        eye: Vec2,
        saved: &[(Cell, Arc<RegionHeights>)],
        far: Option<&FarDrawn>,
        void: f32,
        now: Instant,
    ) {
        let Some(main) = world.main_origin().filter(|_| eye.is_finite()) else {
            *self = LandMap {
                version: self.version,
                ..Default::default()
            };
            return;
        };
        let corner = place(self.land.as_ref().map(|l| l.corner), main, eye);
        let inside = |b: (i64, i64)| {
            let side = BLOCKS as i64;
            (corner.0..corner.0 + side).contains(&b.0) && (corner.1..corner.1 + side).contains(&b.1)
        };
        let mut changed = self.land.as_ref().is_none_or(|l| l.corner != corner);
        if changed {
            self.blocks.retain(|b, _| inside(*b));
        }
        // the connected regions, those whose land counts
        let mut sources: HashMap<(i64, i64), Source> = HashMap::new();
        let mut levels = [void; BLOCKS * BLOCKS];
        // the blocks taken with patches still missing
        let mut partial: HashSet<(i64, i64)> = HashSet::new();
        self.coming.retain(|handle, _| world.regions.contains_key(handle));
        for region in world.regions.values() {
            let map = &region.heightmap;
            let (x, y) = aurora_net::handle_to_origin(region.handle);
            let at = (i64::from(x / 256), i64::from(y / 256));
            let blocks = (0..i64::from(map.size_y / 256).max(1))
                .flat_map(|j| (0..i64::from(map.size_x / 256).max(1)).map(move |i| (at.0 + i, at.1 + j)))
                .filter(|b| inside(*b));
            let mut blocks = blocks.peekable();
            if blocks.peek().is_none() {
                continue;
            }
            let whole = map.patch_received.iter().all(|p| *p);
            let taken = if whole {
                self.coming.remove(&region.handle);
                true
            } else {
                // (all together once the last patch is there, not a change
                // at each; one lost on the way hides the others for a while)
                let since = *self.coming.entry(region.handle).or_insert(now);
                now.saturating_duration_since(since) > WHOLE_WAIT
            };
            for b in blocks {
                if let Some(info) = &region.info {
                    levels[(b.1 - corner.1) as usize * BLOCKS + (b.0 - corner.0) as usize] = info.water_height;
                }
                if taken {
                    sources.entry(b).or_default().live = Some((region.handle, region.terrain_revision));
                    if !whole {
                        partial.insert(b);
                    }
                }
            }
        }
        for (cell, heights) in saved {
            let b = (i64::from(cell.0), i64::from(cell.1));
            if inside(b) {
                sources.entry(b).or_default().saved = Some(heights.clone());
            }
        }
        // the far land of the others, and under the patches still missing:
        // the finest seen of each, whatever patches the camera's way splits
        // and joins
        let known: HashSet<(i64, i64)> = sources
            .iter()
            .filter(|(b, s)| s.saved.is_some() || !partial.contains(b))
            .map(|(b, _)| *b)
            .collect();
        let mut squares: HashMap<(i64, i64), &FarSquare> = HashMap::new();
        for d in far.filter(|f| f.main == main).iter().flat_map(|f| &f.squares) {
            let from = d.block(main);
            let side = (d.size / 256.0).round() as i64;
            let across = |from: i64, corner: i64| from.max(corner)..(from + side).min(corner + BLOCKS as i64);
            for b in across(from.1, corner.1).flat_map(|y| across(from.0, corner.0).map(move |x| (x, y))) {
                if !known.contains(&b) && squares.get(&b).is_none_or(|s| s.size > d.size) {
                    squares.insert(b, d);
                }
            }
        }
        let level = |b: &(i64, i64)| levels[(b.1 - corner.1) as usize * BLOCKS + (b.0 - corner.0) as usize];
        if far.is_some() {
            for (b, block) in &self.blocks {
                let still = block.source.drawn.is_some_and(|(.., by)| inside(*b) && by == level(b).to_bits());
                if still && !known.contains(b) {
                    sources.entry(*b).or_default().drawn = block.source.drawn;
                }
            }
        }
        for (b, d) in &squares {
            let source = sources.entry(*b).or_default();
            let size = d.size as u32;
            // (all sea: perhaps made without its picture)
            let sea = || self.blocks.get(b).is_some_and(|k| k.cells.iter().all(Option::is_none));
            if source.drawn.is_none_or(|(was, ..)| size <= was) || sea() {
                source.drawn = Some((size, d.patch.id, level(b).to_bits()));
            }
        }
        let gone = self.blocks.len();
        self.blocks.retain(|b, _| sources.contains_key(b));
        changed |= self.blocks.len() != gone;
        let mut left = PER_FRAME;
        let mut more = false;
        for (b, source) in sources {
            if self.blocks.get(&b).is_some_and(|k| k.source.same(&source)) {
                continue;
            }
            if left == 0 {
                more = true;
                break;
            }
            left -= 1;
            // (not drawn now: as it was, more of its real land having come)
            let guessed = source.drawn.and_then(|(_, id, _)| match squares.get(&b) {
                Some(d) if d.patch.id == id => drawn_heights(d, d.block(main), b, level(&b)).map(Arc::new),
                _ => self.blocks.get(&b).and_then(|k| k.guessed.clone()),
            });
            let mut cells = match (&source.saved, &guessed) {
                (Some(heights), _) => of_saved(heights),
                // (its sea but by the shore left out)
                (None, Some(heights)) => of_saved(heights)
                    .into_iter()
                    .map(|c| c.filter(|[_, high]| *high > level(&b) - GUESSED))
                    .collect(),
                (None, None) => vec![None; ACROSS * ACROSS],
            };
            if let Some((handle, _)) = source.live
                && let Some(region) = world.regions.get(&handle)
            {
                let (x, y) = aurora_net::handle_to_origin(handle);
                let from = ((b.0 - i64::from(x / 256)) as u32 * 256, (b.1 - i64::from(y / 256)) as u32 * 256);
                for (cell, real) in cells.iter_mut().zip(of_region(&region.heightmap, from)) {
                    *cell = real.or(*cell);
                }
            }
            changed |= self.blocks.get(&b).is_none_or(|k| k.cells != cells || k.guessed != guessed);
            self.blocks.insert(b, Block { source, cells, guessed });
        }
        changed |= self.stale || self.land.as_ref().is_none_or(|l| l.levels != levels);
        // (all of it at once: the far sea fades from one to the next)
        self.stale = changed && more;
        if !changed || more {
            return;
        }
        let mut cells = vec![None; SIDE * SIDE];
        let mut guessed = vec![None; BLOCKS * BLOCKS];
        for (b, block) in &self.blocks {
            guessed[(b.1 - corner.1) as usize * BLOCKS + (b.0 - corner.0) as usize].clone_from(&block.guessed);
            let (x, y) = ((b.0 - corner.0) as usize * ACROSS, (b.1 - corner.1) as usize * ACROSS);
            for (j, row) in block.cells.as_chunks::<ACROSS>().0.iter().enumerate() {
                let to = (y + j) * SIDE + x;
                cells[to..to + ACROSS].copy_from_slice(row);
            }
        }
        self.version += 1;
        self.land = Some(Land {
            corner,
            cells: cells.into(),
            guessed: guessed.into(),
            levels,
            version: self.version,
        });
    }
}

/// Where the map's south-west block is for a camera at `eye`: where it was
/// (`shown`) until the camera is well past its middle blocks.
fn place(shown: Option<(i64, i64)>, main: (u32, u32), eye: Vec2) -> (i64, i64) {
    let at = (f64::from(main.0) + f64::from(eye.x), f64::from(main.1) + f64::from(eye.y));
    let half = BLOCKS as i64 / 2;
    shown
        .filter(|c| {
            let off = |c: i64, at: f64| ((c + half) as f64 * 256.0 - at).abs() < f64::from(HOLD);
            off(c.0, at.0) && off(c.1, at.1)
        })
        .unwrap_or_else(|| ((at.0 / 256.0).round() as i64 - half, (at.1 / 256.0).round() as i64 - half))
}

/// A block's cells from the heights kept of its region.
fn of_saved(heights: &RegionHeights) -> Vec<Ground> {
    let per = CELL as usize / STEP as usize;
    (0..ACROSS * ACROSS)
        .map(|k| {
            let (i, j) = (k % ACROSS * per, k / ACROSS * per);
            let samples = (j..=j + per).flat_map(|j| (i..=i + per).map(move |i| (i.min(SAMPLES - 1), j.min(SAMPLES - 1))));
            range(samples.map(|(i, j)| heights.at(i, j)))
        })
        .collect()
}

/// The far land drawn over a block (`from`: the block of its south-west
/// corner), sea and all, as it is kept of a region visited.
fn drawn_heights(square: &FarSquare, from: (i64, i64), block: (i64, i64), level: f32) -> Option<RegionHeights> {
    let corner = Vec2::new((block.0 - from.0) as f32, (block.1 - from.1) as f32) * 256.0;
    let heights: Vec<f32> = (0..SAMPLES * SAMPLES)
        .map(|k| (corner + Vec2::new((k % SAMPLES) as f32, (k / SAMPLES) as f32) * STEP as f32) / square.size)
        .map(|p| square.patch.height(p.x, p.y))
        .collect();
    RegionHeights::new(&heights, level, 0)
}

/// A block's cells from its region's land (`from`: the block's corner in
/// it), None where a patch has not come.
fn of_region(map: &Heightmap, from: (u32, u32)) -> Vec<Ground> {
    let per = CELL as u32;
    (0..ACROSS * ACROSS)
        .map(|k| {
            let (x, y) = (from.0 + (k % ACROSS) as u32 * per, from.1 + (k / ACROSS) as u32 * per);
            map.received_height(x, y)?;
            // (its far edges are the next patches' first metre)
            range((y..=y + per).flat_map(|y| (x..=x + per).filter_map(move |x| map.received_height(x, y))))
        })
        .collect()
}

fn range(heights: impl Iterator<Item = f32>) -> Ground {
    heights
        .filter(|h| h.is_finite())
        .fold(None, |r: Ground, h| Some(r.map_or([h, h], |[lo, hi]| [lo.min(h), hi.max(h)])))
}

/// Who else draws the lists of the main view.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Views {
    /// The second camera window: it sees under the land from elsewhere, and
    /// has no far land.
    pub second: bool,
    /// A headset: its eyes have their far land apart, sent and drawn later
    /// than the window's. Only the real land hides anything there.
    pub headset: bool,
}

/// The far land a frame asked for.
#[derive(Clone, PartialEq)]
pub struct FarDrawn {
    pub squares: Vec<FarSquare>,
    /// Where our region was then (m on the grid).
    pub main: (u32, u32),
    /// The camera then, to 32 m, and how far from there the land is whole.
    pub eye: Vec3,
    pub whole: f32,
}

/// One of its patches: its south-west corner and side (m), and the chunks
/// it leaves to the real terrain.
#[derive(Clone)]
pub struct FarSquare {
    pub origin: Vec2,
    pub size: f32,
    pub real: Option<[u32; 2]>,
    pub patch: Arc<FarPatch>,
    /// Whether it was really drawn (`FarPatch::shown`).
    pub shown: bool,
}

impl PartialEq for FarSquare {
    fn eq(&self, other: &FarSquare) -> bool {
        let of = |s: &FarSquare| (s.origin, s.size, s.real, s.patch.id, s.shown);
        of(self) == of(other)
    }
}

impl FarSquare {
    /// The 256 m square of the grid at its south-west corner.
    fn block(&self, main: (u32, u32)) -> (i64, i64) {
        let on = |v: f32, main: u32| ((f64::from(v) + f64::from(main)) / 256.0).round() as i64;
        (on(self.origin.x, main.0), on(self.origin.y, main.1))
    }
}

impl FarDrawn {
    pub fn new(frame: &aurora_render::far_terrain::FarFrame, main: (u32, u32), eye: Vec3) -> FarDrawn {
        let square = |d: &aurora_render::far_terrain::FarDraw| FarSquare {
            origin: Vec2::from_array(d.origin),
            size: d.size,
            real: d.real,
            patch: d.patch.clone(),
            // (while its pipelines are made, or its patches sent a few a
            // frame, the water under them is all there is to see, and
            // without it the sky showed through)
            shown: d.patch.shown(),
        };
        FarDrawn {
            squares: frame.draws.iter().map(square).collect(),
            main,
            eye: (eye / 32.0).round() * 32.0,
            // (it is dithered out over its last part; and the camera is up
            // to 28 m from there, more by the next frame)
            whole: frame.reach - frame.fade - 64.0,
        }
    }
}

/// The lowest land drawn about each place, for the water under it, as seen
/// from one place: the land is a sheet with nothing at its edges, and where
/// it stops above the water (a region's edge over the void, land that has not
/// come, a hole in it) a camera sees in under it, however far. Water is
/// hidden only where the land goes on unbroken from the camera to it.
#[derive(Debug, Clone, PartialEq)]
pub struct Cover {
    pub origin: Vec2,
    /// Per cell the lowest ground over `ABOUT` cells around, below any water
    /// where some of it is not drawn or not known. Empty: nothing to hide
    /// water anywhere.
    lowest: Vec<f32>,
    /// Whether no such edge, nor a step between two sheets of it, is within
    /// `ABOUT` cells of each.
    unbroken: Vec<bool>,
    /// The camera, in cells of the map.
    eye: Vec2,
    /// How many of the map's cells are land drawn, and land high enough
    /// over the water to hide it (for the log).
    pub cells: [usize; 2],
}

impl Land {
    /// The cells whose land is drawn (`main`: our region on the grid).
    /// `real`: the chunks of terrain there are that hide what is under them,
    /// per 256 m square of the grid (`Scene::land_chunks`).
    pub fn drawn(&self, main: (u32, u32), real: &HashMap<Cell, [u32; 2]>, far: Option<&FarDrawn>) -> Vec<bool> {
        let origin = self.origin(main);
        let mut drawn = vec![false; SIDE * SIDE];
        // the far land first: it leaves their place to the real chunks
        if let Some(far) = far.filter(|f| f.main == main) {
            for d in far.squares.iter().filter(|d| d.shown) {
                let lo = ((d.origin - origin) / CELL).round();
                let hi = lo + Vec2::splat((d.size / CELL).round());
                let (lo, hi) = (
                    lo.clamp(Vec2::ZERO, Vec2::splat(SIDE as f32)).as_uvec2(),
                    hi.clamp(Vec2::ZERO, Vec2::splat(SIDE as f32)).as_uvec2(),
                );
                for y in lo.y..hi.y {
                    for x in lo.x..hi.x {
                        let middle = origin + (Vec2::new(x as f32, y as f32) + Vec2::splat(0.5)) * CELL;
                        // (it gives way there, whatever the real chunk is)
                        let left = d.real.is_some_and(|mask| has(mask, middle - d.origin));
                        // (its heights count: from high up it all fades out)
                        let k = y as usize * SIDE + x as usize;
                        let up = self.cells[k].map_or(0.0, |[low, high]| (far.eye.z - low).abs().max((far.eye.z - high).abs()));
                        if !left && middle.distance(far.eye.truncate()).hypot(up) < far.whole {
                            drawn[k] = true;
                        }
                    }
                }
            }
        }
        for (cell, mask) in real {
            let (x, y) = (i64::from(cell.0) - self.corner.0, i64::from(cell.1) - self.corner.1);
            let side = BLOCKS as i64;
            if !(0..side).contains(&x) || !(0..side).contains(&y) {
                continue;
            }
            for k in 0..ACROSS * ACROSS {
                let (i, j) = (k % ACROSS, k / ACROSS);
                if has(*mask, (Vec2::new(i as f32, j as f32) + Vec2::splat(0.5)) * CELL) {
                    drawn[(y as usize * ACROSS + j) * SIDE + x as usize * ACROSS + i] = true;
                }
            }
        }
        drawn
    }
}

impl Cover {
    /// `drawn`: `Land::drawn`'s; `eye`: the camera, over the ground (to a
    /// cell: `ABOUT` leaves room for it).
    pub fn new(land: &Land, main: (u32, u32), drawn: &[bool], eye: Vec2) -> Cover {
        let low: Vec<f32> = land
            .cells
            .iter()
            .zip(drawn)
            .map(|(ground, drawn)| ground.filter(|_| *drawn).map_or(f32::NEG_INFINITY, |[low, _]| low))
            .collect();
        let origin = land.origin(main);
        let eye = (eye - origin) / CELL;
        let over = |by: f32| low.iter().enumerate().filter(|(i, low)| **low > land.level(*i) + by).count();
        let cells = [over(0.0), over(OVER)];
        // (out at sea: no land about to hide any of it, nothing to look for)
        if cells[1] == 0 {
            return Cover {
                origin,
                lowest: Vec::new(),
                unbroken: Vec::new(),
                eye,
                cells,
            };
        }
        // (land not drawn that lies under the water, the sea bed far out:
        // the land by it goes down to it, no edge over the water)
        // (and land over the water that ends in a step beside lower land: two
        // sheets that do not meet, a region's real land and the far sea bed)
        let steps = |i: usize| {
            let Some([low, _]) = land.cells[i].filter(|[low, _]| drawn[i] && *low > land.level(i)) else {
                return false;
            };
            let (x, y) = (i % SIDE, i / SIDE);
            let beside = [
                (x > 0).then(|| i - 1),
                (x + 1 < SIDE).then_some(i + 1),
                (y > 0).then(|| i - SIDE),
                (y + 1 < SIDE).then_some(i + SIDE),
            ];
            let mut beside = beside.into_iter().flatten();
            beside.any(|n| land.cells[n].is_none_or(|[_, high]| high < low - SEAM))
        };
        let whole: Vec<f32> = (0..SIDE * SIDE)
            .map(|i| f32::from((drawn[i] || land.cells[i].is_some_and(|[_, high]| high < land.level(i))) && !steps(i)))
            .collect();
        Cover {
            origin,
            lowest: lowest_about(&low),
            unbroken: lowest_about(&whole).into_iter().map(|w| w > 0.0).collect(),
            eye,
            cells,
        }
    }

    /// Whether water `level` high is hidden under the land all over the
    /// rectangle from `at`, `size` m (64 at most: `ABOUT` cells about the
    /// line to its middle take in all of it).
    pub fn hides(&self, at: Vec2, size: Vec2, level: f32) -> bool {
        if self.lowest.is_empty() {
            return false;
        }
        let lo = ((at - self.origin) / CELL + Vec2::splat(1e-3)).floor();
        let hi = ((at + size - self.origin) / CELL - Vec2::splat(1e-3)).floor();
        if lo.cmplt(Vec2::ZERO).any() || hi.cmpge(Vec2::splat(SIDE as f32)).any() || !(lo.is_finite() && hi.is_finite()) {
            return false;
        }
        let (lo, hi) = (lo.as_uvec2(), hi.as_uvec2());
        (lo.y..=hi.y).all(|y| (lo.x..=hi.x).all(|x| self.lowest[y as usize * SIDE + x as usize] > level + OVER))
            && self.unbroken_to((at + size * 0.5 - self.origin) / CELL)
    }

    /// Whether the land goes on from the camera to `to` (cells).
    fn unbroken_to(&self, to: Vec2) -> bool {
        let way = to - self.eye;
        let steps = way.abs().max_element().ceil();
        // (also false for what is not a number)
        let inside = |p: Vec2| p.cmpge(Vec2::ZERO).all() && p.cmplt(Vec2::splat(SIDE as f32)).all();
        inside(self.eye)
            && inside(to)
            && (0..=steps as usize).all(|i| {
                let p = self.eye + way * (i as f32 / steps.max(1.0));
                self.unbroken[p.y as usize * SIDE + p.x as usize]
            })
    }
}

/// Whether the 8 x 8 chunks of `mask` have the one at `p` (m from their
/// region's corner).
fn has(mask: [u32; 2], p: Vec2) -> bool {
    let bit = (p.y / 32.0) as usize * 8 + (p.x / 32.0) as usize;
    bit < 64 && mask[bit / 32] & (1 << (bit % 32)) != 0
}

/// Each cell's lowest value over `ABOUT` cells around; past the map, none.
fn lowest_about(values: &[f32]) -> Vec<f32> {
    let pass = |src: &[f32], step: usize, along: &dyn Fn(usize) -> usize| -> Vec<f32> {
        (0..SIDE * SIDE)
            .map(|i| {
                let k = along(i);
                if k < ABOUT || k + ABOUT >= SIDE {
                    return f32::NEG_INFINITY;
                }
                (0..=2 * ABOUT)
                    .map(|o| src[i + o * step - ABOUT * step])
                    .fold(f32::INFINITY, f32::min)
            })
            .collect()
    };
    let rows = pass(values, 1, &|i| i % SIDE);
    pass(&rows, SIDE, &|i| i / SIDE)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    const WATER: f32 = 20.0;
    const MAIN: (u32, u32) = (256_000, 256_000);

    /// A map round `MAIN`'s region, its ground `at` (m from the region's
    /// corner) all known.
    pub fn land(at: impl Fn(Vec2) -> f32) -> Land {
        let corner = (1000 - 3, 1000 - 3);
        let origin = Vec2::splat(-768.0);
        let cells: Vec<Ground> = (0..SIDE * SIDE)
            .map(|i| {
                let h = at(origin + (Vec2::new((i % SIDE) as f32, (i / SIDE) as f32) + Vec2::splat(0.5)) * CELL);
                Some([h, h])
            })
            .collect();
        Land {
            corner,
            cells: cells.into(),
            levels: [WATER; BLOCKS * BLOCKS],
            guessed: vec![None; BLOCKS * BLOCKS].into(),
            version: 1,
        }
    }

    /// `land`, none of its regions ever visited.
    pub fn never_visited(at: impl Fn(Vec2) -> f32) -> Land {
        let mut land = land(&at);
        let heights = |b: usize| {
            let corner = Vec2::splat(-768.0) + Vec2::new((b % BLOCKS) as f32, (b / BLOCKS) as f32) * 256.0;
            let heights: Vec<f32> = (0..SAMPLES * SAMPLES)
                .map(|k| at(corner + Vec2::new((k % SAMPLES) as f32, (k / SAMPLES) as f32) * STEP as f32))
                .collect();
            RegionHeights::new(&heights, WATER, 0).map(Arc::new)
        };
        land.guessed = (0..BLOCKS * BLOCKS).map(heights).collect();
        land
    }

    fn world() -> World {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.apply(aurora_net::NetEvent::MainRegionChanged {
            handle: (u64::from(MAIN.0) << 32) | u64::from(MAIN.1),
        });
        world
    }

    fn kept(height: f32) -> Arc<RegionHeights> {
        Arc::new(RegionHeights::new(&[height; SAMPLES * SAMPLES], WATER, 0).expect("heights"))
    }

    fn at(land: &Land, p: Vec2) -> Ground {
        let c = ((p - land.origin(MAIN)) / CELL).as_uvec2();
        land.cells[c.y as usize * SIDE + c.x as usize]
    }

    /// The heights kept stand for a region until its own land is whole.
    #[test]
    fn the_real_land_takes_the_place_of_the_land_kept() {
        let (mut world, mut map) = (world(), LandMap::default());
        let (eye, now) = (Vec2::splat(100.0), Instant::now());
        let saved = vec![((1000, 1000), kept(31.0)), ((1002, 999), kept(25.0)), ((1200, 1000), kept(90.0))];
        map.update(&world, eye, &saved, None, WATER, now);
        let land = map.land().expect("map").clone();
        assert_eq!(at(&land, eye).map(|g| g[1].round()), Some(31.0));
        assert_eq!(
            at(&land, Vec2::new(600.0, -100.0)).map(|g| g[0].round()),
            Some(25.0),
            "two regions off"
        );
        assert_eq!(at(&land, Vec2::new(300.0, 100.0)), None, "never seen");
        // nothing new: the same map
        map.update(&world, eye, &saved, None, WATER, now);
        assert_eq!(map.land().expect("map").version, land.version);
        // half of its land, then all of it
        let patches = |world: &mut World, from: u32, to: u32| {
            let patches = (from..to).map(|i| aurora_net::terrain::TerrainPatch {
                x: i % 16,
                y: i / 16,
                size: 16,
                heights: vec![27.0; 256],
            });
            let handle = world.main_region.expect("region");
            world.apply(aurora_net::NetEvent::Terrain {
                handle,
                patches: patches.collect(),
            });
        };
        patches(&mut world, 0, 128);
        map.update(&world, eye, &saved, None, WATER, now);
        assert_eq!(map.land().expect("map").version, land.version, "not at each patch");
        patches(&mut world, 128, 256);
        map.update(&world, eye, &saved, None, WATER, now);
        assert_eq!(at(map.land().expect("map"), eye), Some([27.0, 27.0]));
        // the region forgotten: its land goes from the map
        map.update(&world, eye, &[], None, WATER, now);
        assert_eq!(at(map.land().expect("map"), Vec2::new(600.0, -100.0)), None);
    }

    /// The map follows the camera by whole regions, and not back and forth
    /// over a line.
    #[test]
    fn the_map_follows_the_camera_once_well_past_its_middle() {
        let first = place(None, MAIN, Vec2::splat(100.0));
        assert_eq!(first, (996, 996));
        let near = |x: f32| place(Some(first), MAIN, Vec2::new(x, 100.0));
        assert_eq!(near(-100.0), first);
        assert_eq!(near(160.0), first);
        assert_eq!(near(180.0), (997, 996));
        // nowhere near the edge from there
        const { assert!(EXTENT * 0.5 - HOLD > 850.0) };
    }

    /// A patch of the far land, its ground `at` (share of its sides).
    fn patch(at: impl Fn(Vec2) -> f32) -> Arc<FarPatch> {
        use aurora_render::far_terrain::{KEPT, PICTURE, SIDE as POINTS};
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        static BLANK: std::sync::OnceLock<aurora_render::bc7::Chain> = std::sync::OnceLock::new();
        let blank = BLANK.get_or_init(|| {
            let pixels = vec![255; (PICTURE * PICTURE * 4) as usize];
            aurora_render::bc7::encode_opaque(&aurora_render::build_mips(PICTURE, PICTURE, pixels, u32::MAX))
        });
        let heights = (0..KEPT * KEPT)
            .map(|k| at((Vec2::new((k % KEPT) as f32, (k / KEPT) as f32) - 1.0) / (POINTS - 1) as f32))
            .collect();
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Arc::new(FarPatch::new(id, heights, blank.clone(), Vec::new()).expect("patch"))
    }

    /// Of a region never visited, the land the far terrain draws stands,
    /// not the depth it gives the sea there.
    #[test]
    fn the_land_drawn_stands_for_a_region_never_visited() {
        let (world, mut map) = (world(), LandMap::default());
        let (eye, now) = (Vec2::splat(100.0), Instant::now());
        // its west half land, 2.5 m over the water
        let guess = || patch(|p| if p.x < 0.5 { WATER + 2.5 } else { WATER - 8.0 });
        let far = |origin: Vec2, size: f32, patch: Arc<FarPatch>| FarDrawn {
            squares: vec![FarSquare {
                origin,
                size,
                real: None,
                patch,
                shown: false,
            }],
            main: MAIN,
            eye: Vec3::ZERO,
            whole: 4000.0,
        };
        let saved = vec![((1002, 1000), kept(25.0))];
        let near = far(Vec2::new(256.0, 0.0), 256.0, guess());
        map.update(&world, eye, &saved, Some(&near), WATER, now);
        let first = map.land().expect("map").clone();
        assert_eq!(at(&first, Vec2::new(300.0, 100.0)), Some([WATER + 2.5; 2]));
        assert_eq!(at(&first, Vec2::new(480.0, 100.0)), None, "its sea: the open one");
        // joined into a larger patch: what was seen finer stays, and the
        // others under it come, but for the land kept
        let wide = far(Vec2::new(0.0, 0.0), 1024.0, guess());
        // (a few blocks a frame)
        for _ in 0..8 {
            map.update(&world, eye, &saved, Some(&wide), WATER, now);
        }
        let next = map.land().expect("map").clone();
        assert_eq!(at(&next, Vec2::new(480.0, 100.0)), None);
        assert_eq!(at(&next, Vec2::new(300.0, 300.0)), Some([WATER + 2.5; 2]));
        assert_eq!(at(&next, Vec2::new(600.0, 100.0)).map(|g| g[0].round()), Some(25.0));
        // and finer, for the sea near us; none of a region visited
        let fine = map.land().expect("map").guessed(MAIN, Vec2::new(300.0, 100.0));
        assert_eq!(fine.is_some(), at(map.land().expect("map"), Vec2::new(300.0, 100.0)).is_some());
        // the sea's level moved: what is not drawn now goes, read by the old
        let nowhere = far(Vec2::splat(-90_000.0), 256.0, guess());
        let mut moved = LandMap::default();
        moved.update(&world, eye, &[], Some(&near), WATER, now);
        moved.update(&world, eye, &[], Some(&nowhere), WATER, now);
        assert!(at(moved.land().expect("map"), Vec2::new(300.0, 100.0)).is_some());
        moved.update(&world, eye, &[], Some(&nowhere), WATER + 1.0, now);
        assert_eq!(at(moved.land().expect("map"), Vec2::new(300.0, 100.0)), None);
        // a patch made without its picture (all sea), then a larger one with
        // it: the land comes
        let mut late = LandMap::default();
        let blank = far(Vec2::new(256.0, 0.0), 256.0, patch(|_| WATER - 8.0));
        late.update(&world, eye, &[], Some(&blank), WATER, now);
        assert_eq!(at(late.land().expect("map"), Vec2::new(300.0, 100.0)), None);
        for _ in 0..8 {
            late.update(&world, eye, &[], Some(&wide), WATER, now);
        }
        assert!(at(late.land().expect("map"), Vec2::new(300.0, 100.0)).is_some());
        // drawn over by nothing for a while: the same map
        map.update(&world, eye, &saved, Some(&nowhere), WATER, now);
        assert_eq!(map.land().expect("map").version, next.version);
        // the far terrain off: gone
        map.update(&world, eye, &saved, None, WATER, now);
        assert_eq!(at(map.land().expect("map"), Vec2::new(300.0, 100.0)), None);
    }

    /// A connected region with patches that never come: the land drawn of it
    /// stands for them, not for those that came; none of it once all did.
    #[test]
    fn the_land_drawn_stands_for_the_patches_that_never_came() {
        let (mut world, mut map) = (world(), LandMap::default());
        let (came, missing, start) = (Vec2::splat(20.0), Vec2::splat(200.0), Instant::now());
        let handle = world.main_region.expect("region");
        let patches = |world: &mut World, from: u32, to: u32| {
            let patches = (from..to).map(|i| aurora_net::terrain::TerrainPatch {
                x: i % 16,
                y: i / 16,
                size: 16,
                heights: vec![27.0; 256],
            });
            let patches = patches.collect();
            world.apply(aurora_net::NetEvent::Terrain { handle, patches });
        };
        let far = |origin: Vec2| FarDrawn {
            squares: vec![FarSquare {
                origin,
                size: 256.0,
                real: None,
                patch: patch(|_| WATER + 2.5),
                shown: false,
            }],
            main: MAIN,
            eye: Vec3::ZERO,
            whole: 4000.0,
        };
        let (over, away) = (far(Vec2::ZERO), far(Vec2::splat(-90_000.0)));
        let near = |g: Ground, h: f32| g.is_some_and(|[low, high]| (low - h).abs() < 0.01 && (high - h).abs() < 0.01);
        patches(&mut world, 0, 100);
        map.update(&world, came, &[], Some(&over), WATER, start);
        assert!(near(at(map.land().expect("map"), came), WATER + 2.5), "waited for whole");
        let later = start + WHOLE_WAIT + Duration::from_secs(1);
        // (and with the far land drawn by other patches for a while)
        for (n, drawn) in [(110, &over), (120, &away)] {
            patches(&mut world, 100, n);
            map.update(&world, came, &[], Some(drawn), WATER, later);
            let land = map.land().expect("map");
            assert!(near(at(land, came), 27.0), "{n}");
            assert!(near(at(land, missing), WATER + 2.5), "{n}");
            assert!(land.guessed(MAIN, missing).is_some(), "{n}");
        }
        patches(&mut world, 120, 256);
        map.update(&world, came, &[], Some(&over), WATER, later);
        let land = map.land().expect("map");
        assert!(near(at(land, missing), 27.0) && land.guessed(MAIN, missing).is_none());
    }

    /// `land`, one sheet: each cell shares its border's points with those
    /// beside it.
    fn sloped(mut land: Land) -> Land {
        let was = land.cells.clone();
        let wide = |i: usize| {
            let (x, y) = (i % SIDE, i / SIDE);
            let beside = [
                (x.max(1) - 1, y),
                (x, y),
                ((x + 1).min(SIDE - 1), y),
                (x, y.max(1) - 1),
                (x, (y + 1).min(SIDE - 1)),
            ];
            range(beside.into_iter().filter_map(|(x, y)| was[y * SIDE + x]).flatten())
        };
        land.cells = (0..SIDE * SIDE).map(wide).collect();
        land
    }

    /// Every chunk of the regions of `cells` there.
    fn whole(cells: &[Cell]) -> HashMap<Cell, [u32; 2]> {
        cells.iter().map(|c| (*c, [u32::MAX; 2])).collect()
    }

    fn cover(land: &Land, real: &HashMap<Cell, [u32; 2]>, far: Option<&FarDrawn>) -> Cover {
        Cover::new(land, MAIN, &land.drawn(MAIN, real, far), Vec2::splat(128.0))
    }

    #[test]
    fn water_is_hidden_only_well_under_land_that_is_drawn() {
        // a plateau 10 m over the water, the sea east of x = 128
        let land = sloped(land(|p| if p.x < 128.0 { 30.0 } else { 5.0 }));
        let around: Vec<Cell> = (998..=1002).flat_map(|y| (998..=1002).map(move |x| (x, y))).collect();
        let inland = cover(&land, &whole(&around), None);
        let patch = Vec2::splat(64.0);
        assert!(inland.hides(Vec2::ZERO, patch, WATER), "inland");
        assert!(!inland.hides(Vec2::new(64.0, 0.0), patch, WATER), "along the shore");
        assert!(!inland.hides(Vec2::new(192.0, 0.0), patch, WATER), "the sea");
        assert!(!inland.hides(Vec2::ZERO, patch, 28.0), "a lake just under the ground");
        assert!(!inland.hides(Vec2::splat(-5000.0), patch, WATER), "off the map");
        // the land not there yet, or one chunk of it
        assert!(!cover(&land, &HashMap::new(), None).hides(Vec2::ZERO, patch, WATER));
        let mut hole = whole(&around);
        hole.insert((1000, 1000), [!1, u32::MAX]);
        let holed = cover(&land, &hole, None);
        assert!(!holed.hides(Vec2::ZERO, patch, WATER), "a chunk missing over it");
        assert!(holed.hides(Vec2::new(0.0, 128.0), patch, WATER), "not everywhere");
    }

    /// The far land hides the water too, where it is whole and not left to
    /// real chunks.
    #[test]
    fn water_under_the_far_land_is_hidden_where_it_is_whole() {
        let land = land(|_| 30.0);
        let square = |origin: f32, size: f32, real| FarSquare {
            origin: Vec2::splat(origin),
            size,
            real,
            patch: patch(|_| 30.0),
            shown: true,
        };
        let drawn = |squares: Vec<FarSquare>, main, whole| FarDrawn {
            squares,
            main,
            eye: Vec3::new(128.0, 128.0, 40.0),
            whole,
        };
        let all = || vec![square(-768.0, 2048.0, None)];
        let hides = |far: &FarDrawn, at: f32| cover(&land, &HashMap::new(), Some(far)).hides(Vec2::splat(at), Vec2::splat(64.0), WATER);
        assert!(hides(&drawn(all(), MAIN, 4000.0), 128.0));
        assert!(!hides(&drawn(all(), (0, 0), 4000.0), 128.0), "drawn before a border was crossed");
        let near = drawn(all(), MAIN, 300.0);
        assert!(hides(&near, 128.0) && !hides(&near, 512.0), "where it ends");
        let mut high = drawn(all(), MAIN, 1500.0);
        assert!(hides(&high, 128.0));
        high.eye.z = 1600.0;
        assert!(!hides(&high, 128.0), "all of it faded out from so high up");
        // (its place left to a real chunk, which may have holes: that one
        // counts by itself)
        let left = |mask| drawn(vec![square(0.0, 256.0, Some(mask))], MAIN, 4000.0);
        assert!(hides(&left([0; 2]), 64.0));
        assert!(!hides(&left([1 << 27, 0]), 64.0));
    }

    /// Where the land stops over the water, a camera past its edge sees in
    /// under it; where it goes down into the sea, never.
    #[test]
    fn water_under_the_land_shows_from_past_its_open_edge() {
        let real = whole(&(998..=1002).flat_map(|y| [(1000, y), (1001, y)]).collect::<Vec<_>>());
        let hides = |land: &Land, eye: Vec2| {
            Cover::new(land, MAIN, &land.drawn(MAIN, &real, None), eye).hides(Vec2::splat(192.0), Vec2::splat(64.0), WATER)
        };
        // land 10 m over the water, nothing known past x = 0 and 512
        let mut cut = land(|_| 30.0);
        let known = |p: Vec2| (0.0..512.0).contains(&p.x);
        cut.cells = (0..SIDE * SIDE)
            .map(|i| cut.cells[i].filter(|_| known(cut.origin(MAIN) + Vec2::new((i % SIDE) as f32 + 0.5, 0.0) * CELL)))
            .collect();
        assert!(hides(&cut, Vec2::new(300.0, 200.0)), "from over the land");
        assert!(!hides(&cut, Vec2::new(-150.0, 200.0)), "from past its edge");
        // the sea bed out there, not drawn: the land goes down to it
        let cliff = land(|p| if (0.0..512.0).contains(&p.x) { 30.0 } else { 5.0 });
        let shore = sloped(land(|p| if (16.0..496.0).contains(&p.x) { 30.0 } else { 5.0 }));
        assert!(hides(&shore, Vec2::new(-150.0, 200.0)));
        assert!(!hides(&cliff, Vec2::new(-150.0, 200.0)), "a step down to another sheet: open");
        assert!(hides(&cliff, Vec2::new(300.0, 200.0)));
        assert!(!hides(&shore, Vec2::NAN));
        assert_eq!(shore.ground(MAIN, Vec2::splat(200.0)), Some([30.0; 2]));
        assert_eq!(shore.ground(MAIN, Vec2::splat(-5000.0)), None);
    }
}
