//! Vectors of 32 bits a number for processors with AVX2, a register for each half: the numbers of [`Wide`](super::Wide), faster.

use super::wide::MOST;
use super::{Choice, Sse41, Vector, operations};
use std::arch::x86_64::*;

#[derive(Clone, Copy)]
pub struct WideAvx2(__m256i, __m256i);

/// What one half is made of.
///
/// # Safety
/// Of its functions: the processor has AVX2.
impl WideAvx2 {
    operations! {
        fn widen(from: Sse41) -> Self { WideAvx2(_mm256_cvtepi16_epi32(from.0), _mm256_cvtepi16_epi32(from.1)) }

        // the product would not fit: the last 15 bits of `numbers` are multiplied apart. They have the size of a number of 16 bits, and
        // so has the factor
        fn half_times(numbers: __m256i, factor: __m256i) -> __m256i {
            let end = _mm256_madd_epi16(_mm256_and_si256(numbers, _mm256_set1_epi32(0x7FFF)), factor);
            let end = _mm256_srai_epi32::<15>(_mm256_add_epi32(end, _mm256_set1_epi32(0x4000)));
            _mm256_add_epi32(_mm256_mullo_epi32(_mm256_srai_epi32::<15>(numbers), factor), end)
        }

        // from `largest` on, a coefficient ends past `MOST` whatever `part` is: a half at least, when `whole` is not 1. Stopped there, it
        // fits once multiplied
        fn half_scaled(numbers: __m256i, whole: __m256i, part: __m256i) -> __m256i {
            let largest = _mm256_cvttps_epi32(_mm256_div_ps(_mm256_set1_ps((2 * MOST) as f32), _mm256_cvtepi32_ps(whole)));
            let largest = _mm256_add_epi32(largest, _mm256_set1_epi32(2));
            let numbers = _mm256_min_epi32(_mm256_max_epi32(numbers, _mm256_sub_epi32(_mm256_setzero_si256(), largest)), largest);
            let made = Self::half_times(_mm256_mullo_epi32(numbers, whole), part);
            _mm256_min_epi32(_mm256_max_epi32(made, _mm256_set1_epi32(-MOST)), _mm256_set1_epi32(MOST))
        }

        fn half_one_later(numbers: __m256i, before: __m256i) -> __m256i {
            _mm256_alignr_epi8::<12>(numbers, _mm256_permute2x128_si256::<0x21>(before, numbers))
        }
    }
}

impl Vector for WideAvx2 {
    type Number = i32;

    operations! {
        fn splat(value: i32) -> Self { let half = _mm256_set1_epi32(value); WideAvx2(half, half) }
        fn load(from: *const i32) -> Self { WideAvx2(_mm256_loadu_si256(from.cast()), _mm256_loadu_si256(from.add(8).cast())) }
        fn store(self, to: *mut i32) { self.store_rows(to, to.add(8)) }
        fn load_rows(first: *const i16, second: *const i16) -> Self { Self::widen(Sse41::load_rows(first, second)) }
        fn load_chosen(before: [*const i16; 2], own: [*const i16; 2], choice: &Choice) -> Self {
            Self::widen(Sse41::load_chosen(before, own, choice))
        }
        fn store_rows(self, first: *mut i32, second: *mut i32) {
            _mm256_storeu_si256(first.cast(), self.0);
            _mm256_storeu_si256(second.cast(), self.1);
        }
        fn store_samples(self, to: *mut i16) {
            _mm256_storeu_si256(to.cast(), _mm256_permute4x64_epi64::<0b11_01_10_00>(_mm256_packs_epi32(self.0, self.1)));
        }

        fn add(self, other: Self) -> Self { WideAvx2(_mm256_add_epi32(self.0, other.0), _mm256_add_epi32(self.1, other.1)) }
        fn sub(self, other: Self) -> Self { WideAvx2(_mm256_sub_epi32(self.0, other.0), _mm256_sub_epi32(self.1, other.1)) }
        fn times(self, factor: Self) -> Self { WideAvx2(Self::half_times(self.0, factor.0), Self::half_times(self.1, factor.1)) }
        fn scaled(self, whole: Self, part: Self) -> Self {
            WideAvx2(Self::half_scaled(self.0, whole.0, part.0), Self::half_scaled(self.1, whole.1, part.1))
        }
        fn halved(self) -> Self { WideAvx2(_mm256_srai_epi32::<1>(self.0), _mm256_srai_epi32::<1>(self.1)) }

        fn one_later(self, before: Self) -> Self {
            WideAvx2(Self::half_one_later(self.0, before.0), Self::half_one_later(self.1, before.1))
        }
        fn to_last<const BYTES: i32>(self) -> Self {
            let places = _mm256_add_epi32(_mm256_setr_epi32(0, 1, 2, 3, 4, 5, 6, 7), _mm256_set1_epi32(BYTES / 2));
            WideAvx2(_mm256_permutevar8x32_epi32(self.0, places), _mm256_permutevar8x32_epi32(self.1, places))
        }
        fn by_turns(self, other: Self) -> (Self, Self) {
            let first = [_mm256_unpacklo_epi32(self.0, other.0), _mm256_unpackhi_epi32(self.0, other.0)];
            let second = [_mm256_unpacklo_epi32(self.1, other.1), _mm256_unpackhi_epi32(self.1, other.1)];
            (
                WideAvx2(_mm256_permute2x128_si256::<0x20>(first[0], first[1]), _mm256_permute2x128_si256::<0x20>(second[0], second[1])),
                WideAvx2(_mm256_permute2x128_si256::<0x31>(first[0], first[1]), _mm256_permute2x128_si256::<0x31>(second[0], second[1])),
            )
        }

        fn peak(self, other: Self) -> Self {
            WideAvx2(_mm256_max_epi32(self.0, _mm256_abs_epi32(other.0)), _mm256_max_epi32(self.1, _mm256_abs_epi32(other.1)))
        }
        fn largest(self) -> i32 {
            let mut lanes = [0; 8];
            _mm256_storeu_si256(lanes.as_mut_ptr().cast(), _mm256_max_epi32(self.0, self.1));
            lanes.into_iter().fold(0, i32::max)
        }
    }
}
