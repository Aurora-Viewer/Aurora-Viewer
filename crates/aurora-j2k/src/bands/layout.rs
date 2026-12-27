//! What the strips know of a picture: its size, its bands, which decoded block holds which of their samples, and who waits for it.

use super::strips::{self, LEVELS_BY_STRIP, Reads, Strip};
use crate::block::SIDE;
use crate::picture::Mip;
use std::ops::Range;

/// A picture as its headers tell it, at the resolution that comes out.
#[derive(Clone, Debug, Default)]
pub struct Shape {
    pub width: usize,
    pub height: usize,
    /// 1 to 4: grey, grey and alpha, RGB, RGBA.
    pub components: usize,
    /// The first three went through the colour transform.
    pub has_colour_transform: bool,
    /// The 5/3, on whole numbers of 8 bits.
    pub lossless: bool,
    /// Levels of the wavelets that are left to undo.
    pub levels: usize,
    /// The quantiser steps of the bands ([`band_of`] says which), in grey levels of 8 bits; 1 for the 5/3.
    pub steps: Vec<f64>,
}

/// Where a band is in the lists that have one entry for each: LL, then HL, LH and HH of each level from the coarsest on.
pub const fn band_number(resolution: usize, kind: usize) -> usize {
    if resolution == 0 { 0 } else { 3 * resolution - 3 + kind }
}

/// The resolution that a band leads to, and its kind: 0 LL, 1 HL, 2 LH, 3 HH.
pub const fn band_of(number: usize) -> (usize, usize) {
    if number == 0 {
        (0, 0)
    } else {
        ((number - 1) / 3 + 1, (number - 1) % 3 + 1)
    }
}

/// The blocks of a band, the same for all the components: squares of 64 x 64 samples.
#[derive(Clone, Copy, Debug, Default)]
pub struct Band {
    /// In a row, and rows of them. None when the picture is too small for the band to have a sample.
    pub across: usize,
    pub down: usize,
    /// The first one among those of a component.
    pub first: usize,
}

/// What stands at the place of a block: its number in the list of the decoded ones and its bit-planes, if it holds something.
#[derive(Clone, Copy, Debug, Default)]
pub struct Content(u32);

impl Content {
    pub const NOTHING: Content = Content(0);

    pub fn new(block: usize, planes: usize) -> Content {
        Content((block as u32 + 1) << 4 | planes as u32)
    }

    pub fn get(self) -> Option<(usize, u32)> {
        (self.0 != 0).then(|| ((self.0 >> 4) as usize - 1, self.0 & 15))
    }
}

/// The strips that read a block: the first one, and the last one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Readers {
    /// When the strips are made in order.
    pub in_order: [u16; 2],
    /// When each of them is made on its own.
    pub alone: [u16; 2],
}

/// All that the strips of a picture know of it. [`Texture`](crate::file::Texture) holds one, and is one for whoever only reads it.
#[derive(Default)]
pub struct Layout {
    pub(crate) shape: Shape,
    /// Columns and rows of each resolution, the coarsest first.
    pub(super) sizes: Vec<[usize; 2]>,
    /// See [`band_number`].
    pub(super) bands: Vec<Band>,
    /// Blocks of a component, all its bands together.
    blocks_each: usize,
    /// By component, then band, row and column of the blocks.
    contents: Vec<Content>,
    pub(crate) strips: Vec<Strip>,
    levels: Vec<Mip>,
    /// By resolution, then row of blocks; and where each resolution starts there.
    readers: Vec<Readers>,
    first_rows: Vec<usize>,
}

impl Layout {
    /// Nothing is left to make: neither strips nor levels.
    pub(crate) fn clear(&mut self) {
        self.strips.clear();
        self.levels.clear();
    }

    /// Lays out the picture of `shape`. All the places are empty.
    pub(crate) fn arrange(&mut self) {
        let Shape { width, height, levels, .. } = self.shape;
        self.sizes.clear();
        self.sizes.extend(
            (0..=levels)
                .rev()
                .map(|halvings| [width, height].map(|side| side.div_ceil(1 << halvings))),
        );
        self.bands.clear();
        self.blocks_each = 0;
        for number in 0..=3 * levels {
            let (resolution, kind) = band_of(number);
            // low samples are on the even numbers of the resolution that they lead to, high ones on the odd ones
            let [across, down] = [0, 1].map(|side| {
                let samples = if number == 0 {
                    self.sizes[0][side]
                } else {
                    (self.sizes[resolution][side] + 1 - (kind >> side & 1)) / 2
                };
                samples.div_ceil(SIDE)
            });
            self.bands.push(Band {
                across,
                down,
                first: self.blocks_each,
            });
            self.blocks_each += across * down;
        }
        self.contents.clear();
        self.contents.resize(self.shape.components * self.blocks_each, Content::NOTHING);
        self.cut();
        self.halve();
    }

