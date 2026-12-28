//! A tile of a component, in 16 bits: across, then down. What 16 bits cannot do is for `wide_tile`.
//!
//! Most rows of tiles are calm: what their loudest tile may reach fits, and no tile has anything to prove. In the others each of them is
//! looked at.

use super::level::LAST;
use super::memory::{Above, Left, Memory, WideLeft};
use super::rows::RowOfTiles;
use super::run::{Before, BlocksOfTile, LOW_ROWS, Run};
use super::{HOLD, LARGEST};
use crate::bands::across::{Aligned, NOTHING, ROW, ROWS, SHIFT};
use crate::bands::lifting::{Peaks, STATE, Seen};
use crate::bands::loops::{Loops, Tells, options};
use crate::block::SIDE;

/// Rows of a tile without low coefficients, nor anything left by the tile before it.
static NO_ROWS: Aligned<[i16; ROWS * ROW]> = Aligned([0; ROWS * ROW]);
/// The pairs of rows that a state goes back to.
pub const STATE_ROWS: usize = 4;

/// What makes the tiles: the loops, and the memory that they share.
pub struct TileMaker {
    pub loops: &'static Loops,
    /// Everything in 32 bits: for the tests, which hold the loops of 16 bits to it.
    pub is_always_wide: bool,
    pub lossless: bool,
    /// By level, component and tile. Every strip fills it again: no pointer outlives the call that gave it.
    pub blocks: Vec<BlocksOfTile>,
    pub memory: Memory,
    /// See [`StripMaker::is_beyond`](super::StripMaker::is_beyond).
    pub is_beyond: bool,
    /// Tiles made, passes that checked their sums, and tiles that asked for 32 bits.
    #[cfg(test)]
    pub tiles: [usize; 3],
}

/// What a tile is, for the passes.
#[derive(Clone, Copy)]
pub struct Tile {
    pub number: usize,
    /// What it holds: see [`BlocksOfTile::note_what_tiles_hold`].
    holds: u8,
    /// Two bits: whether its low rows and its high ones have something, or go on from something in the tile to the left.
    busy: u8,
    /// The same for what the tile to the left has left.
    before: u8,
}

impl Tile {
    pub fn is_busy(self, half: usize) -> bool {
        self.busy >> half & 1 == 1
    }

    pub fn has_before(self, half: usize) -> bool {
        self.before >> half & 1 == 1
    }

    /// Band `band` has something in its rows.
    fn has(self, band: usize) -> bool {
        self.holds >> band & 1 == 1
    }
}

impl TileMaker {
    pub fn new(loops: &'static Loops, is_always_wide: bool) -> TileMaker {
        TileMaker {
            loops,
            is_always_wide,
            lossless: false,
            blocks: Vec::new(),
            memory: Memory::new(),
            is_beyond: false,
            #[cfg(test)]
            tiles: [0; 3],
        }
    }

    /// Gets ready for the strips of a picture.
    pub fn start(&mut self, lossless: bool) {
        self.lossless = lossless;
        self.is_beyond = false;
        #[cfg(test)]
        {
            self.tiles = [0; 3];
        }
    }

    /// The samples of the finest level, for the colours: [`ROWS_OUT`](crate::bands::down::ROWS_OUT) rows of [`ROW`] of them for each
    /// component.
    pub fn samples(&mut self) -> *mut i16 {
        // SAFETY: the buffers are always there; only the place of a part is made here.
        unsafe { (&raw mut (*self.memory.buffers()).samples).cast() }
    }

    /// Makes tile `number` of a component, at place `place` of its row ([`Level::sides`](super::level::Level::sides)): up to the ring of
    /// its level or, for the finest one, to where its samples go.
    ///
    /// # Safety
    /// `run` is ready for the row, and its tiles are made from the first one on. The cells of the blocks that they read are valid, and so
    /// are the rows of `row`.
    #[inline(always)]
    pub unsafe fn tile(&mut self, row: &RowOfTiles, run: &mut Run, number: usize, place: usize) {
        #[cfg(test)]
        {
            self.tiles[0] += 1;
        }
        let blocks = &self.blocks[run.blocks + number];
        let holds = (blocks.holds >> row.in_map) as u8 | run.ring_holds;
        let before = std::mem::replace(&mut run.before.holds, holds >> LOW_ROWS);
        let mut tile = Tile {
            number,
            holds,
            busy: before | holds >> LOW_ROWS,
            before,
        };
        if tile.busy == 0 && self.memory.above[run.above + number].is_none() {
            // zeros, and an empty state
            for &out in &row.out[..row.rows_out(self.lossless)] {
                // SAFETY: the caller's word.
                unsafe {
                    out.wrapping_add(run.column_of(row, number))
                        .write_bytes(0, 16 * row.level.groups_down[place])
                }
            }
            return;
        }
        if run.place != place {
            run.go_to(row.level, place);
        }
        for (half, work) in run.across.iter_mut().enumerate() {
            for band in 0..2 {
                work.at[band] = blocks.cells[2 * half + band].wrapping_add(row.in_cell);
                work.maps[band] = blocks.maps[2 * half + band] >> row.in_map;
            }
        }
        if row.level.is_ringed {
            run.across[0].at[0] = run.ring.wrapping_add(SIDE * number);
        }
        if place == LAST && row.level.looks_back {
            tile.holds |= run.look_back(row, &self.blocks[run.blocks + number - 1]);
        }
        // SAFETY: the caller's word.
        unsafe {
            if let Some(leaves) = run.calm {
                self.calm_tile(row, run, tile, leaves);
            } else {
                self.loud_tile(row, run, tile);
            }
        }
    }

