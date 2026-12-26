//! The transform against its definitions: every sample of every band, by every kind of instructions.

use super::super::bit_planes::tests::{check as check_block, samples_in};
use super::super::tests::definitions::{IRREVERSIBLE, REVERSIBLE, samples_of};
use super::super::tests::{Look, MadeUp};
use super::*;
use crate::witness::blocks::Dice;

/// Sizes where something ends: the picture, a pair of rows, eight rows, a line of sixteen samples, or a block.
const SIZES: [(usize, usize); 19] = [
    (1, 1),
    (1, 70),
    (131, 1),
    (2, 2),
    (3, 2),
    (2, 5),
    (5, 4),
    (8, 8),
    (17, 16),
    (31, 33),
    (32, 64),
    (64, 32),
    (65, 7),
    (6, 129),
    (100, 127),
    (128, 128),
    (129, 131),
    (260, 60),
    (40, 300),
];

/// How far a quantised sample may be from the exact one, in steps: the fast wavelet has numbers of 32 bits.
const ROUNDING: f64 = 0.02;

/// Checks what the transform has made of a picture.
fn check(made_up: &MadeUp, layout: &Layout, blocks: &Blocks) {
    let mut components = vec![vec![Vec::with_capacity(made_up.width); made_up.height]; made_up.components];
    for (i, pixel) in made_up.pixels.chunks_exact(made_up.components).enumerate() {
        let samples = samples_of(pixel, layout.colour, layout.lossless);
        for (rows, sample) in components.iter_mut().zip(samples) {
            rows[i / made_up.width].push(sample);
        }
    }
    let wavelet = if layout.lossless { REVERSIBLE } else { IRREVERSIBLE };
    components.iter_mut().for_each(|rows| wavelet.split_rows(rows, layout.levels));
    for band in &layout.bands {
        // the high halves come after the low ones, which are half as large as what the level has split
        let low_side = |side: usize, high: u8| if high > 0 { side.div_ceil(1 << band.level) } else { 0 };
        let (left, top) = (
            low_side(made_up.width, band.orientation & 1),
            low_side(made_up.height, band.orientation & 2),
        );
        for number in band.blocks() {
            let (width, height) = band.size_of(number);
            let at = number - band.first;
            let (left, top) = (left + at % band.across * SIDE, top + at / band.across * SIDE);
            let found = samples_in(&blocks.of(number));
            for (x, y) in (0..height).flat_map(|y| (0..width).map(move |x| (x, y))) {
                let (sample, wanted) = (f64::from(found[y][x]), components[band.component][top + y][left + x]);
                let is_right = if layout.lossless {
                    sample == wanted
                } else {
                    let steps = wanted.abs() / band.step_size();
                    let is_near = sample.abs() - ROUNDING <= steps && steps <= sample.abs() + 1.0 + ROUNDING;
                    is_near && (sample == 0.0 || (sample < 0.0) == (wanted < 0.0))
                };
                assert!(is_right, "{made_up}: {sample} for {wanted} at {x}, {y} of block {number}, {band:?}");
            }
            // (nothing around them)
            check_block(&blocks.of(number), width, height, |x, y| found[y][x]);
        }
    }
}

fn comes_out_as_defined<T: Sample>(lossless: bool) {
    let mut dice = Dice::new(9);
    for (i, (width, height)) in SIZES.into_iter().enumerate() {
        let made_up = MadeUp::new(width, height, i % 5 + 1, Look::ALL[i % 6], &mut dice);
        let layout = Layout::of(width, height, made_up.components, lossless, made_up.components >= 3 && i % 3 < 2);
        for instructions in Instructions::all() {
            check(&made_up, &layout, &transform::<T>(instructions, &layout, &made_up.pixels));
        }
    }
}

#[test]
fn the_reversible_transform_gives_exactly_what_it_is_defined_to() {
    comes_out_as_defined::<i16>(true);
}

#[test]
fn the_other_one_gives_the_steps_that_its_samples_are_in() {
    comes_out_as_defined::<f32>(false);
}
