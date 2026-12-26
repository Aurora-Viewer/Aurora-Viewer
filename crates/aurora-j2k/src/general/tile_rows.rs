//! The rows of a tile: from those of its bands to the bytes of its components.

use super::any_block::BlockShape;
use super::block_rows::{BandRows, BlockRows, Store};
use super::frame::Frame;
use super::geometry::{Geometry, Resolution};
use super::packets::{Packets, USED};
use super::sample::{I32_BITS, Sample, gain};
use super::to_bytes::ToBytes;
use super::wavelet::{self, Bands, Columns, Level};
use super::wide::wide;
use std::ops::Range;

/// The numbers that a component is made with, from the narrowest ones on.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Numbers {
    I32,
    I64,
    F32,
}

/// A component of a tile: how it is made, and where it goes.
struct ComponentPlan {
    numbers: Numbers,
    /// Levels of the wavelet to undo.
    levels: usize,
    /// Its lowest band among those of the store; the others come after it.
    first_band: usize,
    /// The columns and rows of its own picture that the tile has.
    columns: Range<usize>,
    rows: Range<usize>,
    /// No block of it holds anything: it is grey.
    is_grey: bool,
}

impl ComponentPlan {
    /// Whether all its rows are made at once, when the first one is asked.
    fn is_small(&self) -> bool {
        wavelet::is_small(self.columns.len(), self.rows.len())
    }

    /// Samples that are made at a time.
    fn sample_count(&self) -> usize {
        self.columns.len() * if self.is_small() { self.rows.len() } else { 1 }
    }
}

/// What is to be made of a tile.
pub struct TilePlan {
    components: Vec<ComponentPlan>,
    /// The first three components are a luma and two chromas.
    has_colours: bool,
}

impl TilePlan {
    /// That of tile `number`, whose bands go to `store`; `index_of_tile`: which one it is of the tiles that the store serves.
    pub fn new(frame: &Frame, number: u64, packets: &Packets, index_of_tile: usize, store: &mut Store) -> TilePlan {
        let (stream, geometry) = (frame.stream, &packets.geometry);
        let grid = &stream.grid.components;
        // the transform of unlike components makes no sense: an encoder cannot have done it
        let is_like_first = |component: usize| {
            geometry.components[component].is_reversible == geometry.components[0].is_reversible && grid[component].step == grid[0].step
        };
        let packaging = stream.settings(&stream.tiles[&number]).packaging();
        let has_colours =
            frame.used >= 3 && is_like_first(1) && is_like_first(2) && packaging.is_ok_and(|packaging| packaging.has_colour_transform);

        let mut components: Vec<ComponentPlan> = vec![];
        for (component, depth) in grid.iter().map(|component| component.depth).enumerate().take(frame.used) {
            let own = &geometry.components[component];
            let (columns, rows) = frame.tile(number, component);
            // those that the picture needs, if the tile holds some of it
            let resolutions = if columns.is_empty() || rows.is_empty() {
                &[]
            } else {
                &geometry.resolutions(component)[..=(own.levels - frame.discard - own.lowest) as usize]
            };
            let levels = resolutions.len().saturating_sub(1);
            // the numbers hold both what the bands may bring and what the depth asks for
            let planes = resolutions
                .iter()
                .flat_map(Resolution::bands)
                .map(|band| band.planes)
                .max()
                .unwrap_or(0);
            let numbers = if !own.is_reversible {
                Numbers::F32
            } else if planes.max(depth) <= I32_BITS {
                Numbers::I32
            } else {
                Numbers::I64
            };
            let first_band = store.band_count();
            let turn = if frame.is_aligned || (has_colours && component < 3) {
                0
            } else {
                component as u32
            };
            // what the levels above a resolution multiply all that lies below them by
            let mut above = vec![1.0; levels + 1];
            for level in (0..levels).rev() {
                above[level] = above[level + 1] * gain(0, resolutions[level + 1].size);
            }
            let is_grey = !packets.fills(component);
            for (level, resolution) in resolutions.iter().enumerate() {
                let halvings = levels - level + usize::from(level > 0);
                // (the first one may be an empty one with three bands: any of them does for a lowest band without a sample)
                let bands = if level == 0 { &resolution.bands()[..1] } else { resolution.bands() };
                for (index, band) in bands.iter().enumerate() {
                    let own_gain = if level == 0 { 1.0 } else { gain(band.kind, resolution.size) };
                    store.add_band(BandRows {
                        tile: index_of_tile,
                        component,
                        resolution: own.lowest as usize + level,
                        band: index,
                        shape: BlockShape {
                            width: 0,
                            height: 0,
                            band: band.kind,
                            style: own.style,
                            planes: 0,
                            region_shift: own.region_shift,
                            band_planes: band.planes,
                        },
                        is_lossless: own.is_reversible,
                        scale: (band.step * 0.5 * own_gain * above[level]) as f32,
                        turn,
                        halvings: halvings as u32,
                        block_rows: if is_grey { 0 } else { resolution.block_row_count(index) },
                    });
                }
            }
            components.push(ComponentPlan {
                numbers,
                levels,
                first_band,
                columns,
                rows,
                is_grey,
            });
        }
        if has_colours {
            // they are made together, with the same numbers
            let numbers = components[..3].iter().map(|component| component.numbers).max();
            let is_grey = components[..3].iter().all(|component| component.is_grey);
            for component in &mut components[..3] {
                component.numbers = numbers.unwrap_or(component.numbers);
                component.is_grey = is_grey;
            }
        }
        TilePlan { components, has_colours }
    }

