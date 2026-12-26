//! One channel stored apart from the others, in modes 4 and 5, in blocks that are
//! opaque.

use crate::{bits, forms::Form, texels::Sums, wide::Wide};

/// Of the forms with a colour apart, the best foretold for each of eight blocks.
pub(crate) struct ChannelApart<W> {
    /// The squared error foretold.
    pub(crate) error: W,
    /// The colour that is apart, 0 to 2.
    colour: W,
    /// Masks: mode 5; mode 4 with the wide indices for the others.
    five: W,
    wide: W,
    /// Of each colour apart: the error foretold in mode 5, in mode 4 with wide indices for the others, with narrow ones.
    pub(crate) each: [[W; 3]; 3],
}

/// The forms of `ChannelApart::each`, in its order.
pub(crate) const COLOUR_APART: [usize; 3] = [bits::FIVE, bits::WIDE, bits::NARROW];

/// What a line leaves of the energy along it, in two bits an index, in three; and what the rounding of the endpoints adds in mode
/// 5 and in mode 4, whose endpoints have fewer bits: measured on 230 lossy textures.
const LEFT_BY_TWO_BITS: f32 = 0.05;
const LEFT_BY_THREE_BITS: f32 = 0.01;
const ROUNDING_FIVE: f32 = 8.;
const ROUNDING_FOUR: f32 = 110.;

impl<W: Wide> ChannelApart<W> {
    /// The form that is the best, as [`Form::code`] has it.
    ///
    /// # Safety
    ///
    /// The instructions of `W`.
    #[inline(always)]
    pub(crate) unsafe fn form(&self) -> W {
        const fn code(form: usize) -> i32 {
            Form::channel_apart(form, 1).code() as i32
        }
        // SAFETY: by contract.
        unsafe {
            let four = W::all32(code(bits::WIDE)).when(self.wide, W::all32(code(bits::NARROW)));
            W::all32(code(bits::FIVE)).when(self.five, four).add32(self.colour.shl32::<8>())
        }
    }
}

/// `sums`: those of the three colours over every texel.
///
/// # Safety
///
/// The instructions of `W`.
#[inline(always)]
pub(crate) unsafe fn channel_apart<W: Wide>(sums: &Sums<W>) -> ChannelApart<W> {
    // SAFETY: by contract.
    unsafe {
        let c = &sums.covariance;
        let zero = W::all32(0);
        let mut best = ChannelApart {
            error: W::allf(f32::MAX),
            colour: zero,
            five: zero,
            wide: zero,
            each: [[zero; 3]; 3],
        };
        for colour in 0..3 {
            let (a, b) = ((colour + 1) % 3, (colour + 2) % 3);
            // the energy of the two others, and what of it a line has along it
            let (energy, difference) = (c[a][a].addf(c[b][b]), c[a][a].subf(c[b][b]));
            let twice = c[a][b].addf(c[a][b]);
            let root = difference.mulf(difference).addf(twice.mulf(twice)).sqrtf();
            let along = energy.addf(root).mulf(W::allf(0.5));
            let off_axis = energy.subf(along);
            for (k, form) in COLOUR_APART.into_iter().enumerate() {
                let (left, own_left, rounding) = match form {
                    bits::FIVE => (LEFT_BY_TWO_BITS, LEFT_BY_TWO_BITS, ROUNDING_FIVE),
                    bits::WIDE => (LEFT_BY_THREE_BITS, LEFT_BY_TWO_BITS, ROUNDING_FOUR),
                    _ => (LEFT_BY_TWO_BITS, LEFT_BY_THREE_BITS, ROUNDING_FOUR),
                };
                let error = off_axis
                    .addf(along.mulf(W::allf(left)))
                    .addf(c[colour][colour].mulf(W::allf(own_left)))
                    .addf(W::allf(rounding));
                best.each[colour][k] = error;
                let less = error.ltf(best.error);
                best.error = error.minf(best.error);
                best.colour = W::all32(colour as i32).when(less, best.colour);
                macro_rules! mark {
                    ($mask:ident, $form:expr) => {
                        best.$mask = if form == $form {
                            best.$mask.or(less)
                        } else {
                            best.$mask.and_not(less)
                        }
                    };
                }
                mark!(five, bits::FIVE);
                mark!(wide, bits::WIDE);
            }
        }
        best
    }
}
