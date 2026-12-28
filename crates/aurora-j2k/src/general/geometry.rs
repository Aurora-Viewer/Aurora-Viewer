//! How a tile is cut: its components into resolutions, these into bands and precincts, and the precincts into blocks.
//!
//! Every size is computed on the grid where it belongs, from the edges of the tile on the reference grid: what is at an edge is never the
//! size of the tile divided by something.

use super::memory::{grow, held};
use super::packets::USED;
use super::purse::Purse;
use crate::codestream::{BlockStyle, Codestream, TileSettings, halved};
use crate::picture::Error::{self, Damaged};
use std::ops::Range;

/// Steps that it costs to see whether some components have samples in a tile; then for each of them; and for each resolution of one that is
/// not like the one before it.
const RUN_STEPS: u64 = 4;
const COMPONENT_STEPS: u64 = 16;
const RESOLUTION_STEPS: u64 = 32;

/// Columns, then rows, on the grid of a band.
type Area = (Range<u32>, Range<u32>);

/// One band of a component of a tile.
#[derive(Clone, Copy, Default, Debug)]
pub struct Band {
    /// 0 for the lowest one; else 1 high across, 2 high down, 3 both.
    pub kind: u8,
    /// Its first sample on its own grid, across and down, and its size.
    pub start: (u32, u32),
    pub size: (u32, u32),
    /// Bit-planes of its magnitudes, without those that a region of interest adds.
    pub planes: u32,
    /// The quantiser step, in units of the samples.
    pub step: f64,
}

/// One resolution of a component of a tile.
#[derive(Clone, Copy, Default, Debug)]
pub struct Resolution {
    pub start: (u32, u32),
    pub size: (u32, u32),
    bands: [Band; 3],
    /// The lowest one has one band, the others have three.
    is_lowest: bool,
    /// log2 of the sides of a block, and of those of a precinct.
    block_size: (u32, u32),
    pub precinct_size: (u32, u32),
    /// The first precinct, on their own grid, and how many there are across and down: none in a resolution without a sample.
    pub first_precinct: (u32, u32),
    pub precincts: (u32, u32),
    /// Precincts of the component in the resolutions below.
    pub precincts_below: u64,
}

/// A component of a tile.
#[derive(Clone, Copy, Debug)]
pub struct TileComponent {
    /// Its number in the file.
    pub number: u32,
    /// Its resolutions among those of the tile: the first one, and how many. Components that are alike have the same ones.
    first_resolution: usize,
    resolutions: usize,
    /// Which one of its resolutions the first one is.
    pub lowest: u32,
    pub levels: u32,
    pub style: BlockStyle,
    pub is_reversible: bool,
    /// Planes that its region of interest is moved up by.
    pub region_shift: u32,
    /// Precincts of the tile in the components before it, and its own.
    pub precincts_before: u64,
    precincts: u64,
}

/// The blocks of a band in one precinct.
pub struct BlockGrid {
    /// The samples of the band there, and the first ones of the whole band.
    samples: Area,
    band_start: (u32, u32),
    /// log2 of the sides of a block.
    block_size: (u32, u32),
    /// The first block on the grid of those of the band, and how many there are, across and down.
    first: (u32, u32),
    pub count: (u32, u32),
}

/// The components of a tile. The memory serves for the next one.
///
/// A file may have thousands of tiles, thousands of components and 33 resolutions, and next to nothing in each tile. So what holds no
/// sample is left out: what is listed has a packet, that is a byte of the file. There are two exceptions. The components that a picture may
/// use are always there, the first ones; and they have an empty resolution below those that hold something, for the wavelet to start from.
#[derive(Default)]
pub struct Geometry {
    pub components: Vec<TileComponent>,
    resolutions: Vec<Resolution>,
    /// Those of the component that has the most of them, listed or not.
    pub most_resolutions: u32,
}

