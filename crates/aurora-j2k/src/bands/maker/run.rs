//! A component of a level as the strips go through it, a row of tiles after the other: the work of the loops for its tiles, and what its
//! numbers may reach.
//!
//! There are a thousand tiles in a picture of 1024 x 1024 for each component, and a small picture has only one in a row: what is around the
//! loops was 14 % of the time of the first and 17 % of that of the second (December 2026). So the works are written once a picture, a row
//! writes what is its own, and so does a tile.

use super::level::{LAST, Level};
use super::memory::{Above, Buffers, Left};
use super::rows::RowOfTiles;
use super::{HOLD, LARGEST, RING};
use crate::bands::across::{Across, NOTHING, ROW, ROWS, SHIFT};
use crate::bands::down::{Down, ROWS_OUT};
use crate::bands::lifting::Peaks;
use crate::bands::loops::options;
use crate::block::SIDE;
use std::ops::Range;
use std::ptr;

/// The blocks that the tiles of a column read, band by band, while they go through their rows. The low band is that of a level that comes
/// from blocks.
#[derive(Clone, Copy)]
pub struct BlocksOfTile {
    pub cells: [*const i16; 4],
    pub maps: [u64; 4],
    /// The largest sample of each, in units.
    pub most: [i32; 4],
    /// A byte for each of the eight tiles that they are in: see [`BlocksOfTile::note_what_tiles_hold`].
    pub holds: u64,
}

impl BlocksOfTile {
    pub const NONE: BlocksOfTile = BlocksOfTile {
        cells: [ptr::null(); 4],
        maps: [0; 4],
        most: [0; 4],
        holds: 0,
    };

    /// What a tile holds, byte after byte: a bit for each band that has something in its rows, then one for its low rows and one for its
    /// high ones.
    pub fn note_what_tiles_hold(&mut self) {
        let mut bands = 0;
        for (band, &map) in self.maps.iter().enumerate() {
            // each byte that is not zero becomes a 1
            let map = map | map >> 4;
            let map = map | map >> 2;
            bands |= ((map | map >> 1) & 0x0101_0101_0101_0101) << band;
        }
        let low = (bands | bands >> 1) & 0x0101_0101_0101_0101;
        let high = (bands >> 2 | bands >> 3) & 0x0101_0101_0101_0101;
        self.holds = bands | low << LOW_ROWS | high << (LOW_ROWS + 1);
    }
}

/// The places, in what a tile holds, of the bit that says so for all its low rows; the one for the high rows is next.
pub const LOW_ROWS: u32 = 4;
/// What a tile holds when its low rows come from the level above, that has something there.
const FROM_RING: u8 = 1 | 1 << LOW_ROWS;

/// See the head of this file. What it says of one tile is for the tile that is made, or for the last one.
pub struct Run {
    pub component: usize,
    /// Where the first tile has its own: its blocks, what is above it, and the states of its columns.
    pub blocks: usize,
    pub above: usize,
    pub states: usize,
    /// How far its rows that come out are from those of the first component.
    pub column: usize,
    /// The largest sample that may come out, in 16 bits.
    pub limit: i32,
    pub left: *mut Left,

    /// For the low rows, then for the high ones; and which loops, without what depends on the tile.
    pub across: [Across<i16>; 2],
    pub loops: [usize; 2],
    pub down: Down<i16>,
    /// The place in a row that they are for: see [`Level::sides`].
    pub place: usize,

    /// The largest sample of each band in the row of blocks.
    pub loudest: [i32; 4],
    /// The largest one in each eight rows of its ring, and what the row of tiles above has left, all of them together.
    pub ring_peaks: [i32; RING / ROWS],
    pub above_all: Above,

    /// Where the rows of the ring above start, if the low rows come from there: from their first column on. Then the first row of these
    /// tiles, the largest sample that they may have, once scaled, and what that makes each tile hold.
    first_ring: *const i16,
    pub ring: *const i16,
    pub ring_most: i32,
    pub ring_holds: u8,
    /// When whatever the tiles of the row hold fits: what each of them leaves for the rows below.
    pub calm: Option<Peaks>,
    /// What they left, all of them together, and the largest sample that came out for a level that is not the finest.
    pub below: Above,
    pub largest: i32,
    /// What the tile to the left has left.
    pub before: Before,
}

