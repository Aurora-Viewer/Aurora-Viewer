//! The picture that comes out of a codestream: its size, its components, and where each tile goes.

use super::packets::USED;
use super::to_bytes::ToBytes;
use crate::codestream::{Codestream, NO_SETTINGS, Tile, TileSettings};
use crate::picture::Error::{self, Damaged};
use std::ops::Range;

pub struct Frame<'a> {
    pub stream: &'a Codestream,
    /// Components in use, 1 to 4: grey; grey and alpha; colours; colours and alpha.
    pub used: usize,
    pub size: (u64, u64),
    /// Halvings done: those that were asked, or as many as every tile allows.
    pub discard: u32,
    pub is_lossless: bool,
    /// All the components in use have the same grid: they go down the picture side by side.
    pub is_aligned: bool,
    /// Tiles without any tile-part.
    pub misses_tiles: bool,
    pub to_bytes: Vec<ToBytes>,
}

impl<'a> Frame<'a> {
    /// The picture halved `discard` times.
    pub fn new(stream: &'a Codestream, mut discard: u32) -> Result<Frame<'a>, Error> {
        let components = &stream.grid.components;
        let used = components.len().min(USED);
        let misses_tiles = (stream.tiles.len() as u64) < stream.grid.tile_count();
        // the main settings are those of most tiles, and of one that is not there: they are looked at once
        let has_main = misses_tiles || stream.tiles.values().any(Tile::is_plain);
        let main = has_main.then_some(TileSettings {
            main: &stream.main,
            own: &NO_SETTINGS,
        });
        let own = stream.tiles.values().filter(|tile| !tile.is_plain());
        let mut is_lossless = true;
        for settings in own.map(|tile| stream.settings(tile)).chain(main) {
            for component in 0..used {
                let coding = settings.coding(component as u32)?;
                discard = discard.min(coding.levels);
                is_lossless &= coding.is_reversible;
            }
        }
        // a small picture away from the origin may lose its last column when it is halved: then it is halved less
        let mut size = stream.grid.output_size(used, discard);
        while size.0 == 0 || size.1 == 0 {
            discard = discard.checked_sub(1).ok_or(Damaged("not one pixel"))?;
            size = stream.grid.output_size(used, discard);
        }
        Ok(Frame {
            stream,
            used,
            size,
            discard,
            is_lossless,
            is_aligned: components[..used].iter().all(|component| component.step == components[0].step),
            misses_tiles,
            to_bytes: components[..used].iter().map(|component| ToBytes::new(component.depth)).collect(),
        })
    }

    /// The columns and rows that a tile has in the picture of one of its components.
    pub fn tile(&self, number: u64, component: usize) -> (Range<usize>, Range<usize>) {
        let grid = &self.stream.grid;
        let whole = grid.samples(&grid.picture, component, self.discard);
        let own = grid.samples(&grid.tile(number), component, self.discard);
        let place = |own: Range<u64>, whole: Range<u64>| (own.start - whole.start) as usize..(own.end - whole.start) as usize;
        (place(own.0, whole.0), place(own.1, whole.1))
    }

    /// Width and height of the picture of one component.
    pub fn component_size(&self, component: usize) -> (usize, usize) {
        let (width, height) = self.stream.grid.component_size(component, self.discard);
        (width as usize, height as usize)
    }

    /// The pixel whose samples are all missing.
    pub fn grey(&self) -> [u8; 4] {
        let grey = |component: usize| self.to_bytes[component].grey();
        match self.used {
            1 => [grey(0), grey(0), grey(0), 255],
            2 => [grey(0), grey(0), grey(0), grey(1)],
            3 => [grey(0), grey(1), grey(2), 255],
            _ => [grey(0), grey(1), grey(2), grey(3)],
        }
    }

    /// Whether the picture has an alpha channel.
    pub fn has_alpha(&self) -> bool {
        matches!(self.used, 2 | 4)
    }
}
