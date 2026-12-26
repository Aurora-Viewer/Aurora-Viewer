//! A strip, row of tiles after row of tiles: each level makes its next rows when the one below it needs them.

use super::level::{Level, Progress};
use super::memory::Above;
use super::run::BlocksOfTile;
use super::tile::STATE_ROWS;
use super::{RING, StripMaker};
use crate::bands::across::ROWS;
use crate::bands::layout::{Layout, band_number};
use crate::bands::lifting::{LARGEST_COEFFICIENT, Peaks, lag};
use crate::bands::{Decoded, Mip};
use crate::block::{Cell, SIDE};
use std::ops::Range;

/// What a call makes: the rows `range` of the picture.
pub struct Rows<'a> {
    pub layout: &'a Layout,
    pub samples: Samples<'a>,
    pub range: Range<usize>,
    pub picture: *mut u8,
}

/// Where the samples of the blocks are.
pub enum Samples<'a> {
    /// All there, in the cells of whoever decoded them.
    Decoded(&'a [Decoded]),
    /// Somewhere else: they come to the cells of the maker when a strip needs them.
    Read(&'a mut ReadBlock<'a>),
}

/// Puts the samples of a block of the texture in a cell, and says where they are, as a block machine does. `None` if it cannot.
pub type ReadBlock<'a> = dyn FnMut(usize, &mut Cell) -> Option<u64> + 'a;

/// A row of tiles of a level, all components together.
pub struct RowOfTiles<'a> {
    pub level: &'a Level,
    /// The first of the pairs of rows of its bands that they take, and how many there are: up to [`ROWS`].
    pub first: usize,
    pub count: usize,
    /// `Some` for the last ones of the level, with whether its last row is a high one.
    pub end: Option<bool>,
    /// Those that nobody reads are before this one: a strip that starts in the middle of a picture throws them away.
    pub first_right: usize,
    /// Where the first row is in a cell, and in its map.
    pub in_cell: usize,
    pub in_map: u32,
    /// Where the rows that come out go, for the first component: the sample of the first tile that is `SHIFT` columns before the picture.
    /// That of the next tile is `tile_step` further. There may be more rows here than come out.
    pub out: &'a [*mut i16],
    pub tile_step: usize,
}

impl RowOfTiles<'_> {
    /// Rows that come out of it, those that do not exist included.
    pub fn rows_out(&self, lossless: bool) -> usize {
        2 * self.count + if self.end.is_some() { lag(lossless) } else { 0 }
    }

    /// The peaks of a tile for the rows below it: its `own`, or `all` of them, with those of the rows above.
    #[inline(always)]
    pub fn left_below(&self, own: Peaks, all: Peaks) -> Peaks {
        if self.count < STATE_ROWS { all } else { own }
    }
}

/// The pixels that a row of tiles gives.
pub struct Painting<'a> {
    pub picture: *mut u8,
    /// The row of the picture that the first row of the buffers is.
    pub first: isize,
    /// Those of the strip; and those of the next one, that wait aside.
    pub rows: Range<usize>,
    pub ahead: Range<usize>,
    /// The first mip and its rows, when the tiles are whole groups of its pixels: it is then made with them.
    pub mip: Option<&'a Mip>,
    pub mip_rows: Range<usize>,
}

