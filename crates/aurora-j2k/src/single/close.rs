//! The samples of a block whose passes are over, from its words: the planes of its magnitudes, and its signs.

use super::open_block::OpenBlock;
use super::passes::{FIRST_PASS, SIGNIFICANCE};
use super::tile::{Place, Stripe};
use crate::block::{Cell, Job, SIDE};

/// How far down the passes of a block went.
#[derive(Clone, Copy)]
pub struct Depth {
    /// Planes that they told, and planes below that the segment stopped before.
    pub told: usize,
    pub below: u32,
    /// The last one was a significance pass: the samples that it did not visit are known one plane less finely.
    pub uneven: bool,
    pub lossless: bool,
}

impl Depth {
    pub fn of(job: &Job) -> Depth {
        let last = usize::from(job.passes) + FIRST_PASS - 1;
        let told = last / 3 + 1;
        Depth {
            told,
            below: u32::from(job.planes) - told as u32,
            uneven: last % 3 == SIGNIFICANCE,
            lossless: job.lossless,
        }
    }
}

/// Writes the samples of the 8 x 8 areas that hold something, two tiles each, and gives their map (see `Blocks::run`).
///
/// # Safety
/// The cell is valid for writes, and nothing else touches it.
pub type Close = unsafe fn(&OpenBlock, Depth, *mut Cell) -> u64;

/// The areas of the block where a sample is significant.
#[inline(always)]
fn map_of(block: &OpenBlock) -> u64 {
    let mut map = 0;
    for stripe in 0..block.stripes {
        for tile in 0..block.tiles {
            let i = Stripe::new(stripe).tile(tile);
            map |= u64::from(block.significant[i] & block.valid[i] != 0) << (8 * (stripe / 2) + tile);
        }
    }
    map
}

/// The two tiles of an area of the map: each with the place of its first sample in a cell.
#[inline(always)]
fn tiles_of(area: usize) -> [(Place, usize); 2] {
    let (row, column) = (area / 8 % 8, area % 8);
    [0, 1].map(|half| (Stripe::new(2 * row + half).tile(column), (8 * row + 4 * half) * SIDE + 8 * column))
}

/// Any processor: a column of four samples at a time, 16 bits each in a word.
pub unsafe fn portable(block: &OpenBlock, depth: Depth, out: *mut Cell) -> u64 {
    let map = map_of(block);
    let mut left = map;
    while left != 0 {
        let area = left.trailing_zeros() as usize;
        left &= left - 1;
        for (i, first) in tiles_of(area) {
            let significant = block.significant[i] & block.valid[i];
            let coarse = if depth.uneven { significant & !block.visited[i] } else { 0 };
            let negative = block.negative[i] & significant;
            for x in 0..8 {
                let four = |word: u64| FOUR[(word >> (6 * x + 7) & 15) as usize];
                let magnitude = block.magnitude[..depth.told].iter().fold(0, |m, plane| m * 2 + four(plane[i]));
                // the half step below the last plane told; one of the plane above is twice that
                let mut samples = (magnitude * 2 + four(significant) + four(coarse)) << depth.below;
                if depth.lossless {
                    samples &= 0xFFFE_FFFE_FFFE_FFFE;
                }
                // (a sample that is negative is not zero: no carry goes from one to the next)
                let sign = four(negative);
                samples = (samples ^ (sign * 0xFFFF)) + sign;
                for y in 0..4 {
                    // SAFETY: a sample of the area, in the cell that the caller vouches for.
                    unsafe { out.cast::<i16>().add(first + y * SIDE + x).write((samples >> (16 * y)) as i16) }
                }
            }
        }
    }
    map
}

/// Four bits, each alone in 16.
const FOUR: [u64; 16] = {
    let (mut four, mut i) = ([0; 16], 0);
    while i < 16 {
        four[i] = i as u64 & 1 | (i as u64 >> 1 & 1) << 16 | (i as u64 >> 2 & 1) << 32 | (i as u64 >> 3) << 48;
        i += 1;
    }
    four
};

#[cfg(target_arch = "x86_64")]
pub use x86::{avx2, sse41};

/// All the samples of a tile at a time: the word of a plane is copied everywhere, and each byte keeps the bit of its own sample.
#[cfg(target_arch = "x86_64")]
mod x86 {
    use super::*;
    use std::arch::x86_64::*;

    /// For each sample of a tile, row after row: the byte of the word that holds it, and its bit in that byte.
    #[repr(C, align(32))]
    struct Bytes([u8; 32]);
    static BYTE: Bytes = {
        let (mut byte, mut i) = ([0; 32], 0);
        while i < 32 {
            byte[i] = (bit_of(i) / 8) as u8;
            i += 1;
        }
        Bytes(byte)
    };
    static BIT: Bytes = {
        let (mut bit, mut i) = ([0; 32], 0);
        while i < 32 {
            bit[i] = 1 << (bit_of(i) % 8);
            i += 1;
        }
        Bytes(bit)
    };
    const fn bit_of(i: usize) -> usize {
        6 * (i % 8 + 1) + i / 8 + 1
    }

    /// The planes whose bits go into the high byte of a sample: all but the last seven, which have the half step below them.
    fn in_high_byte(depth: Depth) -> usize {
        depth.told.saturating_sub(7)
    }