/// What a tile leaves for the one to its right.
#[derive(Clone, Copy, Default)]
pub struct Before {
    /// Two bits: whether its low rows and its high ones have left anything.
    pub holds: u8,
    /// In which of the two [`Left::states`].
    pub now: usize,
    /// In a row where some tiles may not fit in 16 bits: the peaks of its coefficients, the largest sample that its columns may have, and
    /// whether all that is in 32 bits.
    pub peaks: [Peaks; 2],
    pub reach: [i32; 2],
    pub is_wide: bool,
}

impl Run {
    /// For the strips of a picture. `level_above`: the one that the low rows come from, if they do not come from blocks; `limit`: the
    /// largest sample that may come out.
    pub fn new(level: &Level, level_above: Option<&Level>, component: usize, limit: i32, numbers: *mut i16, buffers: *mut Buffers) -> Run {
        // SAFETY: the buffers are always there; only the places of their parts are made here.
        let (rows, between, left) = unsafe {
            let rows = (&raw mut (*buffers).rows).cast::<[i16; ROWS * ROW]>();
            let left = (&raw mut (*buffers).left).cast::<Left>();
            (
                [rows.cast::<i16>(), rows.add(1).cast()],
                (&raw mut (*buffers).between).cast::<i16>(),
                left.add(component),
            )
        };
        let (first_ring, ring_stride) = level_above.map_or((ptr::null(), 0), |above| {
            let first = above.ring + component * above.ring_each + SHIFT;
            (numbers.wrapping_add(first).cast_const(), above.stride)
        });
        let scales = level.scales[component].as_chunks::<2>().0;
        let across = |half: usize| Across {
            at: [ptr::null(); 2],
            maps: [0; 2],
            before: [NOTHING.0.as_ptr(); 2],
            ring_stride,
            scales: scales[half],
            pairs: 0,
            sides: ptr::null(),
            from: ptr::null(),
            to: ptr::null_mut(),
            between,
            columns: ptr::null(),
            rows: rows[half],
        };
        Run {
            component,
            blocks: level.blocks + component * level.tiles,
            above: level.above + component * level.tiles,
            states: level.states + component * level.states_each,
            column: component * if level.is_finest { ROWS_OUT * ROW } else { level.ring_each },
            limit,
            left,
            across: [across(0), across(1)],
            loops: [level_above.is_some(), false].map(|is_ringed| options([level.is_lossless, false, is_ringed])),
            down: Down {
                low: ptr::null(),
                high: ptr::null(),
                rows: 0,
                groups: 0,
                is_first: false,
                end: None,
                from: ptr::null(),
                from_step: 0,
                to: ptr::null_mut(),
                kept: [ptr::null_mut(); 2],
                between,
                out: ptr::null(),
                column: 0,
            },
            place: usize::MAX,
            loudest: [0; 4],
            ring_peaks: [0; RING / ROWS],
            above_all: Above::default(),
            first_ring,
            ring: ptr::null(),
            ring_most: 0,
            ring_holds: 0,
            calm: None,
            below: Above::default(),
            largest: 0,
            before: Before::default(),
        }
    }