impl StripMaker {
    /// # Safety
    /// As for [`StripMaker::alone`] or [`StripMaker::next`], for the rows of `rows`.
    pub(super) unsafe fn strip(&mut self, strip: usize, rows: &mut Rows, is_alone: bool) {
        let layout = rows.layout;
        let depth = layout.shape.levels;
        assert_eq!(self.levels.len(), depth + 1, "another picture than that of `start`");
        // after the strip before it, by the same hands: nothing to make again
        let goes_on = is_alone && self.follows == (strip, true);
        self.follows = (strip + 1, is_alone);
        if is_alone || strip == 0 {
            for (level, made) in self.rows_made.iter_mut().enumerate() {
                *made = rows.range.start >> level;
            }
        }
        // what the levels know of their blocks still holds if these are in the cells of the maker
        let reads = matches!(rows.samples, Samples::Read(_));
        if !(reads && self.has_read) {
            self.progress.iter_mut().for_each(|progress| progress.row_of_blocks = None);
        }
        self.has_read = reads;
        if depth == 0 {
            // SAFETY: the caller's word.
            unsafe { self.row_of_blocks(rows, layout.strips()[strip].rows.clone()) }
            return;
        }

        let reads = layout.reads(strip, is_alone);
        for resolution in 1..=depth {
            // the rows that the level below wants, or the strip itself
            let first_right = if resolution < depth {
                reads[resolution + 1].start
            } else {
                rows.range.start
            };
            let progress = &mut self.progress[resolution];
            progress.stop = reads[resolution].end;
            if !goes_on && (is_alone || strip == 0) {
                progress.next = reads[resolution].start;
                progress.is_fresh = true;
                progress.first_right = first_right;
                let level = &self.levels[resolution];
                for run in &mut self.runs[level.runs..][..self.components] {
                    run.above_all = Above::default();
                }
                self.tiles.memory.above[level.above..][..self.components * level.tiles].fill(Above::default());
            }
        }
        if goes_on {
            let made = self.rows_made_of(depth);
            // SAFETY: the caller's word for the rows of this strip; the strip before it made those of `ahead`.
            unsafe {
                self.painter
                    .bring_rows_ahead(layout, rows.range.start..made.min(rows.range.end), rows.picture)
            }
        }
        self.painter.start_strip();
        while self.progress[depth].next < self.progress[depth].stop {
            // SAFETY: the caller's word.
            unsafe { self.row_of_tiles(rows, depth) }
        }
    }

    /// Rows of the picture of a level that are made.
    fn rows_made_of(&self, resolution: usize) -> usize {
        let (level, next) = (&self.levels[resolution], self.progress[resolution].next);
        if next == level.pairs {
            level.height
        } else {
            (2 * next).saturating_sub(lag(self.lossless))
        }
    }

    /// Finds a row of blocks for the tiles of a level.
    pub(super) fn find_blocks(&mut self, rows: &mut Rows, resolution: usize, row: usize) {
        let layout = rows.layout;
        let (level, progress) = (&self.levels[resolution], &mut self.progress[resolution]);
        progress.row_of_blocks = Some(row);
        // (for the strips that read them; there may be none)
        let mut next_cells = self.first_cell.wrapping_add(level.cells);
        for component in 0..self.components {
            let mut loudest = [0; 4];
            let tiles = &mut self.tiles.blocks[level.blocks + component * level.tiles..][..level.tiles];
            tiles.fill(BlocksOfTile::NONE);
            for kind in level.kinds(resolution) {
                let cells = next_cells;
                next_cells = cells.wrapping_add(level.tiles);
                let number = if kind == 0 { 0 } else { band_number(resolution, kind) };
                let band = &layout.bands[number];
                if row >= band.down {
                    continue;
                }
                let first = layout.place_of(component, number, row, 0);
                for (column, tile) in tiles[..band.across].iter_mut().enumerate() {
                    let Some((block, planes)) = layout.content(first + column).get() else {
                        continue;
                    };
                    let Decoded { cell, map } = match &mut rows.samples {
                        Samples::Decoded(blocks) => blocks[block],
                        Samples::Read(read) => {
                            let cell = cells.wrapping_add(column);
                            // SAFETY: there are as many as `set_levels` said, and this one had a block of the row before, which the tiles
                            // of this level are through with.
                            let map = read(block, unsafe { &mut *cell });
                            self.tiles.is_beyond |= map.is_none();
                            Decoded {
                                cell,
                                map: map.unwrap_or(0),
                            }
                        }
                    };
                    if map == 0 {
                        continue;
                    }
                    let most = level.scales[component][kind].most(planes);
                    (tile.cells[kind], tile.maps[kind], tile.most[kind]) = (cell.cast_const().cast(), map, most);
                    loudest[kind] = loudest[kind].max(most);
                }
            }
            for tile in tiles {
                tile.note_what_tiles_hold();
            }
            self.tiles.is_beyond |= loudest.iter().any(|&most| most > LARGEST_COEFFICIENT);
            if resolution > 0 {
                self.runs[level.runs + component].loudest = loudest;
            }
        }
    }

