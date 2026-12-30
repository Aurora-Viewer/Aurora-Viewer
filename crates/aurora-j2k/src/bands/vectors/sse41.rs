//! Vectors for processors without AVX2: a register for each half, and nothing newer than SSE4.1.

use super::{Choice, Pixels, Portable, Vector, operations};
use std::arch::x86_64::*;

#[derive(Clone, Copy)]
pub struct Sse41(pub __m128i, pub __m128i);

impl Sse41 {
    /// Four pixels of a row: for each colour, the sums of two neighbours.
    ///
    /// # Safety
    /// The processor has SSSE3; 16 bytes at `row`.
    #[inline(always)]
    unsafe fn two_by_two(row: *const u8) -> __m128i {
        // SAFETY: the caller's word.
        unsafe {
            let side_by_side = _mm_setr_epi8(0, 4, 1, 5, 2, 6, 3, 7, 8, 12, 9, 13, 10, 14, 11, 15);
            _mm_maddubs_epi16(_mm_shuffle_epi8(_mm_loadu_si128(row.cast()), side_by_side), _mm_set1_epi8(1))
        }
    }

    /// Two pixels in 16 bits a colour, out of four in each row.
    ///
    /// # Safety
    /// The processor has SSSE3; 16 bytes at both pointers.
    #[inline(always)]
    unsafe fn mean(first: *const u8, second: *const u8) -> __m128i {
        // SAFETY: the caller's word.
        unsafe {
            let sums = _mm_add_epi16(Self::two_by_two(first), Self::two_by_two(second));
            // (a product by 8192 is a quarter, to the nearest)
            _mm_mulhrs_epi16(sums, _mm_set1_epi16(8192))
        }
    }
}

impl Vector for Sse41 {
    type Number = i16;

    operations! {
        fn splat(value: i32) -> Self { let half = _mm_set1_epi16(value as i16); Sse41(half, half) }
        fn load(from: *const i16) -> Self { Self::load_rows(from, from.add(8)) }
        fn store(self, to: *mut i16) { self.store_rows(to, to.add(8)) }
        fn load_rows(first: *const i16, second: *const i16) -> Self { Sse41(_mm_loadu_si128(first.cast()), _mm_loadu_si128(second.cast())) }
        fn load_chosen(before: [*const i16; 2], own: [*const i16; 2], choice: &Choice) -> Self {
            let (before, own) = (Self::load_rows(before[0], before[1]), Self::load_rows(own[0], own[1]));
            let (of_before, of_own) = (_mm_loadu_si128(choice[0].as_ptr().cast()), _mm_loadu_si128(choice[1].as_ptr().cast()));
            Sse41(
                _mm_or_si128(_mm_shuffle_epi8(before.0, of_before), _mm_shuffle_epi8(own.0, of_own)),
                _mm_or_si128(_mm_shuffle_epi8(before.1, of_before), _mm_shuffle_epi8(own.1, of_own)),
            )
        }
        fn store_rows(self, first: *mut i16, second: *mut i16) {
            _mm_storeu_si128(first.cast(), self.0);
            _mm_storeu_si128(second.cast(), self.1);
        }
        fn store_samples(self, to: *mut i16) { self.store(to) }

        fn add(self, other: Self) -> Self { Sse41(_mm_add_epi16(self.0, other.0), _mm_add_epi16(self.1, other.1)) }
        fn sub(self, other: Self) -> Self { Sse41(_mm_sub_epi16(self.0, other.0), _mm_sub_epi16(self.1, other.1)) }
        fn saturating_add(self, other: Self) -> Self { Sse41(_mm_adds_epi16(self.0, other.0), _mm_adds_epi16(self.1, other.1)) }
        fn saturating_sub(self, other: Self) -> Self { Sse41(_mm_subs_epi16(self.0, other.0), _mm_subs_epi16(self.1, other.1)) }
        fn times(self, factor: Self) -> Self { Sse41(_mm_mulhrs_epi16(self.0, factor.0), _mm_mulhrs_epi16(self.1, factor.1)) }
        fn scaled(self, whole: Self, part: Self) -> Self {
            Sse41(_mm_mullo_epi16(self.0, whole.0), _mm_mullo_epi16(self.1, whole.1)).times(part)
        }
        fn halved(self) -> Self { Sse41(_mm_srai_epi16::<1>(self.0), _mm_srai_epi16::<1>(self.1)) }

        fn one_later(self, before: Self) -> Self {
            Sse41(_mm_alignr_epi8::<14>(self.0, before.0), _mm_alignr_epi8::<14>(self.1, before.1))
        }
        fn to_last<const BYTES: i32>(self) -> Self {
            Sse41(_mm_alignr_epi8::<BYTES>(self.0, self.0), _mm_alignr_epi8::<BYTES>(self.1, self.1))
        }
        fn by_turns(self, other: Self) -> (Self, Self) {
            (
                Sse41(_mm_unpacklo_epi16(self.0, other.0), _mm_unpacklo_epi16(self.1, other.1)),
                Sse41(_mm_unpackhi_epi16(self.0, other.0), _mm_unpackhi_epi16(self.1, other.1)),
            )
        }

        fn peak(self, other: Self) -> Self {
            Sse41(_mm_max_epu16(self.0, _mm_abs_epi16(other.0)), _mm_max_epu16(self.1, _mm_abs_epi16(other.1)))
        }
        fn largest(self) -> i32 {
            // there is an instruction for the smallest one: that of the complements
            let complements = _mm_xor_si128(_mm_max_epu16(self.0, self.1), _mm_set1_epi16(-1));
            0xFFFF - (_mm_cvtsi128_si32(_mm_minpos_epu16(complements)) & 0xFFFF)
        }
    }
}

