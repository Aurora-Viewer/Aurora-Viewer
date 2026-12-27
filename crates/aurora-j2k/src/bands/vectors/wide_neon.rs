//! Vectors of 32 bits a number for ARM processors, two registers for each half: the numbers of [`Wide`](super::Wide), faster.

use super::wide::MOST;
use super::{Choice, Neon, Vector, operations};
use crate::neon::*;

#[derive(Clone, Copy)]
pub struct WideNeon([int32x4_t; 4]);

/// Makes each of the four registers.
macro_rules! each {
    ($register:ident => $made:expr) => {
        WideNeon([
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
/// Of its functions: the processor has NEON.
impl WideNeon {
    operations! {
        fn widen(from: Neon) -> Self {
            let Neon([a, b]) = from;
            WideNeon([vmovl_s16(vget_low_s16(a)), vmovl_high_s16(a), vmovl_s16(vget_low_s16(b)), vmovl_high_s16(b)])
        }

        // the instruction takes off 31 bits, 16 more than what is wanted: the factor, which has the size of a number of 16 bits, goes up
        // by as many
        fn four_times(numbers: int32x4_t, factor: int32x4_t) -> int32x4_t { vqrdmulhq_s32(numbers, vshlq_n_s32::<16>(factor)) }

        // from `largest` on, a coefficient ends past `MOST` whatever `part` is: a half at least, when `whole` is not 1. Stopped there, it
        // fits once multiplied
        fn four_scaled(numbers: int32x4_t, whole: int32x4_t, part: int32x4_t) -> int32x4_t {
            let largest = vcvtq_s32_f32(vdivq_f32(vdupq_n_f32((2 * MOST) as f32), vcvtq_f32_s32(whole)));
            let largest = vaddq_s32(largest, vdupq_n_s32(2));
            let numbers = vminq_s32(vmaxq_s32(numbers, vnegq_s32(largest)), largest);
            let made = Self::four_times(vmulq_s32(numbers, whole), part);
            vminq_s32(vmaxq_s32(made, vdupq_n_s32(-MOST)), vdupq_n_s32(MOST))
        }
    }
}

impl Vector for WideNeon {
    type Number = i32;

    operations! {
        fn splat(value: i32) -> Self { WideNeon([vdupq_n_s32(value); 4]) }
        fn load(from: *const i32) -> Self { each!(i => cast(vld1q_u8(from.add(4 * i).cast()))) }
        fn store(self, to: *mut i32) { self.store_rows(to, to.add(8)) }
        fn load_rows(first: *const i16, second: *const i16) -> Self { Self::widen(Neon::load_rows(first, second)) }
        fn load_chosen(before: [*const i16; 2], own: [*const i16; 2], choice: &Choice) -> Self {
            Self::widen(Neon::load_chosen(before, own, choice))
        }
        fn store_rows(self, first: *mut i32, second: *mut i32) {
            vst1q_u8(first.cast(), cast(self.0[0]));
            vst1q_u8(first.add(4).cast(), cast(self.0[1]));
            vst1q_u8(second.cast(), cast(self.0[2]));
            vst1q_u8(second.add(4).cast(), cast(self.0[3]));
        }
        fn store_samples(self, to: *mut i16) {
            vst1q_u8(to.cast(), cast(vqmovn_high_s32(vqmovn_s32(self.0[0]), self.0[1])));
            vst1q_u8(to.add(8).cast(), cast(vqmovn_high_s32(vqmovn_s32(self.0[2]), self.0[3])));
        }

        fn add(self, other: Self) -> Self { each!(i => vaddq_s32(self.0[i], other.0[i])) }
        fn sub(self, other: Self) -> Self { each!(i => vsubq_s32(self.0[i], other.0[i])) }
        fn times(self, factor: Self) -> Self { each!(i => Self::four_times(self.0[i], factor.0[i])) }
        fn scaled(self, whole: Self, part: Self) -> Self { each!(i => Self::four_scaled(self.0[i], whole.0[i], part.0[i])) }
        fn halved(self) -> Self { each!(i => vshrq_n_s32::<1>(self.0[i])) }

        fn one_later(self, before: Self) -> Self {
            // the four numbers before each register: in the second half of a half they are its own
            let earlier = [before.0[1], self.0[0], before.0[3], self.0[2]];
            each!(i => vextq_s32::<3>(earlier[i], self.0[i]))
        }
        fn to_last<const BYTES: i32>(self) -> Self {
            // the other register of the half
            let other = [self.0[1], self.0[0], self.0[3], self.0[2]];
            if BYTES == 2 { each!(i => vextq_s32::<1>(self.0[i], other[i])) } else { each!(i => vextq_s32::<2>(self.0[i], other[i])) }
        }
        fn by_turns(self, other: Self) -> (Self, Self) {
            let ([a, c, e, g], [b, d, f, h]) = (self.0, other.0);
            (
                WideNeon([vzip1q_s32(a, b), vzip2q_s32(a, b), vzip1q_s32(e, f), vzip2q_s32(e, f)]),
                WideNeon([vzip1q_s32(c, d), vzip2q_s32(c, d), vzip1q_s32(g, h), vzip2q_s32(g, h)]),
            )
        }

        fn peak(self, other: Self) -> Self { each!(i => vmaxq_s32(self.0[i], vabsq_s32(other.0[i]))) }
        fn largest(self) -> i32 {
            vmaxvq_s32(vmaxq_s32(vmaxq_s32(self.0[0], self.0[1]), vmaxq_s32(self.0[2], self.0[3])))
        }
    }
}
