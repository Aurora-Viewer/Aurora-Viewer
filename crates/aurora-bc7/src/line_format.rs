//! How the lines of each mode are stored.
//!
//! A lane carries its own format, so that lines of any modes go side by side
//! and a group of eight is full whatever the blocks ask for.

use crate::{texels::LANES, wide::Wide};

/// The last bit of the endpoints, stored apart from the others.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LowBit {
    /// Like the others: each channel has its own.
    None,
    /// One for the channels of an endpoint.
    ForEach,
    /// One for both endpoints.
    ForBoth,
}

/// What the fit of a line needs to know, a word for each field of [`LineFormats`].
pub(crate) struct LineFormat([u32; 12]);

impl LineFormat {
    /// `bits` of an endpoint, its low bit included; the last index.
    const fn new(bits: u32, low: LowBit, last: u32) -> Self {
        const fn twice(x: u32) -> u32 {
            x * 0x1_0001
        }
        const fn mask(set: bool) -> u32 {
            if set { !0 } else { 0 }
        }
        let most = (1u32 << bits) - 1;
        let scale = (most * 32768 + 127) / 255;
        LineFormat([
            (last as f32 * 32768.).to_bits(),
            (last as f32).to_bits(),
            twice(last),
            twice((32768 + last / 2) / last),
            twice(if scale > 32767 { 32767 } else { scale }),
            twice(most / 2),
            // the top bits come again at the bottom: x << (8 - bits) | x >> (2 * bits - 8), by a product
            twice(match bits {
                8 => 64,
                7 => 129,
                6 => 260,
                _ => 528,
            }),
            mask(matches!(low, LowBit::None)),
            mask(matches!(low, LowBit::ForBoth)),
            (most as f32 / 255.).to_bits(),
            (most as f32).to_bits(),
            most - 1,
        ])
    }
}

pub(crate) static MODE_0: LineFormat = LineFormat::new(5, LowBit::ForEach, 7);
pub(crate) static MODE_1: LineFormat = LineFormat::new(7, LowBit::ForBoth, 7);
pub(crate) static MODE_2: LineFormat = LineFormat::new(5, LowBit::None, 3);
pub(crate) static MODE_6: LineFormat = LineFormat::new(8, LowBit::ForEach, 15);
pub(crate) static MODE_7: LineFormat = LineFormat::new(6, LowBit::ForEach, 3);
/// The colours of mode 5, and its channel apart.
pub(crate) static MODE_5: [LineFormat; 2] = [LineFormat::new(7, LowBit::None, 3), LineFormat::new(8, LowBit::None, 3)];
/// The same of mode 4, its indices of three bits given to the channel apart, then to the colours.
pub(crate) static MODE_4_NARROW: [LineFormat; 2] = [LineFormat::new(5, LowBit::None, 3), LineFormat::new(6, LowBit::None, 7)];
pub(crate) static MODE_4_WIDE: [LineFormat; 2] = [LineFormat::new(5, LowBit::None, 7), LineFormat::new(6, LowBit::None, 3)];

/// Eight formats, a lane each. (Twice: as an i16, in both halves of the i32.)
#[derive(Clone, Copy)]
pub(crate) struct LineFormats<W> {
    /// The last index: times 2^15 and as it is, as floats; twice.
    pub(crate) steps: W,
    pub(crate) last: W,
    pub(crate) last_twice: W,
    /// 2^15 over the last index, twice: 64 times an index by it, over 2^15, is what the index weighs, of 64.
    pub(crate) weight: W,
    /// From 8 bits to those of an endpoint, over 2^15, twice.
    pub(crate) scale: W,
    /// The largest endpoint without its low bit, twice.
    pub(crate) most: W,
    /// From an endpoint to 64 times its 8 bits, twice.
    pub(crate) expand: W,
    /// Masks: no low bit stored apart; one for both endpoints.
    pub(crate) no_low_bit: W,
    pub(crate) one_low_bit: W,
    /// From 8 bits to those of an endpoint, and the largest endpoint, as floats; the one before the largest.
    pub(crate) scale_float: W,
    pub(crate) most_float: W,
    pub(crate) under_most: W,
}

impl<W: Wide> LineFormats<W> {
    /// # Safety
    ///
    /// The instructions of `W`.
    #[inline(always)]
    pub(crate) unsafe fn of(formats: &[&LineFormat; LANES]) -> Self {
        // SAFETY: by contract; there are twelve words in each format, four are read from the first, the fifth and the ninth on.
        unsafe {
            macro_rules! row {
                ($lane:expr, $at:expr) => {
                    W::load_halves(
                        formats[$lane].0.as_ptr().add($at).cast(),
                        formats[$lane + 4].0.as_ptr().add($at).cast(),
                    )
                };
            }
            macro_rules! four {
                ($at:expr) => {{
                    let (a, b, c, d) = (row!(0, $at), row!(1, $at), row!(2, $at), row!(3, $at));
                    let (e, f, g, h) = (a.zip_low32(b), a.zip_high32(b), c.zip_low32(d), c.zip_high32(d));
                    [e.zip_low64(g), e.zip_high64(g), f.zip_low64(h), f.zip_high64(h)]
                }};
            }
            let [steps, last, last_twice, weight] = four!(0);
            let [scale, most, expand, no_low_bit] = four!(4);
            let [one_low_bit, scale_float, most_float, under_most] = four!(8);
            LineFormats {
                steps,
                last,
                last_twice,
                weight,
                scale,
                most,
                expand,
                no_low_bit,
                one_low_bit,
                scale_float,
                most_float,
                under_most,
            }
        }
    }

    /// The same one in every lane.
    ///
    /// # Safety
    ///
    /// The instructions of `W`.
    #[inline(always)]
    pub(crate) unsafe fn all(format: &LineFormat) -> Self {
        // SAFETY: by contract.
        unsafe { Self::of(&[format; LANES]) }
    }
}