    #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]
    pub unsafe fn avx2(block: &OpenBlock, depth: Depth, out: *mut Cell) -> u64 {
        let map = map_of(block);
        // SAFETY: two tables of 32 bytes.
        let (byte, bit) = unsafe {
            (
                _mm256_load_si256((&raw const BYTE).cast()),
                _mm256_load_si256((&raw const BIT).cast()),
            )
        };
        // -1 for each sample whose bit is set
        let spread = |word: u64| {
            let bytes = _mm256_shuffle_epi8(_mm256_set1_epi64x(word as i64), byte);
            _mm256_cmpeq_epi8(_mm256_and_si256(bytes, bit), bit)
        };
        let twice_and = |bytes: __m256i, word: u64| _mm256_sub_epi8(_mm256_add_epi8(bytes, bytes), spread(word));
        let below = _mm_cvtsi32_si128(depth.below as i32);
        let kept = _mm256_set1_epi16(if depth.lossless { !1 } else { !0 });
        let mut left = map;
        while left != 0 {
            let area = left.trailing_zeros() as usize;
            left &= left - 1;
            for (i, first) in tiles_of(area) {
                let significant = block.significant[i] & block.valid[i];
                let (in_high, in_low) = block.magnitude[..depth.told].split_at(in_high_byte(depth));
                let (mut high, mut low) = (_mm256_setzero_si256(), _mm256_setzero_si256());
                for plane in in_high {
                    high = twice_and(high, plane[i]);
                }
                for plane in in_low {
                    low = twice_and(low, plane[i]);
                }
                low = twice_and(low, significant);
                if depth.uneven {
                    low = _mm256_sub_epi8(low, spread(significant & !block.visited[i]));
                }
                let negative = spread(block.negative[i] & significant);
                // rows 0 and 2, rows 1 and 3
                let rows = [
                    (0, _mm256_unpacklo_epi8(low, high), _mm256_unpacklo_epi8(negative, negative)),
                    (1, _mm256_unpackhi_epi8(low, high), _mm256_unpackhi_epi8(negative, negative)),
                ];
                for (row, samples, negative) in rows {
                    let samples = _mm256_and_si256(_mm256_sll_epi16(samples, below), kept);
                    let samples = _mm256_sub_epi16(_mm256_xor_si256(samples, negative), negative);
                    // SAFETY: eight samples of the area each, in the cell that the caller vouches for.
                    unsafe {
                        let to = out.cast::<i16>().add(first + row * SIDE);
                        _mm_storeu_si128(to.cast(), _mm256_castsi256_si128(samples));
                        _mm_storeu_si128(to.add(2 * SIDE).cast(), _mm256_extracti128_si256::<1>(samples));
                    }
                }
            }
        }
        map
    }

    #[target_feature(enable = "sse4.1,ssse3,popcnt")]
    pub unsafe fn sse41(block: &OpenBlock, depth: Depth, out: *mut Cell) -> u64 {
        let map = map_of(block);
        let below = _mm_cvtsi32_si128(depth.below as i32);
        let kept = _mm_set1_epi16(if depth.lossless { !1 } else { !0 });
        let mut left = map;
        while left != 0 {
            let area = left.trailing_zeros() as usize;
            left &= left - 1;
            for (i, first) in tiles_of(area) {
                let significant = block.significant[i] & block.valid[i];
                let (in_high, in_low) = block.magnitude[..depth.told].split_at(in_high_byte(depth));
                // two rows of the tile, then the two others
                for half in 0..2 {
                    // SAFETY: the two halves of tables of 32 bytes.
                    let (byte, bit) = unsafe {
                        let half_of = |table: &Bytes| _mm_load_si128(table.0.as_ptr().cast::<__m128i>().add(half));
                        (half_of(&BYTE), half_of(&BIT))
                    };
                    let spread = |word: u64| {
                        let bytes = _mm_shuffle_epi8(_mm_set1_epi64x(word as i64), byte);
                        _mm_cmpeq_epi8(_mm_and_si128(bytes, bit), bit)
                    };
                    let twice_and = |bytes: __m128i, word: u64| _mm_sub_epi8(_mm_add_epi8(bytes, bytes), spread(word));
                    let (mut high, mut low) = (_mm_setzero_si128(), _mm_setzero_si128());
                    for plane in in_high {
                        high = twice_and(high, plane[i]);
                    }
                    for plane in in_low {
                        low = twice_and(low, plane[i]);
                    }
                    low = twice_and(low, significant);
                    if depth.uneven {
                        low = _mm_sub_epi8(low, spread(significant & !block.visited[i]));
                    }
                    let negative = spread(block.negative[i] & significant);
                    let rows = [
                        (0, _mm_unpacklo_epi8(low, high), _mm_unpacklo_epi8(negative, negative)),
                        (1, _mm_unpackhi_epi8(low, high), _mm_unpackhi_epi8(negative, negative)),
                    ];
                    for (row, samples, negative) in rows {
                        let samples = _mm_and_si128(_mm_sll_epi16(samples, below), kept);
                        let samples = _mm_sub_epi16(_mm_xor_si128(samples, negative), negative);
                        // SAFETY: eight samples of the area, in the cell that the caller vouches for.
                        unsafe { _mm_storeu_si128(out.cast::<i16>().add(first + (2 * half + row) * SIDE).cast(), samples) }
                    }
                }
            }
        }
        map
    }
}
