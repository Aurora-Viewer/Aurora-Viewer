//! The same with vectors of 256 bits.

mod lifting;

use super::super::bit_planes::EightRows;
use super::super::instructions::{Avx2, Instructions, Portable};
use super::rows::{Ring, Row};
use super::{Low, Machine, Sample, Steps};
use crate::processor::each;
pub use lifting::{Integers, Reals, Vector};
use std::arch::x86_64::*;

impl Machine for Avx2 {
    #[inline(always)]
    fn instructions(self) -> Instructions {
        Instructions::Avx2(self)
    }

    #[inline(always)]
    fn deal(self, pixels: &[u8], half: usize, to: &mut [Vec<u8>]) {
        match to.len() {
            // SAFETY: `self` is the proof that the processor has AVX2.
            3 => unsafe { deal::<3>(pixels, half, to) },
            // SAFETY: `self` is the proof that the processor has AVX2.
            4 => unsafe { deal::<4>(pixels, half, to) },
            _ => Portable.deal(pixels, half, to),
        }
    }

    #[inline(always)]
    fn lift_down<T: Sample>(self, ring: &mut Ring<T>, pair: usize, height: usize) {
        // SAFETY: `self` is the proof that the processor has AVX2.
        unsafe { lifting::down::<T::Vector>(ring, pair, height) }
    }

    #[inline(always)]
    fn lift_along<T: Sample>(self, row: Row<T>, low: Low<T>, high: Steps) {
        // SAFETY: `self` is the proof that the processor has AVX2.
        unsafe { lifting::along::<T::Vector>(row, low, high) }
    }

    #[inline(always)]
    fn cut<const WIDTH: usize>(self, rows: [&[i16; WIDTH]; 8], to: &mut Vec<EightRows>) {
        // SAFETY: `self` is the proof that the processor has AVX2.
        unsafe { cut(rows, to) }
    }
}

/// Of sixteen pixels of three bytes, in three vectors: where each vector has the bytes of a component, for the even pixels, then the odd
/// ones. By component, then by vector; -1 for those that another vector has.
static THREES: [[[i8; 16]; 3]; 3] = {
    let mut table = [[[-1; 16]; 3]; 3];
    let mut i = 0;
    while i < 48 {
        let (pixel, component) = (i / 3, i % 3);
        table[component][i / 16][pixel / 2 + pixel % 2 * 8] = (i % 16) as i8;
        i += 1;
    }
    table
};

/// Pixels of `N` bytes, 3 or 4, sixteen at a time.
#[inline]
#[target_feature(enable = "avx2")]
fn deal<const N: usize>(pixels: &[u8], half: usize, to: &mut [Vec<u8>]) {
    let sixteens = pixels.chunks_exact(16 * N);
    // (what follows the last pixels is zeros)
    let mut last = [0; 64];
    last[..sixteens.remainder().len()].copy_from_slice(sixteens.remainder());
    let left = !sixteens.remainder().is_empty();
    for (i, sixteen) in sixteens.chain(left.then_some(&last[..16 * N])).enumerate() {
        let vector = |k: usize| {
            let bytes: &[u8; 16] = sixteen[16 * k..].first_chunk().expect("16 pixels of `N` bytes");
            // SAFETY: 16 bytes.
            unsafe { _mm_loadu_si128(bytes.as_ptr().cast()) }
        };
        // by component: eight even pixels, then eight odd ones
        let mut dealt = [_mm_setzero_si128(); 4];
        if N == 3 {
            let vectors = [vector(0), vector(1), vector(2)];
            for (dealt, places) in dealt.iter_mut().zip(&THREES) {
                for (vector, places) in vectors.iter().zip(places) {
                    // SAFETY: 16 bytes.
                    let places = unsafe { _mm_loadu_si128(places.as_ptr().cast()) };
                    *dealt = _mm_or_si128(*dealt, _mm_shuffle_epi8(*vector, places));
                }
            }
        } else {
            // the pixels of a vector by component, the even ones first; then the vectors together, by pairs
            let order = _mm_setr_epi8(0, 8, 4, 12, 1, 9, 5, 13, 2, 10, 6, 14, 3, 11, 7, 15);
            let by_four = each([vector(0), vector(1), vector(2), vector(3)], |vector| {
                _mm_shuffle_epi8(vector, order)
            });
            let first = [
                _mm_unpacklo_epi16(by_four[0], by_four[1]),
                _mm_unpackhi_epi16(by_four[0], by_four[1]),
            ];
            let last = [
                _mm_unpacklo_epi16(by_four[2], by_four[3]),
                _mm_unpackhi_epi16(by_four[2], by_four[3]),
            ];
            dealt = [
                _mm_unpacklo_epi32(first[0], last[0]),
                _mm_unpackhi_epi32(first[0], last[0]),
                _mm_unpacklo_epi32(first[1], last[1]),
                _mm_unpackhi_epi32(first[1], last[1]),
            ];
        }
        for (to, dealt) in to.iter_mut().zip(dealt) {
            for (from, eight) in [(8 * i, dealt), (half + 8 * i, _mm_unpackhi_epi64(dealt, dealt))] {
                let to: &mut [u8; 8] = to[from..].first_chunk_mut().expect("a half has whole lines");
                // SAFETY: 8 bytes.
                unsafe { _mm_storel_epi64(to.as_mut_ptr().cast(), eight) };
            }
        }
    }
}