    /// A tile that fits, whatever it holds.
    ///
    /// # Safety
    /// As for [`TileMaker::tile`], and the works of `run` know the tile.
    #[inline(always)]
    unsafe fn calm_tile(&mut self, row: &RowOfTiles, run: &mut Run, tile: Tile, leaves: Peaks) {
        for half in 0..2 {
            if tile.is_busy(half) {
                // SAFETY: the caller's word.
                unsafe { self.across(run, tile, half, Tells::Nothing, 0) };
            }
        }
        let above = &mut self.memory.above[run.above + tile.number];
        let is_fresh = above.is_none();
        let is_over = tile.busy == 0 && row.count >= STATE_ROWS;
        *above = Above {
            peaks: if is_over { Peaks::default() } else { leaves },
            is_wide: false,
        };
        let states = self.memory.numbers().wrapping_add(run.states_of(tile.number));
        let tells = if row.level.is_finest { Tells::Nothing } else { Tells::Largest };
        // SAFETY: the caller's word for the rows that go out; the buffers have the sizes that the loop wants.
        let seen = unsafe { self.down(row, run, tile, tells, if is_fresh { None } else { Some(states) }, states) };
        run.largest = run.largest.max(seen.out);
    }

    /// The pass across for the low rows or for the high ones, up to the state `now` of those that the tile leaves.
    ///
    /// # Safety
    /// As for [`TileMaker::calm_tile`].
    #[inline(always)]
    unsafe fn across(&self, run: &mut Run, tile: Tile, half: usize, tells: Tells, now: usize) -> Seen {
        // SAFETY: the buffers are always there; only the places of their parts are made here.
        let (states, columns) = unsafe { (&raw mut (*run.left).states, &raw const (*run.left).columns) };
        let states = states.cast::<[i16; HOLD * ROWS / 2]>();
        let columns = columns.cast::<[i16; ROWS * SHIFT]>().wrapping_add(half);
        let place = |now: usize| states.wrapping_add(2 * now + half).cast::<i16>();
        let work = &mut run.across[half];
        (work.from, work.columns) = if tile.has_before(half) {
            (place(run.before.now).cast_const(), columns.cast())
        } else {
            (NOTHING.0.as_ptr(), NOTHING.0.as_ptr())
        };
        work.to = place(now);
        let across = self.loops.wavelets.across[tells as usize][run.loops[half] + options([false, tile.has(2 * half + 1)])];
        // SAFETY: the caller's word for the coefficients; the buffers have the sizes that the loop wants.
        unsafe { across(work) }
    }

    /// The pass down. `from`: the states of the columns, if anything came before; `to`: where they go.
    ///
    /// # Safety
    /// As for [`TileMaker::calm_tile`]; the rows of `tile` went across.
    #[inline(always)]
    unsafe fn down(&self, row: &RowOfTiles, run: &mut Run, tile: Tile, tells: Tells, from: Option<*const i16>, to: *mut i16) -> Seen {
        let column = run.column_of(row, tile.number);
        let work = &mut run.down;
        (work.from, work.from_step) = from.map_or((NOTHING.0.as_ptr(), 0), |states| (states, 16));
        (work.to, work.column) = (to, column);
        let low = work.low;
        if !tile.is_busy(0) {
            work.low = NO_ROWS.0.as_ptr();
        }
        let down = self.loops.wavelets.down[tells as usize][options([self.lossless, tile.is_busy(1)])];
        // SAFETY: the caller's word for the rows that go out; the buffers have the sizes that the loop wants.
        let seen = unsafe { down(work) };
        work.low = low;
        seen
    }

