//! A picture of one colour, told by its few blocks: one texture in four is like that (165 of 695 of the grid, December 2026), and no strip
//! has to be made for it.
//!
//! Both wavelets give a constant back unchanged. So when the coarsest band holds one value for each component, and no other band holds
//! anything, that is all there is to know.

#[cfg(test)]
mod tests;

use super::Decoded;
use super::colour::Counts;
use crate::block::SIDE;
use crate::file::{Block, Texture};
use crate::picture::Alpha;

/// A block that holds one value has fewer bytes: 100 at most in those textures.
const SHORT: u32 = 160;

impl Texture {
    /// Whether it is worth asking [`Texture::one_colour`]: only the coarsest band holds something, in short blocks that the first strip has
    /// waited for anyway.
    pub fn may_be_of_one_colour(&self) -> bool {
        let is_candidate = |block: &Block| block.resolution == 0 && block.length < SHORT;
        self.is_complete()
            && self.strips().first().is_some_and(|strip| strip.needs == self.blocks().len())
            && self.blocks().iter().all(is_candidate)
    }

    /// The colour of every pixel, mips included, when there is only one. `None`: there may be several, the strips are to be made. It is
    /// exact, rounded once.
    ///
    /// # Safety
    /// `decoded` has an entry for each block, and its cells are valid where `map` is not 0.
    pub unsafe fn one_colour(&self, decoded: &[Decoded]) -> Option<[u8; 4]> {
        let mut values = [None; 4];
        let mut held = [0; 4];
        for (block, decoded) in self.blocks().iter().zip(decoded) {
            // SAFETY: the caller's word.
            let value = unsafe { one_value(block, decoded) }?;
            let component = usize::from(block.component);
            if *values[component].get_or_insert(value) != value {
                return None;
            }
            held[component] += usize::from(block.width) * usize::from(block.height);
        }
        let [width, height] = self.coarsest();
        let mut grey_levels = [0.0; 4];
        for ((value, held), level) in values.into_iter().zip(held).zip(&mut grey_levels) {
            let value = value.unwrap_or(0);
            // what no block holds is zero
            if value != 0 && held != width * height {
                return None;
            }
            // (samples come in halves of a step)
            *level = 0.5 * f64::from(value) * self.shape.steps[0];
        }
        Some(self.colour_of(grey_levels))
    }

    /// The pixel that these samples make, in grey levels.
    fn colour_of(&self, samples: [f64; 4]) -> [u8; 4] {
        let [first, second, third, fourth] = samples;
        let colours = if !self.shape.has_colour_transform {
            samples
        } else if self.is_lossless() {
            let green = first - ((second + third) / 4.0).floor();
            [third + green, green, second + green, fourth]
        } else {
            let green = first - 0.344136286 * second - 0.714136286 * third;
            [first + 1.402 * third, green, first + 1.772 * second, fourth]
        };
        let [a, b, c, d] = colours.map(|level| (level + 128.0).round_ties_even().clamp(0.0, 255.0) as u8);
        match self.components() {
            1 => [a, a, a, 255],
            2 => [a, a, a, b],
            3 => [a, b, c, 255],
            _ => [a, b, c, d],
        }
    }
}

/// The value that all the samples of a block have.
///
/// # Safety
/// The cell is valid, if the map is not 0.
unsafe fn one_value(block: &Block, decoded: &Decoded) -> Option<i16> {
    let (width, height) = (usize::from(block.width), usize::from(block.height));
    if decoded.map == 0 {
        return Some(0);
    }
    // SAFETY: the caller's word.
    let samples = unsafe { &(*decoded.cell).0 };
    // a square that is not in the map was not written: it is all zeros
    let is_there = |x: usize, y: usize| decoded.map >> (y / 8 * 8 + x / 8) & 1 == 1;
    let value = if is_there(0, 0) { samples[0] } else { 0 };
    for (y, row) in samples.as_chunks::<SIDE>().0[..height].iter().enumerate() {
        for (x, eight) in row[..width].chunks(8).enumerate() {
            let is_right = if is_there(8 * x, y) {
                eight.iter().all(|&sample| sample == value)
            } else {
                value == 0
            };
            if !is_right {
                return None;
            }
        }
    }
    Some(value)
}

impl Alpha {
    /// That of `texels` texels of the same alpha.
    pub fn of_one(alpha: u8, texels: usize) -> Alpha {
        let Counts { clear_and_partial, least } = Counts::of(alpha);
        let [clear, partial] = clear_and_partial.map(|count| count * texels);
        Alpha {
            clear,
            partial,
            texels,
            full: least == 255,
        }
    }
}