    /// The next row of tiles of a level, after what it reads of the level above.
    ///
    /// # Safety
    /// As for [`StripMaker::strip`].
    unsafe fn row_of_tiles(&mut self, rows: &mut Rows, resolution: usize) {
        let layout = rows.layout;
        let Progress { next: first, stop, .. } = self.progress[resolution];
        let end = ((first / ROWS + 1) * ROWS).min(stop);
        assert!(first < end, "a level has no more rows to give");
        if self.levels[resolution].is_ringed {
            while self.rows_made_of(resolution - 1) < end {
                // SAFETY: the caller's word.
                unsafe { self.row_of_tiles(rows, resolution - 1) }
            }
        }
        if self.progress[resolution].row_of_blocks != Some(first / SIDE) {
            self.find_blocks(rows, resolution, first / SIDE);
        }

        // the rows of the picture of the level that come out
        let level = &self.levels[resolution];
        let late = lag(self.lossless);
        let first_out = 2 * first as isize - late as isize;
        let is_last = end == level.pairs;
        let made = first_out.max(0) as usize..if is_last { level.height } else { (2 * end).saturating_sub(late) };
        let row = RowOfTiles {
            level,
            first,
            count: end - first,
            // (a picture of one row is a constant: a low row, and a high one of zeros)
            end: is_last.then_some(level.height.is_multiple_of(2) || level.height == 1),
            first_right: self.progress[resolution].first_right,
            in_cell: first % SIDE * SIDE,
            in_map: (first % SIDE / 8 * 8) as u32,
            // (those that do not exist take the places of rows of the ring that are not there yet, or not any more)
            out: if level.is_finest {
                &level.rows_out
            } else {
                &level.rows_out[first_out as usize % RING..]
            },
            tile_step: if level.is_finest { 0 } else { 2 * SIDE },
        };
        // (those of the level above come just before these)
        let (runs_before, runs) = self.runs.split_at_mut(level.runs);
        let runs = &mut runs[..self.components];
        for run in runs.iter_mut() {
            let above = level.is_ringed.then(|| &runs_before[level.runs - self.components + run.component]);
            run.start_row(&row, above, self.tiles.is_always_wide);
        }
        let painting = level
            .is_finest
            .then(|| self.painter.painting(rows, first_out, made.clone(), self.rows_made[1]));
        for number in 0..level.tiles {
            let place = level.place_of(number);
            for run in runs.iter_mut() {
                if self.asks_in_advance {
                    let next = if run.component + 1 < self.components { level.tiles } else { 0 };
                    self.tiles.ask_for_the_next(&row, run, number, next);
                }
                // SAFETY: the caller's word.
                unsafe { self.tiles.tile(&row, run, number, place) }
            }
            if let Some(painting) = &painting {
                let is_last = number + 1 == level.tiles;
                let samples = self.tiles.samples();
                // SAFETY: the caller's word, and the samples are in the buffers.
                unsafe { self.painter.paint_tile(layout, painting, samples, number, is_last) }
            }
        }

        let progress = &mut self.progress[resolution];
        progress.next = end;
        let is_fresh = std::mem::take(&mut progress.is_fresh);
        for run in runs {
            run.end_row(&made, is_fresh);
        }
        let Some(painting) = painting else {
            self.check_smaller_size(resolution, made);
            return;
        };
        if !painting.rows.is_empty() {
            if painting.mip.is_some() {
                self.rows_made[1] = painting.mip_rows.end;
            }
            // SAFETY: the caller's word.
            unsafe { self.halve_rows(layout, rows.picture, painting.rows.end) }
        }
    }
}
