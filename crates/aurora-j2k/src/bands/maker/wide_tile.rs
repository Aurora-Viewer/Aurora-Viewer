//! A tile of a component in 32 bits, for the few that 16 do not hold: the same steps, that give the same numbers wherever 16 bits do. In
//! the files of the grid with losses, one tile in 3,600 is made that way, and none in the others (December 2026). A file made on purpose
//! may have all of its tiles so: they take two to four times the time of the others.

use super::memory::{Above, Left, keep_columns};
use super::pixels::goes_past;
use super::rows::RowOfTiles;
use super::run::Run;
use super::tile::{Tile, TileMaker};
use super::{HOLD, LARGEST, LAST};
use crate::bands::across::{Across, SHIFT};
use crate::bands::down::Down;
use crate::bands::lifting::{Peaks, lag};
use crate::bands::loops::options;
use crate::block::SIDE;

impl TileMaker {
    /// Makes a tile. `own`: the largest coefficients of its low rows and of its high ones; `reach`: the largest samples of these rows, when
    /// the pass across did them in 16 bits and there is only the one down to make. Gives the largest sample that came out.
    ///
    /// # Safety
    /// As for [`TileMaker::tile`], whose work `run` has.
    #[cold]
    pub(super) unsafe fn wide_tile(
        &mut self,
        row: &RowOfTiles,
        run: &mut Run,
        tile: Tile,
        own: [Peaks; 2],
        reach: Option<[i32; 2]>,
    ) -> i32 {
        #[cfg(test)]
        {
            self.tiles[2] += 1;
        }
        let reach = if let Some(reach) = reach {
            self.widen_rows(run, tile);
            reach
        } else {
            // SAFETY: the caller's word.
            unsafe { self.across_wide(row, run, tile, own) }
        };
        // SAFETY: the caller's word.
        unsafe { self.down_wide(row, run, tile, reach) }
    }

    /// The rows that the pass across made in 16 bits.
    fn widen_rows(&mut self, run: &Run, tile: Tile) {
        // SAFETY: the buffers are always there, and no loop is at work in them.
        let (rows, columns) = unsafe { (&(*self.memory.buffers()).rows, &mut (*run.left).columns) };
        for half in 0..2 {
            let wide_rows = &mut self.memory.wide.rows[half];
            if tile.is_busy(half) {
                widen(&rows[half], wide_rows);
                keep_columns(&rows[half], &mut columns[half]);
            } else {
                wide_rows.fill(0);
            }
        }
    }

    /// The pass across, again or for the first time. Gives the largest samples that the low rows and the high ones may have.
    ///
    /// # Safety
    /// As for [`TileMaker::tile`].
    unsafe fn across_wide(&mut self, row: &RowOfTiles, run: &mut Run, tile: Tile, own: [Peaks; 2]) -> [i32; 2] {
        let before = run.before;
        let reach = [0, 1].map(|half| own[half].with(before.peaks[half]).out());
        // SAFETY: the buffers are always there, and no loop is at work in them.
        let Left { states, columns } = unsafe { &*run.left };
        let wide = &mut *self.memory.wide;
        let left = &mut wide.left[run.component];
        for half in 0..2 {
            if !before.is_wide {
                if tile.has_before(half) {
                    widen(&states[before.now][half], &mut left.states[half]);
                    widen(&columns[half], &mut left.columns[half]);
                } else {
                    left.states[half].fill(0);
                    left.columns[half].fill(0);
                }
            }
            let rows = &mut wide.rows[half];
            let states = left.states[half].as_mut_ptr();
            let Across {
                at,
                maps,
                before,
                ring_stride,
                scales,
                pairs,
                sides,
                ..
            } = run.across[half];
            let work = Across {
                at,
                maps,
                before,
                ring_stride,
                scales,
                pairs,
                sides,
                from: states,
                to: states,
                between: wide.between.as_mut_ptr(),
                columns: left.columns[half].as_ptr(),
                rows: rows.as_mut_ptr(),
            };
            let across = self.loops.wide.across[options([self.lossless, half == 0 && row.level.is_ringed])];
            // SAFETY: the caller's word for the coefficients; the buffers have the sizes that the loop wants.
            unsafe { across(&work) };
            if tile.number + 1 < row.level.tiles {
                keep_columns(rows, &mut left.columns[half]);
            }
        }
        // (what the tile leaves is below its own bounds)
        (run.before.peaks, run.before.reach, run.before.is_wide) = (own, own.map(Peaks::out), true);
        reach
    }