    /// A tile of a row where some may not fit in 16 bits.
    ///
    /// # Safety
    /// As for [`TileMaker::calm_tile`].
    #[inline(never)]
    unsafe fn loud_tile(&mut self, row: &RowOfTiles, run: &mut Run, tile: Tile) {
        if tile.before == 0 {
            // the tile to the left has left zeros: one that has nothing to do goes without saying so
            let Before { holds, now, .. } = run.before;
            run.before = Before {
                holds,
                now,
                ..Before::default()
            };
        }
        let is_wide = self.is_always_wide || run.before.is_wide && !self.narrow_left(run);
        let own = self.peaks_of(run, tile);
        // SAFETY: the caller's word.
        unsafe {
            let reach = if is_wide { None } else { self.across_loud(run, tile, own) };
            let made = reach.and_then(|reach| self.down_loud(row, run, tile, reach));
            let largest = made.unwrap_or_else(|| self.wide_tile(row, run, tile, own, reach));
            run.largest = run.largest.max(largest);
        }
    }

    /// What tile `number` leaves for the rows below, in a row where the tiles are looked at one by one.
    #[inline(always)]
    pub(super) fn leave(&mut self, run: &mut Run, number: usize, above: Above) {
        self.memory.above[run.above + number] = above;
        run.below.peaks = run.below.peaks.with(above.peaks);
        run.below.is_wide |= above.is_wide;
    }

    /// The largest coefficients that the low rows of a tile and its high ones may have.
    fn peaks_of(&self, run: &Run, tile: Tile) -> [Peaks; 2] {
        let blocks = &self.blocks[run.blocks + tile.number];
        let most = |band: usize| {
            let most = if band == 0 {
                blocks.most[0].max(run.ring_most)
            } else {
                blocks.most[band]
            };
            if tile.has(band) { most } else { 0 }
        };
        // (what the mirror past the right border takes of the tile to the left is in the peaks of that one)
        [0, 2].map(|low| Peaks {
            low: most(low),
            high: most(low + 1),
        })
    }

    /// The pass across. Gives the largest samples that the low rows and the high ones have, with what the tile to the left gave; `None`
    /// when 16 bits do not do: what that one left is then as it was.
    ///
    /// # Safety
    /// As for [`TileMaker::calm_tile`].
    unsafe fn across_loud(&mut self, run: &mut Run, tile: Tile, own: [Peaks; 2]) -> Option<[i32; 2]> {
        if own.iter().any(|own| own.low.max(own.high) > LARGEST) {
            return None;
        }
        let all = [own[0].with(run.before.peaks[0]), own[1].with(run.before.peaks[1])];
        // where the bounds are too much for the pass down, the largest samples of this one tell more
        let bounds = all.map(Peaks::out);
        let above = self.memory.above[run.above + tile.number].peaks;
        let is_enough = Peaks {
            low: bounds[0],
            high: bounds[1],
        }
        .with(above)
        .fits(run.limit);
        let (mut reach, mut leaves) = ([0; 2], [0; 2]);
        let now = run.before.now ^ 1;
        for half in 0..2 {
            if !tile.is_busy(half) {
                continue;
            }
            let tells = if !all[half].fits(LARGEST) {
                Tells::Whether
            } else if is_enough {
                Tells::Nothing
            } else {
                Tells::Largest
            };
            #[cfg(test)]
            {
                self.tiles[1] += usize::from(tells == Tells::Whether);
            }
            // SAFETY: the caller's word.
            let seen = unsafe { self.across(run, tile, half, tells, now) };
            if tells == Tells::Whether && !seen.is_exact(LARGEST) {
                return None;
            }
            (reach[half], leaves[half]) = if tells == Tells::Nothing {
                (bounds[half], bounds[half])
            } else {
                // (the columns that the tile to the left has left are among the rows too; and never 0, that would say that there is
                // nothing)
                (seen.out.max(run.before.reach[half]).max(1), seen.out)
            };
        }
        run.before = Before {
            holds: run.before.holds,
            now,
            peaks: own,
            reach: leaves,
            is_wide: false,
        };
        Some(reach)
    }