    /// The components by groups: those of a group are made together.
    pub fn groups(&self) -> impl Iterator<Item = Range<usize>> + Clone {
        let colours = if self.has_colours { 3 } else { 0 };
        (self.has_colours)
            .then_some(0..3)
            .into_iter()
            .chain((colours..self.components.len()).map(|component| component..component + 1))
    }

    /// The columns and rows that the tile has in the picture of a component.
    pub fn place(&self, component: usize) -> (Range<usize>, Range<usize>) {
        let ComponentPlan { columns, rows, .. } = &self.components[component];
        (columns.clone(), rows.clone())
    }
}

/// The levels of one component, and its row; or all its rows, when it is small.
#[derive(Default)]
struct Chain<T> {
    levels: Vec<Level<T>>,
    row: Vec<T>,
}

impl<T: Sample> Chain<T> {
    fn start(&mut self, plan: &ComponentPlan, resolutions: &[Resolution]) {
        self.row.clear();
        self.row.resize(plan.sample_count(), T::default());
        if self.levels.len() < plan.levels {
            self.levels.resize_with(plan.levels, Level::default);
        }
        for (level, resolution) in self.levels.iter_mut().zip(&resolutions[1..=plan.levels]) {
            level.start(resolution.start, resolution.size);
        }
    }
}

/// Makes the rows of one tile after the other. The memory serves for the next one.
#[derive(Default)]
pub struct TileRows {
    narrow: [Chain<i32>; USED],
    long: [Chain<i64>; USED],
    real: [Chain<f32>; USED],
    /// The last row that was made of each component; or all its rows, when it is small.
    bytes: [Vec<u8>; USED],
}

/// The bands of a component of a tile.
struct ComponentBands<'a, 'b> {
    blocks: &'a mut BlockRows<'b>,
    first: usize,
}

impl<T: Sample> Bands<T> for ComponentBands<'_, '_> {
    fn row(&mut self, band: usize, row: usize, out: &mut [T]) {
        self.blocks.row(self.first + band, row, out);
    }
    fn all(&mut self, band: usize, stride: usize, out: &mut [T]) {
        self.blocks.all(self.first + band, stride, out);
    }
}

impl TileRows {
    /// Another tile starts.
    pub fn start(&mut self, plan: &TilePlan, geometry: &Geometry, to_bytes: &[ToBytes]) {
        for (index, component) in plan.components.iter().enumerate() {
            let bytes = &mut self.bytes[index];
            bytes.clear();
            bytes.resize(component.sample_count(), to_bytes[index].grey());
            let resolutions = geometry.resolutions(index);
            match component.numbers {
                _ if component.is_grey => {}
                Numbers::I32 => self.narrow[index].start(component, resolutions),
                Numbers::I64 => self.long[index].start(component, resolutions),
                Numbers::F32 => self.real[index].start(component, resolutions),
            }
        }
    }

    /// Makes row `row` of a group of components, for [`TileRows::row`]; the rows are asked one after the other.
    pub fn make(&mut self, plan: &TilePlan, group: Range<usize>, row: usize, blocks: &mut BlockRows, to_bytes: &[ToBytes]) {
        let components = &plan.components[group.clone()];
        // some bytes are there already: the grey ones, and those that were made with the first row
        if components[0].is_grey || (row > 0 && components[0].is_small()) {
            return;
        }
        let (bytes, to_bytes) = (&mut self.bytes[group.clone()], &to_bytes[group.clone()]);
        match components[0].numbers {
            Numbers::I32 => make(&mut self.narrow[group], components, row, blocks, to_bytes, bytes),
            Numbers::I64 => make(&mut self.long[group], components, row, blocks, to_bytes, bytes),
            Numbers::F32 => make(&mut self.real[group], components, row, blocks, to_bytes, bytes),
        }
    }

    /// The bytes of row `row` of a component, the last one that was made; none for a component that the tile has not.
    pub fn row(&self, plan: &TilePlan, component: usize, row: usize) -> &[u8] {
        let Some(own) = plan.components.get(component) else { return &[] };
        let width = own.columns.len();
        &self.bytes[component][if own.is_small() { row * width } else { 0 }..][..width]
    }
}

fn make<T: Sample>(
    chains: &mut [Chain<T>],
    components: &[ComponentPlan],
    row: usize,
    blocks: &mut BlockRows,
    to_bytes: &[ToBytes],
    bytes: &mut [Vec<u8>],
) {
    for (chain, component) in chains.iter_mut().zip(components) {
        let levels = &mut chain.levels[..component.levels];
        let first = component.first_band;
        let bands = &mut ComponentBands { blocks, first };
        if component.is_small() {
            wavelet::whole(levels, bands, &mut Columns::default(), component.columns.len(), &mut chain.row);
        } else {
            wavelet::row(levels, row, bands, &mut chain.row);
        }
    }
    if let [luma, blue, red] = chains {
        undo_colours(&mut luma.row, &mut blue.row, &mut red.row);
    }
    for ((chain, to_bytes), bytes) in chains.iter().zip(to_bytes).zip(bytes) {
        to_bytes.row(&chain.row, bytes);
    }
}

wide! {
    /// Luma and two chromas to red, green and blue, in their places.
    fn undo_colours<T: Sample>(first: &mut [T], second: &mut [T], third: &mut [T]) {
        for ((first, second), third) in first.iter_mut().zip(second).zip(third) {
            [*first, *second, *third] = T::colours(*first, *second, *third);
        }
    }
}