impl Geometry {
    /// Cuts tile `number`, and gives how many precincts it has. This holds `memory` bytes at most.
    pub fn cut(
        &mut self,
        stream: &Codestream,
        number: u64,
        settings: TileSettings,
        purse: &mut Purse,
        memory: usize,
    ) -> Result<u64, Error> {
        const TOO_MANY: Error = Damaged("more precincts than can be numbered");
        self.components.clear();
        self.resolutions.clear();
        self.most_resolutions = 0;
        let mut free = memory.saturating_sub(self.held());
        let tile = stream.grid.tile(number);
        let mut precincts = 0u64;
        let mut before = None;
        let listed = stream.grid.runs.iter().flat_map(|run| {
            let (columns, rows) = stream.grid.samples(&tile, run.start, 0);
            let is_empty = columns.is_empty() || rows.is_empty();
            run.start..if is_empty { run.end.min(USED).max(run.start) } else { run.end }
        });
        purse.pay(RUN_STEPS * stream.grid.runs.len() as u64);
        for index in listed {
            if purse.is_overdrawn() {
                return Err(Error::TooLarge);
            }
            purse.pay(COMPONENT_STEPS);
            grow(&mut self.components, &mut free)?;
            let (own, component) = (index as u32, &stream.grid.components[index]);
            let (coding, quantiser, region_shift) = (settings.coding(own)?, settings.quantiser(own)?, settings.region_shift(own));
            // up to 16384 of them, most often all alike
            let all = (component, coding, quantiser, region_shift);
            if before.replace(all) == Some(all)
                && let Some(&twin) = self.components.last()
            {
                self.components.push(TileComponent {
                    number: own,
                    precincts_before: precincts,
                    ..twin
                });
                precincts = precincts.checked_add(twin.precincts).ok_or(TOO_MANY)?;
                continue;
            }
            let area = stream.grid.samples(&tile, index, 0);
            let first_resolution = self.resolutions.len();
            let mut own_precincts = 0u64;
            // (below one without a sample, none has any)
            let holds = |side: &Range<u64>, halvings: u32| halved(side.start, halvings) < halved(side.end, halvings);
            let is_filled = |&halvings: &u32| holds(&area.0, halvings) && holds(&area.1, halvings);
            let filled = (0..=coding.levels).take_while(is_filled).count() as u32;
            let empty = u32::from(index < USED && filled > 0);
            let lowest = (coding.levels + 1).saturating_sub(filled + empty);
            let levels = lowest..coding.levels + 1;
            purse.pay(RESOLUTION_STEPS * levels.len() as u64);
            for level in levels {
                let is_lowest = level == 0;
                let halvings = coding.levels - level;
                let mut bands = [Band::default(); 3];
                for (band, kind) in bands.iter_mut().zip(if is_lowest { 0..1 } else { 1..4u8 }) {
                    let step = quantiser.step(level, kind.into())?;
                    // log2 of what the wavelet multiplies the band by
                    let gain = [0, 1, 1, 2][usize::from(kind)];
                    let exponent = component.depth as i32 + gain - step.exponent as i32;
                    let (across, width) = high_or_low(&area.0, halvings, is_lowest, kind & 1 != 0);
                    let (down, height) = high_or_low(&area.1, halvings, is_lowest, kind & 2 != 0);
                    *band = Band {
                        kind,
                        start: (across, down),
                        size: (width, height),
                        planes: (quantiser.guard_bits + step.exponent).saturating_sub(1),
                        step: if coding.is_reversible {
                            1.0
                        } else {
                            2f64.powi(exponent) * (1.0 + f64::from(step.mantissa) / 2048.0)
                        },
                    };
                }
                let columns = halved(area.0.start, halvings)..halved(area.0.end, halvings);
                let rows = halved(area.1.start, halvings)..halved(area.1.end, halvings);
                let precinct_size = coding.precinct_size(level);
                // a precinct is half as wide in a high band, and a block does not go past it
                let half = u32::from(!is_lowest);
                let mut resolution = Resolution {
                    start: (columns.start as u32, rows.start as u32),
                    size: (
                        columns.end.saturating_sub(columns.start) as u32,
                        rows.end.saturating_sub(rows.start) as u32,
                    ),
                    bands,
                    is_lowest,
                    block_size: (
                        coding.block_size.0.min(precinct_size.0 - half),
                        coding.block_size.1.min(precinct_size.1 - half),
                    ),
                    precinct_size,
                    first_precinct: ((columns.start >> precinct_size.0) as u32, (rows.start >> precinct_size.1) as u32),
                    precincts: (0, 0),
                    precincts_below: own_precincts,
                };
                if resolution.size.0 > 0 && resolution.size.1 > 0 {
                    let count = |side: &Range<u64>, size: u32| (halved(side.end, size) - (side.start >> size)) as u32;
                    resolution.precincts = (count(&columns, precinct_size.0), count(&rows, precinct_size.1));
                    own_precincts = own_precincts.checked_add(resolution.precinct_count()).ok_or(TOO_MANY)?;
                }
                grow(&mut self.resolutions, &mut free)?;
                self.resolutions.push(resolution);
            }
            self.most_resolutions = self.most_resolutions.max(coding.levels + 1);
            self.components.push(TileComponent {
                number: own,
                first_resolution,
                resolutions: self.resolutions.len() - first_resolution,
                lowest,
                levels: coding.levels,
                style: coding.style,
                is_reversible: coding.is_reversible,
                region_shift,
                precincts_before: precincts,
                precincts: own_precincts,
            });
            precincts = precincts.checked_add(own_precincts).ok_or(TOO_MANY)?;
        }
        Ok(precincts)
    }

