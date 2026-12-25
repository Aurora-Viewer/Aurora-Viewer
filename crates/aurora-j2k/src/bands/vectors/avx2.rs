//! Vectors for processors with AVX2: both halves in one register.

use super::{Choice, Pixels, Portable, Sse41, Vector, operations};
use std::arch::x86_64::*;

#[derive(Clone, Copy)]
pub struct Avx2(__m256i);

impl Avx2 {
    /// The same sixteen bytes in both halves.
    ///
    /// # Safety
    /// The processor has AVX2.
    #[inline(always)]
    unsafe fn twice(bytes: &[u8; 16]) -> __m256i {
        // SAFETY: the caller's word, and sixteen bytes to read.
        unsafe { _mm256_broadcastsi128_si256(_mm_loadu_si128(bytes.as_ptr().cast())) }
    }

    /// Eight pixels of a row: for each colour, the sums of two neighbours.
    ///
    /// # Safety
    /// The processor has AVX2; 32 bytes at `row`.
    #[inline(always)]
    unsafe fn two_by_two(row: *const u8) -> __m256i {
        // SAFETY: the caller's word.
        unsafe {
            let side_by_side = Self::twice(&[0, 4, 1, 5, 2, 6, 3, 7, 8, 12, 9, 13, 10, 14, 11, 15]);
            _mm256_maddubs_epi16(
                _mm256_shuffle_epi8(_mm256_loadu_si256(row.cast()), side_by_side),
                _mm256_set1_epi8(1),
            )
        }
    }
}

impl Vector for Avx2 {
    type Number = i16;

    operations! {
        fn splat(value: i32) -> Self { Avx2(_mm256_set1_epi16(value as i16)) }
        fn load(from: *const i16) -> Self { Avx2(_mm256_loadu_si256(from.cast())) }
        fn store(self, to: *mut i16) { _mm256_storeu_si256(to.cast(), self.0) }
        fn load_rows(first: *const i16, second: *const i16) -> Self {
            Avx2(_mm256_inserti128_si256::<1>(_mm256_castsi128_si256(_mm_loadu_si128(first.cast())), _mm_loadu_si128(second.cast())))
        }
        fn load_chosen(before: [*const i16; 2], own: [*const i16; 2], choice: &Choice) -> Self {
            let (before, own) = (Self::load_rows(before[0], before[1]).0, Self::load_rows(own[0], own[1]).0);
            Avx2(_mm256_or_si256(_mm256_shuffle_epi8(before, Self::twice(&choice[0])), _mm256_shuffle_epi8(own, Self::twice(&choice[1]))))
        }
        fn store_rows(self, first: *mut i16, second: *mut i16) {
            _mm_storeu_si128(first.cast(), _mm256_castsi256_si128(self.0));
            _mm_storeu_si128(second.cast(), _mm256_extracti128_si256::<1>(self.0));
        }
        fn store_samples(self, to: *mut i16) { self.store(to) }

        fn aim(at: *const i16, map: u64, nothing: *const i16, to: &mut [*const i16; 8]) {
            let (at, map, nothing) = (_mm256_set1_epi64x(at as i64), _mm256_set1_epi64x(map as i64), _mm256_set1_epi64x(nothing as i64));
            let bits = [_mm256_setr_epi64x(1, 2, 4, 8), _mm256_setr_epi64x(16, 32, 64, 128)];
            // in bytes
            let further = [_mm256_setr_epi64x(0, 16, 32, 48), _mm256_setr_epi64x(64, 80, 96, 112)];
            for four in 0..2 {
                let is_set = _mm256_cmpeq_epi64(_mm256_and_si256(map, bits[four]), bits[four]);
                let aimed = _mm256_blendv_epi8(nothing, _mm256_add_epi64(at, further[four]), is_set);
                _mm256_storeu_si256(to.as_mut_ptr().add(4 * four).cast(), aimed);
            }
        }

        fn add(self, other: Self) -> Self { Avx2(_mm256_add_epi16(self.0, other.0)) }
        fn sub(self, other: Self) -> Self { Avx2(_mm256_sub_epi16(self.0, other.0)) }
        fn saturating_add(self, other: Self) -> Self { Avx2(_mm256_adds_epi16(self.0, other.0)) }
        fn saturating_sub(self, other: Self) -> Self { Avx2(_mm256_subs_epi16(self.0, other.0)) }
        fn times(self, factor: Self) -> Self { Avx2(_mm256_mulhrs_epi16(self.0, factor.0)) }
        fn scaled(self, whole: Self, part: Self) -> Self { Avx2(_mm256_mullo_epi16(self.0, whole.0)).times(part) }
        fn halved(self) -> Self { Avx2(_mm256_srai_epi16::<1>(self.0)) }

        fn one_later(self, before: Self) -> Self { Avx2(_mm256_alignr_epi8::<14>(self.0, before.0)) }
        fn to_last<const BYTES: i32>(self) -> Self { Avx2(_mm256_alignr_epi8::<BYTES>(self.0, self.0)) }
        fn by_turns(self, other: Self) -> (Self, Self) {
            (Avx2(_mm256_unpacklo_epi16(self.0, other.0)), Avx2(_mm256_unpackhi_epi16(self.0, other.0)))
        }

        fn peak(self, other: Self) -> Self { Avx2(_mm256_max_epu16(self.0, _mm256_abs_epi16(other.0))) }
        fn largest(self) -> i32 { Sse41(_mm256_castsi256_si128(self.0), _mm256_extracti128_si256::<1>(self.0)).largest() }
    }
}

