//! The samples of a block, from the bits of its planes.
//!
//! A magnitude is told in halves of a quantiser step: the bits of the planes that were decoded, then a one, which is the middle of what is
//! left unknown.

use super::level::Level;
use super::samples::Samples;
use super::tile::bit_of;
use std::ops::Range;

/// What the planes of a block stand for, and how far down its passes went.
#[derive(Clone, Copy, Default, Debug)]
pub struct Depth {
    /// Its planes, those that a region of interest adds included, how many of the lowest ones are below that region (0: there is none), and
    /// how many its band has without it.
    pub planes: u32,
    pub region_shift: u32,
    pub band_planes: u32,
    /// Planes that were decoded, from the first one on.
    pub told: u32,
    /// The last pass was one of significance: the samples that it did not visit are known one plane less finely.
    pub is_uneven: bool,
}

/// The samples of the region of interest, or the others: which planes tell them, what the last one of these is worth, as a power of two of
/// a step, and whether some samples are known one plane less finely.
struct Kind {
    planes: Range<usize>,
    low: u32,
    is_uneven: bool,
}

impl Depth {
    /// What the last plane decoded is worth.
    fn last(&self) -> u32 {
        self.planes - self.told
    }

    /// The samples that are not of the region: what is above the planes of their band is not theirs. No encoder puts anything there.
    fn outside(&self) -> Kind {
        let above = self.planes.saturating_sub(self.band_planes).min(self.told);
        Kind {
            planes: above as usize..self.told as usize,
            low: self.last().min(self.band_planes),
            is_uneven: self.is_uneven && self.last() < self.band_planes,
        }
    }

    /// Those of the region, which appear in the planes that it adds.
    fn inside(&self) -> Kind {
        let above = self.planes.saturating_sub(self.region_shift).min(self.told);
        Kind {
            planes: 0..above as usize,
            low: self.last().max(self.region_shift) - self.region_shift,
            is_uneven: self.is_uneven && self.last() >= self.region_shift,
        }
    }

    /// Bits of the longest magnitude, its half included.
    pub fn bits(&self) -> u32 {
        let inside = if self.region_shift > 0 {
            self.planes.saturating_sub(self.region_shift)
        } else {
            0
        };
        1 + inside.max(self.planes.min(self.band_planes))
    }
}

/// What the samples are written in.
pub trait Value: Copy + 'static {
    const ZERO: Self;
    /// Bytes of it.
    const BYTES: usize;
    /// `byte`, moved up by `up` bits, and put beside what is there.
    fn with(self, byte: u8, up: u32) -> Self;
    /// Moved up by `low` bits; without its lowest bit when it is a half that is no value; and negative.
    fn sample(self, low: u32, is_lossless: bool, is_negative: u8) -> Self;
}
macro_rules! value {
    ($type:ty) => {
        impl Value for $type {
            const ZERO: Self = 0;
            const BYTES: usize = size_of::<Self>();
            #[inline(always)]
            fn with(self, byte: u8, up: u32) -> Self {
                self | <$type>::from(byte) << up
            }
            #[inline(always)]
            fn sample(self, low: u32, is_lossless: bool, is_negative: u8) -> Self {
                let sign = <$type>::from(is_negative);
                (self << low & !<$type>::from(is_lossless) ^ -sign) + sign
            }
        }
    };
}
value!(i16);
value!(i32);
value!(i64);

/// Writes the samples of a block among the zeros of `out`, its rows `stride` apart. In a lossless file, half a step is no value.
//
// (No closure here nor in what follows: the compiler makes a function of its own of one that serves twice, without the instructions of the
// level.)
#[inline(always)]
pub fn write<L: Level, V: Value>(samples: &Samples, depth: &Depth, is_lossless: bool, stride: usize, out: &mut [V]) {
    if depth.told == 0 {
        return;
    }
    let (outside, inside) = (depth.outside(), depth.inside());
    for tile in samples.tiles() {
        let some = samples.any(tile.place, 0..depth.told as usize);
        if some == 0 {
            continue;
        }
        let region = if depth.region_shift == 0 {
            0
        } else {
            samples.any(tile.place, inside.planes.clone())
        };
        let mut all = of_kind::<L, V>(samples, tile.place, &outside, some & !region, is_lossless);
        if region != 0 {
            let others = of_kind::<L, V>(samples, tile.place, &inside, region, is_lossless);
            for (i, (to, value)) in all.iter_mut().zip(others).enumerate() {
                if region >> bit_of(i) & 1 != 0 {
                    *to = value;
                }
            }
        }
        for (row, values) in all.as_chunks::<8>().0.iter().enumerate().take(tile.rows) {
            let to = &mut out[(tile.row + row) * stride + tile.column..][..tile.columns];
            if let Some(to) = to.as_mut_array::<8>() {
                *to = *values;
            } else {
                to.copy_from_slice(&values[..tile.columns]);
            }
        }
    }
}

/// The samples of a tile that are in `own`, all of one kind; zeros elsewhere.
#[inline(always)]
fn of_kind<L: Level, V: Value>(samples: &Samples, place: usize, kind: &Kind, own: u64, is_lossless: bool) -> [V; 32] {
    let (negative, visited) = samples.negative_and_visited(place);
    let coarse = if kind.is_uneven { own & !visited } else { 0 };
    // the words of the planes, first one first, then those of the half
    let mut words = [0; 64];
    let count = kind.planes.len() + 1;
    for (to, word) in words.iter_mut().zip(samples.in_planes(place, kind.planes.clone())) {
        *to = word & own;
    }
    if count > 1 {
        // (nothing is known of them in the last plane: that is where their half is)
        words[count - 2] |= coarse;
    }
    words[count - 1] = own & !coarse;
    let mut values = [V::ZERO; 32];
    for (byte, words) in words[..count].rchunks(8).enumerate().take(V::BYTES) {
        // SAFETY: asked of the caller, see `Level`.
        let bytes = unsafe { L::bytes(words) };
        for (value, byte_of_it) in values.iter_mut().zip(bytes) {
            *value = value.with(byte_of_it, 8 * byte as u32);
        }
    }
    // SAFETY: the same.
    let negative = unsafe { L::bytes(&[negative & own]) };
    for (value, is_negative) in values.iter_mut().zip(negative) {
        *value = value.sample(kind.low, is_lossless, is_negative);
    }
    values
}
