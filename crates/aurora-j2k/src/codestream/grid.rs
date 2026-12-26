//! The picture, its tiles and its components on the reference grid: what the SIZ segment says.

use super::fields::Fields;
use crate::picture::Error::{self, Damaged};
use std::ops::Range;

/// The most components that Part 1 allows.
const COMPONENTS: usize = 16384;
/// The most bits of a sample that it allows.
const DEPTH: u32 = 38;
/// The most tiles: their numbers have two bytes, and the last one is not theirs.
const TILES: u64 = 65535;

/// How the samples of a component are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Component {
    /// Bits of a sample. Whether it has a sign changes nothing to the pixels: it is brought between 0 and `2^depth - 1` either way.
    pub depth: u32,
    /// Distance from a sample to the next one on the reference grid, across and down.
    pub step: (u64, u64),
}

/// Columns, then rows.
pub type Area = (Range<u64>, Range<u64>);

#[derive(Debug, Clone, Default)]
pub struct Grid {
    pub picture: Area,
    /// The corner of the first tile, at or before that of the picture.
    first_tile: (u64, u64),
    tile_size: (u64, u64),
    pub components: Vec<Component>,
    /// The components in a row that have the same step: they all have samples in a tile, or none has.
    pub runs: Vec<Range<usize>>,
}

impl Grid {
    /// Bytes of memory that one of `count` components takes, at most: each of them may be a run by itself.
    pub fn memory(count: usize) -> usize {
        count * (size_of::<Component>() + size_of::<Range<usize>>())
    }

    /// From a SIZ segment, for `count` components.
    pub fn read(segment: &[u8], count: usize) -> Result<Grid, Error> {
        let mut fields = Fields(segment);
        let _profile = fields.u16()?;
        let mut number = || fields.u32().map(u64::from);
        let end = (number()?, number()?);
        let start = (number()?, number()?);
        let tile_size = (number()?, number()?);
        let first_tile = (number()?, number()?);
        let _count = fields.u16()?;
        // the first tile holds a part of the picture: so tiles have a size
        let holds = |first: u64, size: u64, start: u64| (first..first + size).contains(&start);
        let is_right = start.0 < end.0
            && start.1 < end.1
            && holds(first_tile.0, tile_size.0, start.0)
            && holds(first_tile.1, tile_size.1, start.1)
            && (1..=COMPONENTS).contains(&count);
        if !is_right {
            return Err(Damaged("the size of the picture"));
        }
        let mut components = Vec::with_capacity(count);
        for _ in 0..count {
            let (depth, across, down) = (fields.u8()?, fields.u8()?, fields.u8()?);
            // the high bit is the sign
            let depth = u32::from(depth & 127) + 1;
            if depth > DEPTH || across == 0 || down == 0 {
                return Err(Damaged("the size of a component"));
            }
            components.push(Component {
                depth,
                step: (across.into(), down.into()),
            });
        }
        let alike = |one: &Component, other: &Component| one.step == other.step;
        let mut runs = Vec::with_capacity(components.chunk_by(alike).count());
        for run in components.chunk_by(alike) {
            let start = runs.last().map_or(0, |last: &Range<usize>| last.end);
            runs.push(start..start + run.len());
        }
        let grid = Grid {
            picture: (start.0..end.0, start.1..end.1),
            first_tile,
            tile_size,
            components,
            runs,
        };
        if grid.tile_count() > TILES {
            return Err(Damaged("more tiles than can be numbered"));
        }
        Ok(grid)
    }

    fn tiles_across(&self) -> u64 {
        (self.picture.0.end - self.first_tile.0).div_ceil(self.tile_size.0)
    }

    pub fn tile_count(&self) -> u64 {
        self.tiles_across() * (self.picture.1.end - self.first_tile.1).div_ceil(self.tile_size.1)
    }

    /// The part of the picture that tile `number` holds.
    pub fn tile(&self, number: u64) -> Area {
        let cut = |first: u64, size: u64, index: u64, picture: &Range<u64>| {
            let start = first + index * size;
            start.max(picture.start)..(start + size).min(picture.end)
        };
        let across = self.tiles_across();
        (
            cut(self.first_tile.0, self.tile_size.0, number % across, &self.picture.0),
            cut(self.first_tile.1, self.tile_size.1, number / across, &self.picture.1),
        )
    }

    /// The samples of component `component` in `area`, once their picture is `discard` times halved, by their numbers on the component's
    /// own grid.
    pub fn samples(&self, area: &Area, component: usize, discard: u32) -> Area {
        let step = self.components[component].step;
        let cut = |side: &Range<u64>, step: u64| halved(side.start.div_ceil(step), discard)..halved(side.end.div_ceil(step), discard);
        (cut(&area.0, step.0), cut(&area.1, step.1))
    }

    /// Width and height of the picture of one component.
    pub fn component_size(&self, component: usize, discard: u32) -> (u64, u64) {
        let (columns, rows) = self.samples(&self.picture, component, discard);
        (columns.end - columns.start, rows.end - rows.start)
    }

    /// Width and height of the picture that comes out of the first `used` components: those of the largest of them.
    pub fn output_size(&self, used: usize, discard: u32) -> (u64, u64) {
        (0..used)
            .map(|component| self.component_size(component, discard))
            .fold((0, 0), |most, size| (most.0.max(size.0), most.1.max(size.1)))
    }
}

/// `value / 2^times`, rounded up: where a sample goes once the picture is halved `times` times, 33 at most.
pub fn halved(value: u64, times: u32) -> u64 {
    (value + (1 << times) - 1) >> times
}