impl Pixels for Avx2 {
    type Bytes = __m256i;

    operations! {
        fn to_bytes(self, other: Self) -> __m256i { _mm256_packus_epi16(self.0, other.0) }
        fn opaque() -> __m256i { _mm256_set1_epi8(-1) }
        fn store_pixels(channels: [__m256i; 4], first: *mut u8, second: *mut u8) {
            let [red, green, blue, alpha] = channels;
            let red_green = [_mm256_unpacklo_epi8(red, green), _mm256_unpackhi_epi8(red, green)];
            let blue_alpha = [_mm256_unpacklo_epi8(blue, alpha), _mm256_unpackhi_epi8(blue, alpha)];
            for (i, row) in [first, second].into_iter().enumerate() {
                // four pixels of each half
                let left = _mm256_unpacklo_epi16(red_green[i], blue_alpha[i]);
                let right = _mm256_unpackhi_epi16(red_green[i], blue_alpha[i]);
                _mm_storeu_si128(row.cast(), _mm256_castsi256_si128(left));
                _mm_storeu_si128(row.add(16).cast(), _mm256_castsi256_si128(right));
                _mm_storeu_si128(row.add(32).cast(), _mm256_extracti128_si256::<1>(left));
                _mm_storeu_si128(row.add(48).cast(), _mm256_extracti128_si256::<1>(right));
            }
        }

        fn nothing_counted() -> [__m256i; 3] { [_mm256_setzero_si256(), _mm256_setzero_si256(), _mm256_set1_epi8(-1)] }
        fn count(alpha: __m256i, counts: [__m256i; 3]) -> [__m256i; 3] {
            // 13 to 242 are 0 to 229 here, as unsigned bytes
            let from_13 = _mm256_sub_epi8(alpha, _mm256_set1_epi8(13));
            let clear = _mm256_cmpeq_epi8(_mm256_min_epu8(alpha, _mm256_set1_epi8(249_u8 as i8)), alpha);
            let partial = _mm256_cmpeq_epi8(_mm256_min_epu8(from_13, _mm256_set1_epi8(229_u8 as i8)), from_13);
            // (what is true is -1)
            [_mm256_sub_epi8(counts[0], clear), _mm256_sub_epi8(counts[1], partial), _mm256_min_epu8(counts[2], alpha)]
        }
        fn total(counts: [__m256i; 3]) -> ([usize; 2], u8) {
            let mut lanes = [[0; 32]; 3];
            for (to, counts) in lanes.iter_mut().zip(counts) {
                _mm256_storeu_si256(to.as_mut_ptr().cast(), counts);
            }
            Portable::total(lanes)
        }

        fn halve(first: *const u8, second: *const u8, to: *mut u8) {
            // (a product by 8192 is a quarter, to the nearest)
            let quarter = _mm256_set1_epi16(8192);
            let left = _mm256_mulhrs_epi16(_mm256_add_epi16(Self::two_by_two(first), Self::two_by_two(second)), quarter);
            let right = _mm256_mulhrs_epi16(_mm256_add_epi16(Self::two_by_two(first.add(32)), Self::two_by_two(second.add(32))), quarter);
            _mm256_storeu_si256(to.cast(), _mm256_permute4x64_epi64::<0b11_01_10_00>(_mm256_packus_epi16(left, right)));
        }
    }
}
