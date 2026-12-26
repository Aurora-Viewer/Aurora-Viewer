//! From rows of samples to RGBA8, two rows at a time.
//!
//! The samples of the 9/7 are in units, 47 in a grey level, and those of the 5/3 are whole levels; both are centred on zero, and the 128
//! comes last, with the one rounding to 8 bits. Of a picture that is all noise, 27 samples in 1000 are then one level away from an exact
//! computation, as often above it as below, and none is two away (measured on 146 files of the grid, December 2026).

use super::across::ROWS;
use super::lifting::Scale;
use super::vectors::{Pixels, Vector};
use crate::block::SIDE;

/// A unit is `WHITE / 32768` of a grey level.
const WHITE: i32 = 695;
/// Units of the 9/7 in a grey level: 47.1.
pub const UNIT: f64 = 32768.0 / WHITE as f64;
/// The two colours have so many times more, 83.6: about what pure colours may have and still fit in 16 bits. The luma has as many of them
/// as it can, since the largest factor of the colours, 1.772, must come out below 1. And with this one, [`MIDDLE`] and the four factors
/// fall on whole numbers, to 1 / 1000 of a level.
pub const CHROMA: f64 = 1.772536;
/// 128 grey levels: 6034.97.
const MIDDLE: i32 = 6035;
const RED_OF_V: i32 = on_15_bits(1.402);
const GREEN_OF_U: i32 = on_15_bits(0.344136286);
const GREEN_OF_V: i32 = on_15_bits(0.714136286);
const BLUE_OF_U: i32 = on_15_bits(1.772);

const fn on_15_bits(factor: f64) -> i32 {
    (factor / CHROMA * 32768.0 + 0.5) as i32
}

/// The largest sample that is what it says for certain: one at the end of 16 bits may be what is left of a larger one.
pub const LAST: i32 = i16::MAX as i32 - 1;
/// The largest samples of each component that the colours take, by `lossless`, when there is a colour transform: past them, a sum that
/// stops at the ends of 16 bits could stop too early. Channels that stay apart may have any: what stops is white or black.
pub const LARGEST_SAMPLES: [[i32; 4]; 2] = [[32767 - MIDDLE, LAST, LAST, LAST], [32767 - 128, 16383, 16383, LAST]];

/// What the samples are, for [`paint`]: `LOSSLESS` for those of the 5/3, and `APART` when there is no colour transform.
pub const LOSSLESS: u8 = 1;
pub const APART: u8 = 2;

/// Pairs of rows of a tile, and where their pixels go.
pub struct Paint {
    /// Luma and the two colours, or red, green and blue; then alpha.
    pub planes: [*const i16; 4],
    pub stride: usize,
    /// Columns, by sixteen.
    pub groups: usize,
    pub pairs: usize,
    pub out: *mut u8,
    /// In bytes.
    pub out_stride: usize,
}

/// Of some alphas: how many are below 250, how many from 13 to 242, and the smallest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Counts {
    pub clear_and_partial: [usize; 2],
    pub least: u8,
}

impl Counts {
    pub const NONE: Counts = Counts {
        clear_and_partial: [0; 2],
        least: 255,
    };

    pub fn of(alpha: u8) -> Counts {
        Counts {
            clear_and_partial: [usize::from(alpha < 250), usize::from((13..243).contains(&alpha))],
            least: alpha,
        }
    }

    pub fn add(&mut self, other: Counts) {
        for (to, count) in self.clear_and_partial.iter_mut().zip(other.clear_and_partial) {
            *to += count;
        }
        self.least = self.least.min(other.least);
    }
}