    /// The pass down, from the wide rows, whose samples are `reach` at most. Gives the largest sample that came out.
    ///
    /// # Safety
    /// As for [`TileMaker::tile`].
    unsafe fn down_wide(&mut self, row: &RowOfTiles, run: &mut Run, tile: Tile, reach: [i32; 2]) -> i32 {
        let (place, groups) = (run.states_of(tile.number), run.down.groups);
        let count = HOLD * groups;
        let above = self.memory.above[run.above + tile.number];
        if self.memory.wide_states.len() < place + count {
            self.memory.wide_states.resize(place + count, 0);
        }
        let narrow_states = self.memory.numbers().wrapping_add(place);
        let states = &mut self.memory.wide_states[place..][..count];
        if above.is_none() {
            states.fill(0);
        } else if !above.is_wide {
            for (i, number) in states.iter_mut().enumerate() {
                // SAFETY: the states of these columns are there.
                *number = unsafe { *narrow_states.add(i) }.into();
            }
        }
        let states = states.as_mut_ptr();
        let wide = &mut *self.memory.wide;
        let first = 16 * usize::from(tile.number == 0);
        let [low, high] = wide.rows.each_ref().map(|rows| rows[first..].as_ptr());
        let column = run.column_of(row, tile.number);
        let work = Down {
            low,
            high,
            rows: row.count,
            groups,
            is_first: row.first == 0,
            end: row.end,
            from: states,
            from_step: 16,
            to: states,
            kept: [std::ptr::null_mut(); 2],
            between: wide.between.as_mut_ptr(),
            out: row.out.as_ptr(),
            column,
        };
        let down = self.loops.wide.down[usize::from(self.lossless)];
        // SAFETY: the caller's word for the rows that go out; the buffers have the sizes that the loop wants.
        let largest = unsafe { down(&work) }.out;
        let own = Peaks {
            low: reach[0],
            high: reach[1],
        };
        let above = Above {
            peaks: row.left_below(own, own.with(above.peaks)),
            is_wide: true,
        };
        self.leave(run, tile.number, above);
        let limit = run.limit.min(LAST);
        if largest > limit && !self.is_beyond {
            // SAFETY: the loop wrote these rows.
            self.is_beyond = unsafe { self.has_sample_beyond(row, tile, [column, 16 * groups], limit) };
        }
        largest.min(LARGEST)
    }

    /// Whether a sample of the picture is too large for what follows: not one past its border, nor one of the first rows of a fresh start.
    ///
    /// # Safety
    /// The rows of `tile` are written, `count` columns from column `column` on.
    unsafe fn has_sample_beyond(&self, row: &RowOfTiles, tile: Tile, [column, count]: [usize; 2], limit: i32) -> bool {
        let level = row.level;
        let first = 2 * row.first as isize - lag(self.lossless) as isize;
        let is_right = row.first_right as isize..level.height as isize;
        let columns = count.min(level.width - (2 * SIDE * tile.number).saturating_sub(SHIFT));
        row.out[..row.rows_out(self.lossless)]
            .iter()
            .enumerate()
            .filter(|&(i, _)| is_right.contains(&(first + i as isize)))
            .any(|(_, out)| {
                // SAFETY: the caller's word.
                let samples = unsafe { std::slice::from_raw_parts(out.wrapping_add(column), columns) };
                goes_past(samples, limit)
            })
    }
}

fn widen(from: &[i16], to: &mut [i32]) {
    for (to, &number) in to.iter_mut().zip(from) {
        *to = number.into();
    }
}