    /// Gets ready for a row of tiles, whose blocks are known. `above`: the run whose ring the low rows come from, that has them.
    pub fn start_row(&mut self, row: &RowOfTiles, above: Option<&Run>, is_always_wide: bool) {
        for work in &mut self.across {
            work.pairs = row.count.div_ceil(2);
        }
        let down = &mut self.down;
        (down.rows, down.is_first, down.end, down.out) = (row.count, row.first == 0, row.end, row.out.as_ptr());
        self.before = Before::default();

        let mut low = self.loudest[0];
        if let Some(above) = above {
            let line = row.first % RING;
            self.ring = self.first_ring.wrapping_add(line * self.across[0].ring_stride);
            // what comes from there takes a part of itself on top of what it is
            let peak = above.ring_peaks[line / ROWS];
            low = if peak == 0 {
                0
            } else {
                peak + ((peak * self.across[0].scales[0].part) >> 15) + 1
            };
            (self.ring_most, self.ring_holds) = (low, if peak == 0 { 0 } else { FROM_RING });
        }
        // what the loudest tile may reach, after the loudest one before it and under the loudest one above it
        let coefficients = [[low, self.loudest[1]], [self.loudest[2], self.loudest[3]]].map(|[low, high]| Peaks { low, high });
        let own = Peaks {
            low: coefficients[0].out(),
            high: coefficients[1].out(),
        };
        let all = own.with(self.above_all.peaks);
        // (when the pass down fits so does the one across, whose coefficients are below the bounds of its samples)
        let is_calm = !is_always_wide && !self.above_all.is_wide && all.fits(self.limit);
        debug_assert!(!is_calm || coefficients.iter().all(|peaks| peaks.fits(LARGEST)));
        let leaves = row.left_below(own, all);
        self.calm = is_calm.then_some(leaves);
        self.below = Above {
            peaks: if is_calm { leaves } else { Peaks::default() },
            is_wide: false,
        };
        self.largest = 0;
    }

    /// After a row of tiles, that made rows `made` of the picture of the level. `is_fresh`: they are the first ones of a strip that starts
    /// anew.
    pub fn end_row(&mut self, made: &Range<usize>, is_fresh: bool) {
        self.above_all = self.below;
        // for the level below
        for eight in made.start / ROWS..made.end.div_ceil(ROWS) {
            let peak = &mut self.ring_peaks[eight % (RING / ROWS)];
            // the first of the eight rows may be there since the last row of tiles
            let is_new = is_fresh || ROWS * eight >= made.start;
            *peak = if is_new { self.largest } else { self.largest.max(*peak) };
        }
    }

    /// Gives the loops what is around the tiles at place `place` of a row.
    #[inline(never)]
    pub fn go_to(&mut self, level: &Level, place: usize) {
        let sides = &level.sides[place];
        // the first sixteen columns that come out of the first tile are before the picture: the pass down leaves them
        let first = 16 * usize::from(sides.is_first);
        let down = &mut self.down;
        for (work, rows) in self.across.iter_mut().zip([&mut down.low, &mut down.high]) {
            work.sides = sides;
            *rows = work.rows.wrapping_add(first);
        }
        down.groups = level.groups_down[place];
        down.kept = if place == LAST {
            [ptr::null_mut(); 2]
        } else {
            // SAFETY: the buffers are always there, and nothing is read.
            let columns = unsafe { (&raw mut (*self.left).columns).cast::<[i16; ROWS * SHIFT]>() };
            [columns.cast(), columns.wrapping_add(1).cast()]
        };
        self.place = place;
    }

    /// The mirror past the right border may take columns of the tile before the last one, whose blocks are `blocks`. Gives the bands that
    /// have something there.
    #[cold]
    pub fn look_back(&mut self, row: &RowOfTiles, blocks: &BlocksOfTile) -> u8 {
        let mut holds = 0;
        for band in 0..4 {
            let is_there = blocks.maps[band] >> row.in_map & 0x80 != 0;
            self.across[band / 2].before[band % 2] = if is_there {
                blocks.cells[band].wrapping_add(row.in_cell + SIDE - 8)
            } else {
                NOTHING.0.as_ptr()
            };
            holds |= u8::from(is_there) << band;
        }
        holds
    }

    /// Where the states of the columns of tile `number` are.
    #[inline(always)]
    pub fn states_of(&self, number: usize) -> usize {
        self.states + HOLD * (8 * number + usize::from(number == 0))
    }

    /// Where its rows start in those of the row of tiles.
    #[inline(always)]
    pub fn column_of(&self, row: &RowOfTiles, number: usize) -> usize {
        self.column + row.tile_step * number + 16 * usize::from(number == 0)
    }
}
