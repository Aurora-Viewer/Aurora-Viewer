//! A level of the wavelets, and how far a strip is there.

use super::run::{BlocksOfTile, Run};
use super::{HOLD, LARGEST, PAST, RING, StripMaker};
use crate::bands::across::{ROW, RightBorder, SHIFT, Sides};
use crate::bands::colour::{CHROMA, UNIT};
use crate::bands::down::ROWS_OUT;
use crate::bands::layout::{Layout, band_number};
use crate::bands::lifting::{GAIN, Scale, lag};
use crate::block::SIDE;
use std::ops::Range;

/// The places of a tile in its row, for [`Level::sides`]: the first one, one inside, and the last one, that may be the first one too.
pub const FIRST: usize = 0;
pub const INSIDE: usize = 1;
pub const LAST: usize = 2;

/// One level of the wavelets, the same for all the components, whose picture is that of a resolution. Number 0 is no level: it only has the
/// blocks of a picture without wavelets.
#[derive(Default)]
pub struct Level {
    /// Columns and rows of its picture.
    pub width: usize,
    pub height: usize,
    /// Pairs of rows of its bands. The last one has no high row when the height is odd.
    pub pairs: usize,
    pub is_lossless: bool,
    /// Its low samples come from the level above, through the ring of that one; else from blocks.
    pub is_ringed: bool,
    pub is_finest: bool,

    /// Tiles across: a column of blocks each.
    pub tiles: usize,
    /// What the borders of the picture do, by place in the row; and the groups of sixteen columns that a tile gives to the picture there.
    pub sides: [Sides; 3],
    pub groups_down: [usize; 3],
    /// The mirror past the right border needs columns of the tile before the last one.
    pub looks_back: bool,
    /// How the samples of its four bands become units, by component.
    pub scales: [[Scale; 4]; 4],

    /// Where things are in the memory of the maker, those of a component after those of another: the states of the columns, the ring of its
    /// rows, what is above its tiles, what they know of their blocks, the cells of these when the strips read them, and its runs.
    pub states: usize,
    pub states_each: usize,
    pub ring: usize,
    /// Numbers in those of a component: [`RING`] of them, `stride` apart.
    pub ring_each: usize,
    pub stride: usize,
    pub above: usize,
    pub blocks: usize,
    pub cells: usize,
    pub runs: usize,
    /// Where the rows that come out go, for the first component, from `SHIFT` columns before the picture on: those of the ring, then its
    /// first ones again; or those of the buffer of samples, for the finest level.
    pub rows_out: Vec<*mut i16>,
}

/// How far a strip is, in a level.
#[derive(Clone, Default)]
pub struct Progress {
    /// The next pair of rows, and where the strip stops.
    pub next: usize,
    pub stop: usize,
    /// Nothing was made above `next`: the states are empty, and the first rows that come out are rubbish, that nobody reads: those before
    /// `first_right`.
    pub is_fresh: bool,
    pub first_right: usize,
    /// The row of blocks that the tiles know.
    pub row_of_blocks: Option<usize>,
}

impl Level {
    /// Becomes the level of `resolution`, 1 at least and `depth` at most, but for its scales and its places in memory.
    fn set(&mut self, [width, height]: [usize; 2], resolution: usize, depth: usize, lossless: bool) {
        // never fewer low columns than high ones
        let (low_columns, high_columns) = (width.div_ceil(2), width / 2);
        let tiles = low_columns.div_ceil(SIDE);
        let before = SIDE * (tiles - 1);
        // where the mirror puts a column of the picture, in its band. (A picture of one column is a constant: a low sample, and a high one
        // at zero.)
        let mirrored = |column: usize| {
            if width == 1 {
                return 0;
            }
            let period = 2 * (width - 1);
            (column % period).min(period - column % period) / 2
        };
        let after = [2 * low_columns, 2 * high_columns + 1];
        let border = RightBorder::new(
            [low_columns - before, high_columns - before],
            after.map(|column| [column, column + 2].map(|column| mirrored(column) as isize - before as isize)),
        );
        (self.width, self.height, self.pairs) = (width, height, height.div_ceil(2));
        (self.is_lossless, self.is_ringed, self.is_finest) = (lossless, resolution > 1, resolution == depth);
        self.tiles = tiles;
        self.looks_back = border.reaches_back != [false; 2];
        let last_groups = [lag(lossless), SHIFT].map(|late| (width - 2 * before + late).div_ceil(16));
        let whole = Sides {
            is_first: false,
            groups: SIDE / 8,
            border: None,
        };
        self.sides[FIRST] = Sides { is_first: true, ..whole };
        self.sides[INSIDE] = whole;
        self.sides[LAST] = Sides {
            is_first: tiles == 1,
            groups: last_groups[0],
            border: Some(border),
        };
        // (the first sixteen columns that come out of the first tile are before the picture)
        self.groups_down = [SIDE / 8 - 1, SIDE / 8, last_groups[1] - usize::from(tiles == 1)];
    }

    /// The bands that come from blocks, by their kinds. There are all four, but for the low one that comes from the level above; a picture
    /// without wavelets, whose level is that of `resolution` 0, has that one alone.
    pub fn kinds(&self, resolution: usize) -> Range<usize> {
        usize::from(self.is_ringed)..if resolution == 0 { 1 } else { 4 }
    }