    /// The resolutions of a component that are listed, the lowest one first.
    pub fn resolutions(&self, component: usize) -> &[Resolution] {
        let TileComponent {
            first_resolution,
            resolutions,
            ..
        } = self.components[component];
        &self.resolutions[first_resolution..first_resolution + resolutions]
    }

    #[inline(always)]
    pub fn resolution(&self, component: usize, resolution: u32) -> &Resolution {
        let own = &self.components[component];
        &self.resolutions[own.first_resolution + (resolution - own.lowest) as usize]
    }

    /// How many precincts the `count` lowest resolutions of a component have together.
    pub fn precincts_below(&self, component: usize, count: u32) -> u64 {
        let own = &self.components[component];
        let Some(listed) = count.checked_sub(own.lowest) else { return 0 };
        let next = self.resolutions(component).get(listed as usize);
        next.map_or(own.precincts, |resolution| resolution.precincts_below)
    }

    /// The component and the resolution of a precinct of the tile, and its number there.
    pub fn precinct(&self, precinct: u64) -> (&TileComponent, &Resolution, u64) {
        // those without a precinct come before the one that has it
        let index = self.components.partition_point(|component| component.precincts_before <= precinct) - 1;
        let precinct = precinct - self.components[index].precincts_before;
        let own = self.resolutions(index);
        let resolution = &own[own.partition_point(|resolution| resolution.precincts_below <= precinct) - 1];
        (&self.components[index], resolution, precinct - resolution.precincts_below)
    }

    /// Bytes that it holds on to.
    pub fn held(&self) -> usize {
        held(&self.components) + held(&self.resolutions)
    }
}

/// Where a band starts along one side, and how long it is there. `side`: that of the component; `halvings`: those of the resolution that
/// the band belongs to.
fn high_or_low(side: &Range<u64>, halvings: u32, is_lowest: bool, is_high: bool) -> (u32, u32) {
    // a band above the lowest one is the low or the high half of its resolution: the even samples, or the odd ones
    let times = halvings + u32::from(!is_lowest);
    let edge = |place: u64| {
        if is_high {
            (place + (1 << (times - 1)) - 1) >> times
        } else {
            halved(place, times)
        }
    };
    let start = edge(side.start);
    (start as u32, edge(side.end).saturating_sub(start) as u32)
}

impl Resolution {
    pub fn bands(&self) -> &[Band] {
        &self.bands[..if self.is_lowest { 1 } else { 3 }]
    }

    pub fn precinct_count(&self) -> u64 {
        u64::from(self.precincts.0) * u64::from(self.precincts.1)
    }

