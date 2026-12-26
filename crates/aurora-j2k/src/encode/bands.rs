// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] llimagej2coj/llimagej2coj.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The bands of a picture: where their samples are, how they are quantised, and what an error in them weighs.
//!
//! There are as many levels as in Firestorm's `LLImageJ2COJ::encodeImpl` (indra/llimagej2coj/llimagej2coj.cpp, originally LGPL 2.1): five,
//! or fewer where a side is under 32 pixels.

use super::bit_planes::SIDE;
use std::ops::Range;

#[cfg(test)]
mod tests;

/// The most levels.
pub const LEVELS: usize = 5;

/// A band of a component.
#[derive(Clone, Copy, Debug)]
pub struct Band {
    pub component: usize,
    /// 0 LL, 1 HL, 2 LH, 3 HH.
    pub orientation: u8,
    /// How many times the picture has been halved to get it.
    pub level: usize,
    pub width: usize,
    pub height: usize,
    /// The step of its quantiser, as the file tells it (E.1.1 and A.6.4): an exponent above 11 bits of mantissa. Without a quantiser, only
    /// an exponent.
    pub step: u16,
    /// Bit-planes that a decoder expects.
    pub planes: usize,
    /// What an error of one step in one sample adds to the squared error of the picture, as the eye sees it.
    pub weight: f64,
    /// Its blocks, row after row: the number of the first one, and how many across and down.
    pub first: usize,
    pub across: usize,
    pub down: usize,
}

impl Band {
    pub fn blocks(&self) -> Range<usize> {
        self.first..self.first + self.across * self.down
    }

    /// Width and height of a block, by its number.
    pub fn size_of(&self, block: usize) -> (usize, usize) {
        let at = block - self.first;
        let (x, y) = (at % self.across * SIDE, at / self.across * SIDE);
        ((self.width - x).min(SIDE), (self.height - y).min(SIDE))
    }

    /// The bits of its samples before the quantiser (table E.1): one more than those of the picture for each way in which it is high.
    fn bits(&self) -> u16 {
        8 + self.orientation.count_ones() as u16
    }

    /// The size of the step.
    pub fn step_size(&self) -> f64 {
        size_of(self.step, self.bits())
    }
}

/// How much a unit in one sample of a band adds to the picture: the square root of the sum of the squares. By level, for LL, for HL and LH,
/// and for HH.
const NORMS_97: [[f64; 3]; LEVELS + 1] = [
    [1.0, 0.0, 0.0],
    [1.965_907, 1.011_286, 0.520_218],
    [4.122_410, 1.996_812, 0.967_216],
    [8.416_744, 4.183_367, 2.079_256],
    [16.935_572, 8.534_116, 4.300_482],
    [33.924_927, 17.166_726, 8.686_724],
];
const NORMS_53: [[f64; 3]; LEVELS + 1] = [
    [1.0, 0.0, 0.0],
    [1.5, 1.038_328, 0.718_750],
    [2.75, 1.592_217, 0.921_875],
    [5.375, 2.919_660, 1.585_938],
    [10.687_5, 5.702_783, 3.042_969],
    [21.343_75, 11.336_713, 6.021_484],
];

/// What a squared error weighs in a picture that is looked at: in luma, blue and red differences, and alpha; by level, the finest one
/// first; in HL and LH, and in HH. The eye sees little of fine colours. These numbers are a choice and not a result: what fine colours
/// would get more of is taken from luma.
const WEIGHTS: [[[f64; 2]; LEVELS]; 4] = [
    [[0.8, 0.6], [1.0, 1.0], [1.0, 1.0], [1.0, 1.0], [1.0, 1.0]],
    [[0.29, 0.16], [0.52, 0.34], [0.75, 0.6], [0.95, 0.9], [1.03, 1.0]],
    [[0.29, 0.19], [0.49, 0.38], [0.54, 0.48], [0.59, 0.6], [0.88, 0.85]],
    [[0.5; 2]; LEVELS],
];

/// The step of the lossy quantiser, in grey levels of the picture. A step of one level loses up to 0.6 dB on soft pictures, whose errors
/// are smaller than that; one of 0.6 or 0.7 is worth 0.05 dB on busy ones, but takes 37 dB from a flat one (measured 2026-12-22).
///
/// With this one, no sample of any picture has more than 15,283 steps (14,683 where the sides are powers of two), which is 14 bits, all that
/// the fast decoders take: the tests add up what the pixels may do to each band, at worst.
const STEP: f64 = 0.5;

