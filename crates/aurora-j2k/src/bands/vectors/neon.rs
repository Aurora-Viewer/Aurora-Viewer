//! Vectors for ARM processors of 64 bits, with NEON: a register for each half.

use super::{Choice, Pixels, Vector, operations};
use crate::neon::*;

#[derive(Clone, Copy)]
pub struct Neon(pub [int16x8_t; 2]);

/// Makes each of the two registers.
macro_rules! each {
    ($half:ident => $made:expr) => {
        [
            {
                let $half = 0;
                $made
            },
            {
                let $half = 1;
                $made
            },
        ]
    };
}

impl Vector for Neon {
    type Number = i16;

    operations! {
        fn splat(value: i32) -> Self { Neon([vdupq_n_s16(value as i16); 2]) }
        fn load(from: *const i16) -> Self { Self::load_rows(from, from.add(8)) }
        fn store(self, to: *mut i16) { self.store_rows(to, to.add(8)) }
        fn load_rows(first: *const i16, second: *const i16) -> Self {
            Neon([cast(vld1q_u8(first.cast())), cast(vld1q_u8(second.cast()))])
        }
        fn load_chosen(before: [*const i16; 2], own: [*const i16; 2], choice: &Choice) -> Self {
            // (128 is past the sixteen bytes: a zero)
            let (of_before, of_own) = (vld1q_u8(choice[0].as_ptr()), vld1q_u8(choice[1].as_ptr()));
            Neon(each!(half => cast(vorrq_u8(
                vqtbl1q_u8(vld1q_u8(before[half].cast()), of_before),
                vqtbl1q_u8(vld1q_u8(own[half].cast()), of_own),
            ))))
        }
        fn store_rows(self, first: *mut i16, second: *mut i16) {
            vst1q_u8(first.cast(), cast(self.0[0]));
            vst1q_u8(second.cast(), cast(self.0[1]));
        }
        fn store_samples(self, to: *mut i16) { self.store(to) }

        fn add(self, other: Self) -> Self { Neon(each!(i => vaddq_s16(self.0[i], other.0[i]))) }
        fn sub(self, other: Self) -> Self { Neon(each!(i => vsubq_s16(self.0[i], other.0[i]))) }
        fn saturating_add(self, other: Self) -> Self { Neon(each!(i => vqaddq_s16(self.0[i], other.0[i]))) }
        fn saturating_sub(self, other: Self) -> Self { Neon(each!(i => vqsubq_s16(self.0[i], other.0[i]))) }
        fn times(self, factor: Self) -> Self { Neon(each!(i => vqrdmulhq_s16(self.0[i], factor.0[i]))) }
        fn scaled(self, whole: Self, part: Self) -> Self { Neon(each!(i => vmulq_s16(self.0[i], whole.0[i]))).times(part) }
        fn halved(self) -> Self { Neon(each!(i => vshrq_n_s16::<1>(self.0[i]))) }

        fn one_later(self, before: Self) -> Self { Neon(each!(i => vextq_s16::<7>(before.0[i], self.0[i]))) }
        fn to_last<const BYTES: i32>(self) -> Self { Neon(each!(i => cast(vextq_u8::<BYTES>(cast(self.0[i]), cast(self.0[i]))))) }
        fn by_turns(self, other: Self) -> (Self, Self) {
            (Neon(each!(i => vzip1q_s16(self.0[i], other.0[i]))), Neon(each!(i => vzip2q_s16(self.0[i], other.0[i]))))
        }

        fn peak(self, other: Self) -> Self { Neon(each!(i => cast(vmaxq_u16(cast(self.0[i]), cast(vabsq_s16(other.0[i])))))) }
        fn largest(self) -> i32 { vmaxvq_u16(vmaxq_u16(cast(self.0[0]), cast(self.0[1]))).into() }
    }
}

impl Pixels for Neon {
    type Bytes = [uint8x16_t; 2];

    operations! {
        fn to_bytes(self, other: Self) -> [uint8x16_t; 2] { each!(i => vqmovun_high_s16(vqmovun_s16(self.0[i]), other.0[i])) }
        fn opaque() -> [uint8x16_t; 2] { [vdupq_n_u8(255); 2] }
        fn store_pixels(channels: [[uint8x16_t; 2]; 4], first: *mut u8, second: *mut u8) {
            let [[a, b], [c, d], [e, f], [g, h]] = channels;
            // the first eight bytes of both halves are the first row of a channel, the last eight its second one
            macro_rules! row {
                ($zip:ident) => {
                    uint8x16x4_t(
                        cast($zip(cast(a), cast(b))),
                        cast($zip(cast(c), cast(d))),
                        cast($zip(cast(e), cast(f))),
                        cast($zip(cast(g), cast(h))),
                    )
                };
            }
            vst4q_u8(first, row!(vzip1q_u64));
            vst4q_u8(second, row!(vzip2q_u64));
        }

        fn nothing_counted() -> [[uint8x16_t; 2]; 3] { [[vdupq_n_u8(0); 2], [vdupq_n_u8(0); 2], [vdupq_n_u8(255); 2]] }
        fn count(alpha: [uint8x16_t; 2], counts: [[uint8x16_t; 2]; 3]) -> [[uint8x16_t; 2]; 3] {
            // (what is true is -1; and 13 to 242 are 0 to 229 once 13 is taken off)
            [
                each!(i => vsubq_u8(counts[0][i], vcltq_u8(alpha[i], vdupq_n_u8(250)))),
                each!(i => vsubq_u8(counts[1][i], vcltq_u8(vsubq_u8(alpha[i], vdupq_n_u8(13)), vdupq_n_u8(230)))),
                each!(i => vminq_u8(counts[2][i], alpha[i])),
            ]
        }
        fn total(counts: [[uint8x16_t; 2]; 3]) -> ([usize; 2], u8) {
            let [clear, partial, least] = counts;
            (
                [clear, partial].map(|[a, b]| usize::from(vaddlvq_u8(a)) + usize::from(vaddlvq_u8(b))),
                vminvq_u8(vminq_u8(least[0], least[1])),
            )
        }

        fn halve(first: *const u8, second: *const u8, to: *mut u8) {
            for half in 0..2 {
                // Four pixels: a colour of the first two in the first register, in 16 bits
                let mut sums = [vdupq_n_u16(0); 2];
                for row in [first, second] {
                    let row = row.add(32 * half);
                    let (a, b) = (cast(vld1q_u8(row)), cast(vld1q_u8(row.add(16))));
                    let (left, right) = (cast(vuzp1q_u32(a, b)), cast(vuzp2q_u32(a, b)));
                    sums[0] = vaddq_u16(sums[0], vaddl_u8(vget_low_u8(left), vget_low_u8(right)));
                    sums[1] = vaddq_u16(sums[1], vaddl_high_u8(left, right));
                }
                vst1q_u8(to.add(16 * half), vrshrn_high_n_u16::<2>(vrshrn_n_u16::<2>(sums[0]), sums[1]));
            }
        }
    }
}