/// The pixels of `work`, opaque without `ALPHA`; else their alphas are counted.
///
/// # Safety
/// The processor has what `V` is named after. The pointers of `work` are valid for all it says, and `groups * pairs` is 255 at most.
#[inline(always)]
pub unsafe fn paint<V: Pixels, const KIND: u8, const ALPHA: bool>(work: &Paint, counts: &mut Counts) {
    // SAFETY: the caller's word.
    unsafe {
        let is_lossless = KIND & LOSSLESS != 0;
        let white = V::splat(WHITE);
        let middle = V::splat(if is_lossless { 128 } else { MIDDLE });
        let (red_of_v, blue_of_u) = (V::splat(RED_OF_V), V::splat(BLUE_OF_U));
        let (green_of_u, green_of_v) = (V::splat(GREEN_OF_U), V::splat(GREEN_OF_V));
        let mut lanes = V::nothing_counted();
        for pair in 0..work.pairs {
            let out = work.out.add(2 * pair * work.out_stride);
            for group in 0..work.groups {
                macro_rules! samples {
                    ($plane:expr, $row:expr) => {
                        V::load(work.planes[$plane].add((2 * pair + $row) * work.stride + 16 * group))
                    };
                }
                // both rows of a channel that stays as it is
                macro_rules! channel {
                    ($plane:expr) => {{
                        let (first, second) = (
                            samples!($plane, 0).saturating_add(middle),
                            samples!($plane, 1).saturating_add(middle),
                        );
                        if is_lossless {
                            first.to_bytes(second)
                        } else {
                            first.times(white).to_bytes(second.times(white))
                        }
                    }};
                }
                // red, green and blue of a row
                macro_rules! colours {
                    ($row:expr) => {{
                        let (luma, u, v) = (
                            samples!(0, $row).saturating_add(middle),
                            samples!(1, $row),
                            samples!(2, $row),
                        );
                        if is_lossless {
                            let green = luma.saturating_sub(u.saturating_add(v).halved().halved());
                            [v.saturating_add(green), green, u.saturating_add(green)]
                        } else {
                            // each colour to its end before the next one: with green first, the loop for RGBA ran out of registers
                            let red = luma.saturating_add(v.times(red_of_v)).times(white);
                            let less_u = luma.saturating_sub(u.times(green_of_u));
                            let green = less_u.saturating_sub(v.times(green_of_v)).times(white);
                            [red, green, luma.saturating_add(u.times(blue_of_u)).times(white)]
                        }
                    }};
                }
                let [red, green, blue] = if KIND & APART != 0 {
                    [channel!(0), channel!(1), channel!(2)]
                } else {
                    let (first, second) = (colours!(0), colours!(1));
                    [
                        first[0].to_bytes(second[0]),
                        first[1].to_bytes(second[1]),
                        first[2].to_bytes(second[2]),
                    ]
                };
                let alpha = if ALPHA { channel!(3) } else { V::opaque() };
                if ALPHA {
                    lanes = V::count(alpha, lanes);
                }
                let out = out.add(64 * group);
                V::store_pixels([red, green, blue, alpha], out, out.add(work.out_stride));
            }
        }
        if ALPHA {
            let (clear_and_partial, least) = V::total(lanes);
            counts.add(Counts { clear_and_partial, least });
        }
    }
}

/// The samples of a picture without wavelets: `rows` rows of a block, in units. Gives the largest of them when the numbers are of 32 bits,
/// else 0. `from`: the first row of each group of eight columns.
///
/// # Safety
/// The processor has what `V` is named after. Valid: `rows` rows of a block, 8 columns wide, at each pointer of `from`; as many rows of 64
/// samples, `stride` apart, at `out`.
#[inline(always)]
pub unsafe fn scale<V: Vector>(from: &[*const i16; 8], by: Scale, rows: usize, out: *mut i16, stride: usize) -> i32 {
    debug_assert!(rows <= ROWS);
    // SAFETY: the caller's word.
    unsafe {
        let (whole, part) = (V::splat(by.whole), V::splat(by.part));
        // in 16 bits, the headers have already told that the samples fit
        let is_wide = size_of::<V::Number>() > size_of::<i16>();
        let mut largest = V::splat(0);
        for row in 0..rows {
            for (group, two) in from.as_chunks::<2>().0.iter().enumerate() {
                let samples = V::load_rows(two[0].add(SIDE * row), two[1].add(SIDE * row)).scaled(whole, part);
                if is_wide {
                    largest = largest.peak(samples);
                }
                samples.store_samples(out.add(row * stride + 16 * group));
            }
        }
        if is_wide { largest.largest() } else { 0 }
    }
}