    /// The strips, and who reads what.
    fn cut(&mut self) {
        let (height, depth) = (self.shape.height, self.shape.levels);
        let count = strips::count(height, depth);
        self.strips.clear();
        self.strips.extend((0..count).map(|strip| Strip {
            needs: 0,
            rows: strips::rows(strip, height, depth),
        }));
        self.first_rows.clear();
        let mut rows = 0;
        for resolution in 0..=depth {
            self.first_rows.push(rows);
            // the low band across and the high one down has no more rows than the other way round
            rows += self.bands[band_number(resolution, 1)].down;
        }
        self.readers.clear();
        if count == 1 {
            self.readers.resize(rows, Readers::default());
            return;
        }
        let nobody = Readers {
            in_order: [u16::MAX, 0],
            alone: [u16::MAX, 0],
        };
        self.readers.resize(rows, nobody);
        for strip in 0..count {
            for alone in [false, true] {
                let reads = self.reads(strip, alone);
                // (made in order, a strip may have all that it needs of a coarse level from the one before it)
                for (resolution, rows) in reads.iter().enumerate().filter(|(_, rows)| !rows.is_empty()) {
                    let first = self.first_rows[resolution];
                    let end = self.first_rows.get(resolution + 1).copied().unwrap_or(self.readers.len());
                    let of_resolution = &mut self.readers[first..end];
                    for readers in of_resolution.iter_mut().take(rows.end.div_ceil(SIDE)).skip(rows.start / SIDE) {
                        let [first, last] = if alone { &mut readers.alone } else { &mut readers.in_order };
                        (*first, *last) = ((*first).min(strip as u16), (*last).max(strip as u16));
                    }
                }
            }
        }
    }

    /// The picture and its mips, down to 1 x 1.
    fn halve(&mut self) {
        self.levels.clear();
        let Shape { width, height, .. } = self.shape;
        let mut level = Mip { width, height, start: 0 };
        self.levels.push(level);
        while level.width.max(level.height) > 1 {
            level = Mip {
                width: (level.width / 2).max(1),
                height: (level.height / 2).max(1),
                start: level.start + level.bytes(),
            };
            self.levels.push(level);
        }
    }

    /// The pairs of rows that a strip reads at each resolution.
    pub(super) fn reads(&self, strip: usize, alone: bool) -> Reads {
        strips::reads(strip, &self.sizes, alone)
    }

    /// Who reads a row of blocks of a resolution.
    pub(crate) fn readers_of_row(&self, resolution: usize, row: usize) -> Readers {
        self.readers[self.first_rows[resolution] + row]
    }

    /// Where a block is among all those of the layout.
    pub(crate) fn place_of(&self, component: usize, band: usize, row: usize, column: usize) -> usize {
        let band = &self.bands[band];
        component * self.blocks_each + band.first + row * band.across + column
    }

    pub(crate) fn set_content(&mut self, place: usize, content: Content) {
        self.contents[place] = content;
    }

    pub(super) fn content(&self, place: usize) -> Content {
        self.contents[place]
    }

    /// What stands at all the places of a resolution, in a component: band after band, row after row.
    pub(crate) fn contents_of(&self, component: usize, resolution: usize) -> &[Content] {
        let [first, last] = if resolution == 0 { [0, 0] } else { [1, 3] }.map(|kind| &self.bands[band_number(resolution, kind)]);
        let places = first.first..last.first + last.across * last.down;
        &self.contents[component * self.blocks_each..][places]
    }

    /// Columns and rows of the coarsest band.
    pub(super) fn coarsest(&self) -> [usize; 2] {
        self.sizes[0]
    }

    pub fn width(&self) -> usize {
        self.shape.width
    }
    pub fn height(&self) -> usize {
        self.shape.height
    }

    /// Components that the pixels are made of: 1 to 4.
    pub fn components(&self) -> usize {
        self.shape.components
    }

    /// There is an alpha channel, whatever is in it.
    pub fn has_alpha(&self) -> bool {
        self.shape.components.is_multiple_of(2)
    }

    pub fn is_lossless(&self) -> bool {
        self.shape.lossless
    }

    pub fn strips(&self) -> &[Strip] {
        &self.strips
    }

    /// The picture and its mips, all in one buffer of [`Layout::size`] bytes.
    pub fn levels(&self) -> &[Mip] {
        &self.levels
    }

    pub fn size(&self) -> usize {
        self.levels.last().map_or(0, |level| level.start + level.bytes())
    }

    /// The rows of level `level` that a strip makes. None from level [`LEVELS_BY_STRIP`] on: they are for [`finish`](super::finish).
    pub fn rows(&self, strip: usize, level: usize) -> Range<usize> {
        if level >= LEVELS_BY_STRIP {
            return 0..0;
        }
        let rows = &self.strips[strip].rows;
        let halved = |row: usize| {
            if row == self.height() {
                self.levels[level].height
            } else {
                row >> level
            }
        };
        halved(rows.start)..halved(rows.end)
    }
}