    /// The place of tile `number` in its row.
    #[inline(always)]
    pub fn place_of(&self, number: usize) -> usize {
        if number + 1 == self.tiles {
            LAST
        } else if number == 0 {
            FIRST
        } else {
            INSIDE
        }
    }
}

impl StripMaker {
    /// Prepares the levels of a picture, and the memory that they want.
    pub(super) fn set_levels(&mut self, layout: &Layout) {
        let depth = layout.shape.levels;
        let components = self.components;
        self.levels.resize_with(depth + 1, Level::default);
        self.progress.resize_with(depth + 1, Progress::default);
        self.runs.clear();

        let blocks_across = layout.bands[0].across;
        let coarsest_scales = self.scales(layout, |unit| {
            let of_picture = if self.lossless {
                Scale::HALF
            } else {
                Scale::new(0.5 * layout.shape.steps[0] * unit)
            };
            [of_picture; 4]
        });
        let coarsest = &mut self.levels[0];
        (coarsest.tiles, coarsest.scales, coarsest.is_ringed) = (blocks_across, coarsest_scales, false);
        coarsest.blocks = 0;
        let (mut numbers, mut above, mut runs) = (0, 0, 0);
        let mut blocks = if depth == 0 { components * blocks_across } else { 0 };
        self.cells_wanted = blocks;
        for resolution in 1..=depth {
            let scales = self.scales(layout, |unit| self.scales_of_level(layout, resolution, unit));
            let level = &mut self.levels[resolution];
            level.set(layout.sizes[resolution], resolution, depth, self.lossless);
            level.scales = scales;
            level.states_each = (8 * level.tiles + 1) * HOLD;
            (level.states, level.above, level.blocks, level.runs) = (numbers, above, blocks, runs);
            level.cells = self.cells_wanted;
            self.cells_wanted += level.kinds(resolution).len() * components * level.tiles;
            numbers += components * level.states_each;
            above += components * level.tiles;
            blocks += components * level.tiles;
            runs += components;
        }
        for level in self.levels.iter_mut().skip(1) {
            level.ring = numbers;
            level.stride = (SHIFT + level.width + PAST).next_multiple_of(32) + 32;
            // (the rows of the finest one go to the colours)
            level.ring_each = if level.is_finest { 0 } else { RING * level.stride };
            numbers += components * level.ring_each;
        }
        self.tiles.memory.reserve(numbers, above);
        if self.tiles.blocks.len() < blocks {
            self.tiles.blocks.resize(blocks, BlocksOfTile::NONE);
        }

        let (numbers, buffers) = (self.tiles.memory.numbers(), self.tiles.memory.buffers());
        for level in self.levels.iter_mut().skip(1) {
            level.rows_out.clear();
            if level.is_finest {
                // SAFETY: the buffers are always there; only the place of a part is made here.
                let samples = unsafe { &raw mut (*buffers).samples }.cast::<i16>();
                level.rows_out.extend((0..ROWS_OUT).map(|row| samples.wrapping_add(row * ROW)));
            } else {
                let ring = numbers.wrapping_add(level.ring);
                let rows = (0..RING + ROWS_OUT).map(|row| ring.wrapping_add(row % RING * level.stride));
                level.rows_out.extend(rows);
            }
        }
        for resolution in 1..=depth {
            let level = &self.levels[resolution];
            let level_above = level.is_ringed.then(|| &self.levels[resolution - 1]);
            for component in 0..components {
                let limit = if level.is_finest {
                    self.largest_samples[component]
                } else {
                    LARGEST
                };
                self.runs.push(Run::new(level, level_above, component, limit, numbers, buffers));
            }
        }
    }

    /// The scales of all the components, made by `of(units in a grey level)`.
    fn scales(&self, layout: &Layout, of: impl Fn(f64) -> [Scale; 4]) -> [[Scale; 4]; 4] {
        let grey = of(UNIT);
        if layout.shape.has_colour_transform && !self.lossless {
            let colour = of(UNIT * CHROMA);
            [grey, colour, colour, grey]
        } else {
            [grey; 4]
        }
    }

    fn scales_of_level(&self, layout: &Layout, resolution: usize, unit: f64) -> [Scale; 4] {
        // the low samples come in times K and the high ones over K, in both directions
        let gains = [1.0 / (GAIN * GAIN), 1.0, 1.0, GAIN * GAIN];
        std::array::from_fn(|kind| {
            let is_from_ring = kind == 0 && resolution > 1;
            if is_from_ring {
                // from the level above they come as they are, and take a part of themselves on top
                let more = if self.lossless { 0.0 } else { (gains[0] - 1.0) * 32768.0 };
                return Scale {
                    whole: 1,
                    part: more.round() as i32,
                };
            }
            if self.lossless {
                return Scale::HALF;
            }
            // the low band that comes from blocks is that of resolution 0; and samples come in halves of a step
            let band = if kind == 0 { 0 } else { band_number(resolution, kind) };
            Scale::new(0.5 * layout.shape.steps[band] * unit * gains[kind])
        })
    }
}
