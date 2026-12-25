//! Blocks with an alpha: what their forms lose as that alpha shows it, one
//! channel apart or not.
//!
//! The colours count more or less from one texel to the next (`texels::shown`). But
//! one weight for a whole block foretells as well as sixteen, and only asks for the
//! sums to be scaled.

use crate::{
    bits,
    texels::{EachTexel, Sums},
    wide::Wide,
};

/// What is known of eight blocks with an alpha.
pub(crate) struct AsShown<W> {
    /// The sums of the block; in the covariance the colours are scaled by `weight`.
    pub(crate) sums: Sums<W>,
    /// How much the colours count: the root of the mean of the squares.
    pub(crate) weight: W,
    squared: W,
}

/// The three forms with a channel apart, by their numbers in `bits`: what each would lose, and the least that it may.
pub(crate) struct Apart<W> {
    pub(crate) loss: [W; 3],
    pub(crate) hope: [W; 3],
}

/// What a line leaves of the energy along it, in two bits an index, in three; and what the rounding of the endpoints adds, where the
/// colours count whole and wherever they do, in mode 5, in mode 4 and in mode 7. All of it measured on the blocks of 105 textures.
const LEFT_BY_TWO_BITS: f32 = 0.05;
const LEFT_BY_THREE_BITS: f32 = 0.01;
const ROUNDING_FIVE: [f32; 2] = [8., 0.];
const ROUNDING_FOUR: [f32; 2] = [100., 5.];
const ROUNDING_SEVEN: [f32; 2] = [40., 5.];
/// What a form loses off its axis is certain. The rest can be this much of what it is on average, when the texels fall on the steps
/// and when the endpoints are stored as they are.
const LUCKY_STEPS: f32 = 0.1;
const LUCKY_ENDPOINTS: f32 = 0.3;

/// # Safety
///
/// For all of them: the instructions of `W`.
impl<W: Wide> AsShown<W> {
    /// `sums`: those of the four channels over every texel.
    #[inline(always)]
    pub(crate) unsafe fn new(alpha: &EachTexel<W>, sums: &Sums<W>) -> Self {
        // SAFETY: by contract.
        unsafe {
            let mut squares = W::all32(0);
            for alpha in alpha {
                // (as `texels::shown` has it)
                let shown = alpha.max16(W::all16(64));
                squares = squares.add32(shown.dot16(shown));
            }
            let squared = squares.to_float().mulf(W::allf(1. / (16. * 65536.)));
            let weight = squared.sqrtf();
            let mut sums = *sums;
            for a in 0..3 {
                for b in 0..3 {
                    sums.covariance[a][b] = sums.covariance[a][b].mulf(squared);
                }
                sums.covariance[a][3] = sums.covariance[a][3].mulf(weight);
                sums.covariance[3][a] = sums.covariance[a][3];
            }
            AsShown { sums, weight, squared }
        }
    }

    #[inline(always)]
    unsafe fn rounding(&self, [colours, alpha]: [f32; 2]) -> W {
        // SAFETY: by contract.
        unsafe { self.squared.mulf(W::allf(colours)).addf(W::allf(alpha)) }
    }

    /// The forms with this channel apart: 0 for the alpha, else 1 + the colour.
    #[inline(always)]
    pub(crate) unsafe fn apart(&self, channel: usize) -> Apart<W> {
        // SAFETY: by contract.
        unsafe {
            let c = &self.sums.covariance;
            let (own, [i, j, k]) = [(3, [0, 1, 2]), (0, [1, 2, 3]), (1, [2, 0, 3]), (2, [0, 1, 3])][channel];
            // the root of the sum of the squares of a covariance is more than there is along the axis, unless one direction has it
            // all: near enough
            let energy = c[i][i].addf(c[j][j]).addf(c[k][k]);
            let squares = c[i][i].mulf(c[i][i]).addf(c[j][j].mulf(c[j][j])).addf(c[k][k].mulf(c[k][k]));
            let crossed = c[i][j].mulf(c[i][j]).addf(c[i][k].mulf(c[i][k])).addf(c[j][k].mulf(c[j][k]));
            let along = squares.addf(crossed).addf(crossed).sqrtf().minf(energy);
            let off_axis = energy.subf(along);
            let mut apart = Apart {
                loss: [off_axis; 3],
                hope: [off_axis; 3],
            };
            for (form, left, own_left, rounding) in [
                (bits::FIVE, LEFT_BY_TWO_BITS, LEFT_BY_TWO_BITS, ROUNDING_FIVE),
                (bits::NARROW, LEFT_BY_TWO_BITS, LEFT_BY_THREE_BITS, ROUNDING_FOUR),
                (bits::WIDE, LEFT_BY_THREE_BITS, LEFT_BY_TWO_BITS, ROUNDING_FOUR),
            ] {
                let steps = along.mulf(W::allf(left)).addf(c[own][own].mulf(W::allf(own_left)));
                let rounding = self.rounding(rounding);
                apart.loss[form] = off_axis.addf(steps).addf(rounding);
                apart.hope[form] = off_axis
                    .addf(steps.mulf(W::allf(LUCKY_STEPS)))
                    .addf(rounding.mulf(W::allf(LUCKY_ENDPOINTS)));
            }
            apart
        }
    }

    /// What two lines through the four channels lose beside what [`super::partitions()`] foretells.
    #[inline(always)]
    pub(crate) unsafe fn rounding_of_two_lines(&self) -> W {
        // SAFETY: by contract.
        unsafe { self.rounding(ROUNDING_SEVEN) }
    }
}

impl<W: Wide> Apart<W> {
    /// The form that would lose the least: its number in `bits`, an i32; its loss, and the least that it may be.
    ///
    /// # Safety
    ///
    /// The instructions of `W`.
    #[inline(always)]
    pub(crate) unsafe fn best(&self) -> (W, W, W) {
        // SAFETY: by contract.
        unsafe {
            let (mut best, mut least, mut hope) = (W::all32(0), self.loss[0], self.hope[0]);
            for form in 1..3 {
                let less = self.loss[form].ltf(least);
                best = W::all32(form as i32).when(less, best);
                least = self.loss[form].minf(least);
                hope = self.hope[form].when(less, hope);
            }
            (best, least, hope)
        }
    }
}