impl Pixels for Sse41 {
    type Bytes = [__m128i; 2];

    operations! {
        fn to_bytes(self, other: Self) -> [__m128i; 2] { [_mm_packus_epi16(self.0, other.0), _mm_packus_epi16(self.1, other.1)] }
        fn opaque() -> [__m128i; 2] { [_mm_set1_epi8(-1); 2] }
        fn store_pixels(channels: [[__m128i; 2]; 4], first: *mut u8, second: *mut u8) {
            for half in 0..2 {
                let [red, green, blue, alpha] = channels.map(|bytes| bytes[half]);
                let red_green = [_mm_unpacklo_epi8(red, green), _mm_unpackhi_epi8(red, green)];
                let blue_alpha = [_mm_unpacklo_epi8(blue, alpha), _mm_unpackhi_epi8(blue, alpha)];
                for (i, row) in [first, second].into_iter().enumerate() {
                    let row = row.add(32 * half);
                    _mm_storeu_si128(row.cast(), _mm_unpacklo_epi16(red_green[i], blue_alpha[i]));
                    _mm_storeu_si128(row.add(16).cast(), _mm_unpackhi_epi16(red_green[i], blue_alpha[i]));
                }
            }
        }

        fn nothing_counted() -> [[__m128i; 2]; 3] { [[_mm_setzero_si128(); 2], [_mm_setzero_si128(); 2], [_mm_set1_epi8(-1); 2]] }
        fn count(alpha: [__m128i; 2], counts: [[__m128i; 2]; 3]) -> [[__m128i; 2]; 3] {
            let mut counts = counts;
            for (half, alpha) in alpha.into_iter().enumerate() {
                // 13 to 242 are 0 to 229 here, as unsigned bytes
                let from_13 = _mm_sub_epi8(alpha, _mm_set1_epi8(13));
                let clear = _mm_cmpeq_epi8(_mm_min_epu8(alpha, _mm_set1_epi8(249_u8 as i8)), alpha);
                let partial = _mm_cmpeq_epi8(_mm_min_epu8(from_13, _mm_set1_epi8(229_u8 as i8)), from_13);
                // (what is true is -1)
                counts[0][half] = _mm_sub_epi8(counts[0][half], clear);
                counts[1][half] = _mm_sub_epi8(counts[1][half], partial);
                counts[2][half] = _mm_min_epu8(counts[2][half], alpha);
            }
            counts
        }
        fn total(counts: [[__m128i; 2]; 3]) -> ([usize; 2], u8) {
            let mut lanes = [[0; 32]; 3];
            for (to, counts) in lanes.iter_mut().zip(counts) {
                _mm_storeu_si128(to.as_mut_ptr().cast(), counts[0]);
                _mm_storeu_si128(to[16..].as_mut_ptr().cast(), counts[1]);
            }
            Portable::total(lanes)
        }

        fn halve(first: *const u8, second: *const u8, to: *mut u8) {
            for half in 0..2 {
                let (first, second) = (first.add(32 * half), second.add(32 * half));
                let mean = _mm_packus_epi16(Self::mean(first, second), Self::mean(first.add(16), second.add(16)));
                _mm_storeu_si128(to.add(16 * half).cast(), mean);
            }
        }
    }
}