/// Four vectors of sixteen samples: those of a row, then zeros.
#[inline]
#[target_feature(enable = "avx2")]
fn load<const WIDTH: usize>(row: &[i16; WIDTH]) -> [__m256i; 4] {
    let mut vectors = [_mm256_setzero_si256(); 4];
    for (vector, sixteen) in vectors.iter_mut().zip(row.as_chunks::<16>().0) {
        // SAFETY: sixteen samples.
        *vector = unsafe { _mm256_loadu_si256(sixteen.as_ptr().cast()) };
    }
    vectors
}

#[inline]
#[target_feature(enable = "avx2")]
fn cut<const WIDTH: usize>(rows: [&[i16; WIDTH]; 8], to: &mut Vec<EightRows>) {
    // the bits that the magnitudes have all together, in the first 32 columns and in the last ones
    let mut bits = [_mm256_setzero_si256(); 2];
    for row in rows {
        let [first, second, third, last] = each(load(row), |samples| _mm256_abs_epi16(samples));
        bits[0] = _mm256_or_si256(bits[0], _mm256_or_si256(first, second));
        bits[1] = _mm256_or_si256(bits[1], _mm256_or_si256(third, last));
    }
    let [first, last] = bits.map(|bits| {
        let bits = _mm_or_si128(_mm256_castsi256_si128(bits), _mm256_extracti128_si256::<1>(bits));
        let bits = _mm_cvtsi128_si64(_mm_or_si128(bits, _mm_unpackhi_epi64(bits, bits))) as u64;
        let bits = bits | bits >> 32;
        (bits | bits >> 16) as u16
    });
    let planes = (u16::BITS - (first | last).leading_zeros()) as usize;
    if planes == 0 {
        return;
    }
    let start = to.len();
    to.resize(start + 1 + planes, [0; 8]);
    let to = &mut to[start..];
    match (last > 0, planes > 8) {
        (false, false) => cut_into::<WIDTH, false, false>(rows, to),
        (false, true) => cut_into::<WIDTH, false, true>(rows, to),
        (true, false) => cut_into::<WIDTH, true, false>(rows, to),
        (true, true) => cut_into::<WIDTH, true, true>(rows, to),
    }
}

/// `WIDE`: more than the first 32 columns hold something. `DEEP`: more than the first eight planes do.
#[inline]
#[target_feature(enable = "avx2")]
fn cut_into<const WIDTH: usize, const WIDE: bool, const DEEP: bool>(rows: [&[i16; WIDTH]; 8], to: &mut [EightRows]) {
    let (negative, magnitudes) = to.split_first_mut().expect("one set and more");
    let (low_planes, high_planes) = magnitudes.split_at_mut(if DEEP { 8 } else { magnitudes.len() });
    // The highest bit of each byte is the one that goes into a set. These bring the highest plane there.
    let up = |planes: &[EightRows]| _mm_cvtsi32_si128(8 - planes.len() as i32);
    let (low_up, high_up) = (up(low_planes), up(high_planes));
    // the highest bits of 64 bytes, or of 32 when the other ones hold nothing
    let highest = |bytes: [__m256i; 2]| {
        let first = u64::from(_mm256_movemask_epi8(bytes[0]) as u32);
        if WIDE {
            first | u64::from(_mm256_movemask_epi8(bytes[1]) as u32) << 32
        } else {
            first
        }
    };
    for (y, row) in rows.into_iter().enumerate() {
        let samples = load(row);
        let signs = |a, b| _mm256_permute4x64_epi64::<0xD8>(_mm256_packs_epi16(a, b));
        negative[y] = highest([signs(samples[0], samples[1]), signs(samples[2], samples[3])]);
        let sizes = each(samples, |samples| _mm256_abs_epi16(samples));
        let write = |sizes: [__m256i; 4], up, planes: &mut [EightRows]| {
            let bytes = |a, b| _mm256_sll_epi16(_mm256_permute4x64_epi64::<0xD8>(_mm256_packus_epi16(a, b)), up);
            let mut bytes = [bytes(sizes[0], sizes[1]), bytes(sizes[2], sizes[3])];
            for plane in planes.iter_mut().rev() {
                plane[y] = highest(bytes);
                bytes = each(bytes, |bytes| _mm256_add_epi8(bytes, bytes));
            }
        };
        if DEEP {
            write(
                each(sizes, |sizes| _mm256_and_si256(sizes, _mm256_set1_epi16(0xFF))),
                low_up,
                low_planes,
            );
            write(each(sizes, |sizes| _mm256_srli_epi16::<8>(sizes)), high_up, high_planes);
        } else {
            write(sizes, low_up, low_planes);
        }
    }
}
