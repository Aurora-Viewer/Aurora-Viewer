//! Vectors of 32 bits a number for processors without AVX2, two registers for each half: the numbers of [`Wide`](super::Wide), faster.

use super::wide::MOST;
use super::{Choice, Sse41, Vector, operations};
use std::arch::x86_64::*;

#[derive(Clone, Copy)]
pub struct WideSse41([__m128i; 4]);

/// Makes each of the four registers. (Not with a closure: it would not have the features of the function around it.)
macro_rules! each {
    ($register:ident => $made:expr) => {
        WideSse41([
            {
                let $register = 0;
                $made
            },
            {
                let $register = 1;
                $made
            },
            {
                let $register = 2;
                $made
            },
            {
                let $register = 3;
                $made
            },
        ])
    };
}

/// What one register is made of.
///
/// # Safety
/// Of its functions: the processor has SSE4.1.
impl WideSse41 {
    operations! {
        fn widen(from: Sse41) -> Self {
            WideSse41([
                _mm_cvtepi16_epi32(from.0),
                _mm_cvtepi16_epi32(_mm_srli_si128::<8>(from.0)),
                _mm_cvtepi16_epi32(from.1),
                _mm_cvtepi16_epi32(_mm_srli_si128::<8>(from.1)),
            ])
        }

        // the product would not fit: the last 15 bits of `numbers` are multiplied apart. They have the size of a number of 16 bits, and
        // so has the factor
        fn four_times(numbers: __m128i, factor: __m128i) -> __m128i {
            let end = _mm_madd_epi16(_mm_and_si128(numbers, _mm_set1_epi32(0x7FFF)), factor);
            let end = _mm_srai_epi32::<15>(_mm_add_epi32(end, _mm_set1_epi32(0x4000)));
            _mm_add_epi32(_mm_mullo_epi32(_mm_srai_epi32::<15>(numbers), factor), end)
        }

        // from `largest` on, a coefficient ends past `MOST` whatever `part` is: a half at least, when `whole` is not 1. Stopped there, it
        // fits once multiplied
        fn four_scaled(numbers: __m128i, whole: __m128i, part: __m128i) -> __m128i {
            let largest = _mm_cvttps_epi32(_mm_div_ps(_mm_set1_ps((2 * MOST) as f32), _mm_cvtepi32_ps(whole)));
            let largest = _mm_add_epi32(largest, _mm_set1_epi32(2));
            let numbers = _mm_min_epi32(_mm_max_epi32(numbers, _mm_sub_epi32(_mm_setzero_si128(), largest)), largest);
            let made = Self::four_times(_mm_mullo_epi32(numbers, whole), part);
            _mm_min_epi32(_mm_max_epi32(made, _mm_set1_epi32(-MOST)), _mm_set1_epi32(MOST))
        }
    }
}

impl Vector for WideSse41 {
    type Number = i32;

    operations! {
        fn splat(value: i32) -> Self { WideSse41([_mm_set1_epi32(value); 4]) }
        fn load(from: *const i32) -> Self { each!(i => _mm_loadu_si128(from.add(4 * i).cast())) }
        fn store(self, to: *mut i32) { self.store_rows(to, to.add(8)) }
        fn load_rows(first: *const i16, second: *const i16) -> Self { Self::widen(Sse41::load_rows(first, second)) }
        fn load_chosen(before: [*const i16; 2], own: [*const i16; 2], choice: &Choice) -> Self {
            Self::widen(Sse41::load_chosen(before, own, choice))
        }
        fn store_rows(self, first: *mut i32, second: *mut i32) {
            _mm_storeu_si128(first.cast(), self.0[0]);
            _mm_storeu_si128(first.add(4).cast(), self.0[1]);
            _mm_storeu_si128(second.cast(), self.0[2]);
            _mm_storeu_si128(second.add(4).cast(), self.0[3]);
        }
        fn store_samples(self, to: *mut i16) {
            _mm_storeu_si128(to.cast(), _mm_packs_epi32(self.0[0], self.0[1]));
            _mm_storeu_si128(to.add(8).cast(), _mm_packs_epi32(self.0[2], self.0[3]));
        }

        fn add(self, other: Self) -> Self { each!(i => _mm_add_epi32(self.0[i], other.0[i])) }
        fn sub(self, other: Self) -> Self { each!(i => _mm_sub_epi32(self.0[i], other.0[i])) }
        fn times(self, factor: Self) -> Self { each!(i => Self::four_times(self.0[i], factor.0[i])) }
        fn scaled(self, whole: Self, part: Self) -> Self { each!(i => Self::four_scaled(self.0[i], whole.0[i], part.0[i])) }
        fn halved(self) -> Self { each!(i => _mm_srai_epi32::<1>(self.0[i])) }

        fn one_later(self, before: Self) -> Self {
            // the four numbers before each register: in the second half of a half they are its own
            let earlier = [before.0[1], self.0[0], before.0[3], self.0[2]];
            each!(i => _mm_alignr_epi8::<12>(self.0[i], earlier[i]))
        }
        fn to_last<const BYTES: i32>(self) -> Self {
            // the other register of the half
            let other = [self.0[1], self.0[0], self.0[3], self.0[2]];
            if BYTES == 2 {
                each!(i => _mm_alignr_epi8::<4>(other[i], self.0[i]))
            } else {
                each!(i => _mm_alignr_epi8::<8>(other[i], self.0[i]))
            }
        }
        fn by_turns(self, other: Self) -> (Self, Self) {
            let ([a, c, e, g], [b, d, f, h]) = (self.0, other.0);
            (
                WideSse41([_mm_unpacklo_epi32(a, b), _mm_unpackhi_epi32(a, b), _mm_unpacklo_epi32(e, f), _mm_unpackhi_epi32(e, f)]),
                WideSse41([_mm_unpacklo_epi32(c, d), _mm_unpackhi_epi32(c, d), _mm_unpacklo_epi32(g, h), _mm_unpackhi_epi32(g, h)]),
            )
        }

        fn peak(self, other: Self) -> Self { each!(i => _mm_max_epi32(self.0[i], _mm_abs_epi32(other.0[i]))) }
        fn largest(self) -> i32 {
            let mut lanes = [0; 4];
            let halves = _mm_max_epi32(_mm_max_epi32(self.0[0], self.0[1]), _mm_max_epi32(self.0[2], self.0[3]));
            _mm_storeu_si128(lanes.as_mut_ptr().cast(), halves);
            lanes.into_iter().fold(0, i32::max)
        }
    }
}