/// A picture cut into bands.
pub struct Layout {
    pub width: usize,
    pub height: usize,
    pub components: usize,
    pub levels: usize,
    /// The reversible wavelet, and no quantiser.
    pub lossless: bool,
    /// The colour transform for the first three components.
    pub colour: bool,
    /// Guard bits (E.1): bit-planes that the exponents of the steps do not count.
    pub guard: u8,
    /// In the order of the file: by level, the coarsest first, then by component.
    pub bands: Vec<Band>,
    /// The blocks of all bands.
    pub blocks: usize,
}

impl Layout {
    pub fn of(width: usize, height: usize, components: usize, lossless: bool, colour: bool) -> Self {
        let levels = LEVELS.min(width.min(height).ilog2() as usize);
        let mut layout = Layout {
            width,
            height,
            components,
            levels,
            lossless,
            colour,
            guard: 1,
            bands: Vec::with_capacity(components * (3 * levels + 1)),
            blocks: 0,
        };
        for resolution in 0..=levels {
            for component in 0..components {
                if resolution == 0 {
                    layout.push(component, 0, levels);
                } else {
                    (1..4).for_each(|orientation| layout.push(component, orientation, levels + 1 - resolution));
                }
            }
        }
        layout
    }

    fn push(&mut self, component: usize, orientation: u8, level: usize) {
        let (high_across, high_down) = (orientation & 1 == 1, orientation & 2 == 2);
        // B.5: the low half of each halving has the sample in the middle
        let side = |whole: usize, high: bool| {
            if level == 0 {
                whole
            } else if high {
                whole.div_ceil(1 << (level - 1)) / 2
            } else {
                whole.div_ceil(1 << level)
            }
        };
        let (width, height) = (side(self.width, high_across), side(self.height, high_down));
        let highs = usize::from(high_across) + usize::from(high_down);
        let norm = if self.lossless { NORMS_53 } else { NORMS_97 }[level][highs];
        let seen = if self.colour {
            WEIGHTS[component.min(3)][level.clamp(1, LEVELS) - 1][usize::from(orientation == 3)]
        } else {
            1.0
        };
        let (across, down) = (width.div_ceil(SIDE), height.div_ceil(SIDE));
        let mut band = Band {
            component,
            orientation,
            level,
            width,
            height,
            step: 0,
            planes: 0,
            weight: seen * (norm * norm),
            first: self.blocks,
            across,
            down,
        };
        if !self.lossless {
            band.step = step_under(STEP / norm, band.bits());
            band.planes = usize::from(band.step >> 11);
            let unit = band.step_size() * norm;
            band.weight = seen * (unit * unit);
        }
        self.bands.push(band);
        self.blocks += across * down;
    }

    /// Packets of a layer.
    pub fn packets(&self) -> usize {
        (self.levels + 1) * self.components
    }

    /// Settles how many bit-planes the file has of each band, now that the blocks are there, each with its `planes`: the same for all
    /// components, for only one quantiser is told.
    pub fn settle(&mut self, planes: impl Fn(usize) -> usize) {
        let mut most = [[0; 4]; LEVELS + 1];
        for band in &self.bands {
            let most = &mut most[band.level][usize::from(band.orientation)];
            *most = band.blocks().map(&planes).fold(*most, usize::max);
        }
        for band in &mut self.bands {
            let most = most[band.level][usize::from(band.orientation)];
            if self.lossless {
                // (a band whose samples are all zero is told to have a plane as well: that takes no byte, and no decoder has to make
                // sense of a band without any)
                let most = most.max(1);
                (band.planes, band.step) = (most, (most as u16) << 11);
            } else {
                let missing = most.saturating_sub(band.planes);
                self.guard = self.guard.max(1 + missing as u8);
            }
        }
        let guard = usize::from(self.guard);
        self.bands.iter_mut().for_each(|band| band.planes += guard - 1);
    }
}

/// The largest step under `wanted` that a file can tell, in a band whose samples have `bits` bits. It is told as a floating number is held:
/// an exponent, counted down from `bits`, and the mantissa, of which 11 bits are kept.
fn step_under(wanted: f64, bits: u16) -> u16 {
    let (exponent, mantissa) = ((wanted.to_bits() >> 52) as u16, (wanted.to_bits() >> 41) as u16 & 0x7FF);
    (bits + 1023 - exponent) << 11 | mantissa
}

/// The size of such a step (E-3).
fn size_of(step: u16, bits: u16) -> f64 {
    let (exponent, mantissa) = (u64::from(bits + 1023 - (step >> 11)), u64::from(step & 0x7FF));
    f64::from_bits(exponent << 52 | mantissa << 41)
}