    /// The pass down. Gives the largest sample that came out; `None` when 16 bits do not do: the state of the columns is then as it was,
    /// and what came out is to be made again.
    ///
    /// # Safety
    /// As for [`TileMaker::down`].
    unsafe fn down_loud(&mut self, row: &RowOfTiles, run: &mut Run, tile: Tile, reach: [i32; 2]) -> Option<i32> {
        let place = run.states_of(tile.number);
        let numbers = HOLD * run.down.groups;
        let states = self.memory.numbers().wrapping_add(place);
        let above = self.memory.above[run.above + tile.number];
        if above.is_wide && !above.is_none() {
            // SAFETY: the states of these columns are there, and nobody else has them now.
            let narrow_states = unsafe { std::slice::from_raw_parts_mut(states, numbers) };
            if !narrow_state(&self.memory.wide_states[place..][..numbers], narrow_states) {
                return None;
            }
        }
        // what the tile may reach by itself; and after the rows above
        let own = Peaks {
            low: reach[0],
            high: reach[1],
        };
        let all = own.with(above.peaks);
        let is_checked = !all.fits(run.limit);
        #[cfg(test)]
        {
            self.tiles[1] += usize::from(is_checked);
        }
        let tells = match (is_checked, row.level.is_finest) {
            (true, _) => Tells::Whether,
            (false, true) => Tells::Nothing,
            (false, false) => Tells::Largest,
        };
        let to = if is_checked {
            // SAFETY: the buffers are always there; only the place of a part is made here.
            unsafe { (&raw mut (*self.memory.buffers()).trial).cast() }
        } else {
            states
        };
        let from = if above.is_none() { None } else { Some(states.cast_const()) };
        // SAFETY: the caller's word for the rows that go out; the buffers have the sizes that the loop wants.
        let seen = unsafe { self.down(row, run, tile, tells, from, to) };
        if is_checked {
            if !seen.is_exact(run.limit) {
                return None;
            }
            // SAFETY: as above, and both have room for these numbers.
            unsafe { std::ptr::copy_nonoverlapping(to, states, numbers) }
        }
        let above = Above {
            peaks: row.left_below(own, all),
            is_wide: false,
        };
        self.leave(run, tile.number, above);
        Some(seen.out)
    }

    /// What a wide tile left, in 16 bits. False if they do not hold it, or could not have left it.
    #[cold]
    fn narrow_left(&mut self, run: &Run) -> bool {
        let WideLeft { states, columns } = &self.memory.wide.left[run.component];
        // SAFETY: nothing else looks at what the tile to the left has left now.
        let left: &mut Left = unsafe { &mut *run.left };
        (0..2).all(|half| {
            narrow_state(&states[half], &mut left.states[run.before.now][half])
                && narrow(&columns[half], &mut left.columns[half], Seen::LARGEST)
        })
    }

    /// Asks for the cells that the tile after tile `number` of `run` reads, so that they come closer while this one is made. `next`: how
    /// far the blocks of the next component are, 0 for the last one.
    #[inline(always)]
    pub fn ask_for_the_next(&self, row: &RowOfTiles, run: &Run, number: usize, next: usize) {
        // the same tile of the next component, or the next one of the first
        let (mut in_cell, mut in_map) = (row.in_cell, row.in_map);
        let tiles = row.level.tiles;
        let next = if next > 0 {
            run.blocks + next + number
        } else {
            let first_of_all = run.blocks - tiles * run.component;
            if number + 1 < tiles {
                first_of_all + number + 1
            } else {
                // the next eight rows of the cells. (The blocks of the next row are not known yet)
                if in_map as usize + ROWS == SIDE {
                    return;
                }
                (in_cell, in_map) = (in_cell + ROWS * SIDE, in_map + ROWS as u32);
                first_of_all
            }
        };
        let BlocksOfTile { cells, holds, .. } = &self.blocks[next];
        for (band, cell) in cells.iter().enumerate() {
            if holds >> in_map >> band & 1 == 1 {
                ask_for(cell.wrapping_add(in_cell), ROWS * SIDE);
            }
        }
    }
}

/// Copies numbers of 32 bits. False if one of them is above `largest`, 32767 at most: what is written then is good for nothing.
fn narrow(from: &[i32], to: &mut [i16], largest: i32) -> bool {
    let mut peak = 0;
    for (to, &number) in to.iter_mut().zip(from) {
        peak = peak.max(number.abs());
        *to = number as i16;
    }
    peak <= largest
}

/// The same for a state. False if 16 bits could not have left it.
fn narrow_state(from: &[i32], to: &mut [i16]) -> bool {
    // its `H`, its `L1`, its `u`, and its `H2` without their last term
    let largest = [Seen::LARGEST, Seen::LARGEST, Seen::LARGEST_U, Seen::LARGEST];
    let parts = to.as_chunks_mut::<16>().0.iter_mut().zip(from.as_chunks::<16>().0);
    parts.enumerate().all(|(n, (to, from))| narrow(from, to, largest[n % STATE]))
}

/// Asks for `count` samples to come closer, wherever they are: nothing else happens, not even for a pointer that is good for nothing.
#[inline(always)]
fn ask_for(from: *const i16, count: usize) {
    #[cfg(target_arch = "x86_64")]
    for line in (0..count).step_by(64) {
        use std::arch::x86_64::{_MM_HINT_T0, _mm_prefetch};
        // (one line in two: the processor brings them by pairs)
        // SAFETY: a hint, that reads nothing.
        unsafe { _mm_prefetch::<_MM_HINT_T0>(from.wrapping_add(line).cast()) }
    }
    #[cfg(not(target_arch = "x86_64"))]
    let _ = (from, count);
}