    /// The samples of band `band` in precinct `precinct`, row by row. An empty one lies in the band all the same.
    fn precinct_area(&self, band: usize, precinct: u64) -> Area {
        let (band, half) = (&self.bands[band], u32::from(!self.is_lowest));
        let across = u64::from(self.precincts.0);
        let cut = |index: u64, size: u32, start: u32, length: u32| {
            let size = size - half;
            let (from, end) = (index << size, u64::from(start) + u64::from(length));
            let edge = |place: u64| place.max(start.into()).min(end) as u32;
            edge(from)..edge(from + (1 << size))
        };
        let (column, row) = (precinct % across, precinct / across);
        (
            cut(
                u64::from(self.first_precinct.0) + column,
                self.precinct_size.0,
                band.start.0,
                band.size.0,
            ),
            cut(
                u64::from(self.first_precinct.1) + row,
                self.precinct_size.1,
                band.start.1,
                band.size.1,
            ),
        )
    }

    /// How many rows of blocks a band has.
    pub fn block_row_count(&self, band: usize) -> u32 {
        let Band { start, size, .. } = self.bands[band];
        if size.0 == 0 || size.1 == 0 {
            return 0;
        }
        ((start.1 + (size.1 - 1)) >> self.block_size.1) - (start.1 >> self.block_size.1) + 1
    }

    /// The first row of samples of row `row` of the blocks of a band, counted from the first one of the band; past the last one, the end of
    /// the band.
    pub fn block_row_start(&self, band: usize, row: u32) -> u32 {
        let Band { start, size, .. } = self.bands[band];
        let edge = (u64::from(start.1 >> self.block_size.1) + u64::from(row)) << self.block_size.1;
        edge.saturating_sub(start.1.into()).min(size.1.into()) as u32
    }

    /// Where row `row` of the blocks of a band is on their grid, and the precincts that it goes through.
    pub fn block_row_place(&self, band: usize, row: u32) -> (u32, Range<u64>) {
        let row = (self.bands[band].start.1 >> self.block_size.1) + row;
        let precinct_size = self.precinct_size.1 - u32::from(!self.is_lowest);
        let precinct_row = ((u64::from(row) << self.block_size.1) >> precinct_size) - u64::from(self.first_precinct.1);
        let first = precinct_row * u64::from(self.precincts.0);
        (row, first..first + u64::from(self.precincts.0))
    }

    /// The blocks of band `band` in precinct `precinct`; `None` when it has no sample there.
    pub fn blocks(&self, band: usize, precinct: u64) -> Option<BlockGrid> {
        let samples = self.precinct_area(band, precinct);
        if samples.0.is_empty() || samples.1.is_empty() {
            return None;
        }
        let first = |side: &Range<u32>, size: u32| side.start >> size;
        let count = |side: &Range<u32>, size: u32| ((side.end - 1) >> size) - (side.start >> size) + 1;
        Some(BlockGrid {
            band_start: self.bands[band].start,
            block_size: self.block_size,
            first: (first(&samples.0, self.block_size.0), first(&samples.1, self.block_size.1)),
            count: (count(&samples.0, self.block_size.0), count(&samples.1, self.block_size.1)),
            samples,
        })
    }
}

impl BlockGrid {
    /// Which of its rows that one of the grid of the band is.
    pub fn row(&self, row: u32) -> u32 {
        row - self.first.1
    }

    /// The samples of block `index`, row by row: its columns and rows, counted from the first ones of the band.
    pub fn block(&self, index: u32) -> Area {
        let cut = |index: u32, size: u32, side: &Range<u32>, band_start: u32| {
            let from = u64::from(index) << size;
            let end = (from + (1 << size)).min(side.end.into()) as u32;
            (from as u32).max(side.start) - band_start..end - band_start
        };
        let (column, row) = (index % self.count.0, index / self.count.0);
        (
            cut(self.first.0 + column, self.block_size.0, &self.samples.0, self.band_start.0),
            cut(self.first.1 + row, self.block_size.1, &self.samples.1, self.band_start.1),
        )
    }
}
