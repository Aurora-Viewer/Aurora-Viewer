//! Vectors of 32 bits a number in plain Rust, for the few tiles where 16 bits do not do: right whatever the file says.

use super::portable::{chosen, rows, turn};
use super::{Choice, Vector};
use std::array::from_fn;

/// Where the coefficients stop: above any number of a picture, and low enough for the sums of a level to stay within 32 bits.
pub const MOST: i32 = 1 << 20;

#[derive(Clone, Copy)]
pub struct Wide([i32; 16]);

impl Wide {
    #[inline(always)]
    fn each(self, other: Self, operation: impl Fn(i32, i32) -> i32) -> Self {
        Wide(from_fn(|i| operation(self.0[i], other.0[i])))
    }
}

impl Vector for Wide {
    type Number = i32;

    #[inline(always)]
    unsafe fn splat(value: i32) -> Self {
        Wide([value; 16])
    }

    #[inline(always)]
    unsafe fn load(from: *const i32) -> Self {
        // SAFETY: the caller's word.
        Wide(unsafe { from.cast::<[i32; 16]>().read_unaligned() })
    }

    #[inline(always)]
    unsafe fn store(self, to: *mut i32) {
        // SAFETY: the caller's word.
        unsafe { to.cast::<[i32; 16]>().write_unaligned(self.0) }
    }

    #[inline(always)]
    unsafe fn load_rows(first: *const i16, second: *const i16) -> Self {
        // SAFETY: the caller's word.
        Wide(unsafe { rows(first, second) }.map(i32::from))
    }

    #[inline(always)]
    unsafe fn load_chosen(before: [*const i16; 2], own: [*const i16; 2], choice: &Choice) -> Self {
        // SAFETY: the caller's word.
        Wide(unsafe { chosen(before, own, choice) }.map(i32::from))
    }

    #[inline(always)]
    unsafe fn store_rows(self, first: *mut i32, second: *mut i32) {
        // SAFETY: the caller's word.
        unsafe {
            first.cast::<[i32; 8]>().write_unaligned(from_fn(|i| self.0[i]));
            second.cast::<[i32; 8]>().write_unaligned(from_fn(|i| self.0[i + 8]));
        }
    }

    #[inline(always)]
    unsafe fn store_samples(self, to: *mut i16) {
        let samples = self.0.map(|a| a.clamp(i16::MIN.into(), i16::MAX.into()) as i16);
        // SAFETY: the caller's word.
        unsafe { to.cast::<[i16; 16]>().write_unaligned(samples) }
    }

    #[inline(always)]
    unsafe fn add(self, other: Self) -> Self {
        self.each(other, |a, b| a + b)
    }

    #[inline(always)]
    unsafe fn sub(self, other: Self) -> Self {
        self.each(other, |a, b| a - b)
    }

    #[inline(always)]
    unsafe fn times(self, factor: Self) -> Self {
        self.each(factor, |a, factor| ((i64::from(a) * i64::from(factor) + 0x4000) >> 15) as i32)
    }

    #[inline(always)]
    unsafe fn scaled(self, whole: Self, part: Self) -> Self {
        // the whole number is below 2^31, a coefficient and the factor below 2^15
        Wide(from_fn(|i| {
            let product = i64::from(self.0[i]) * i64::from(whole.0[i]) * i64::from(part.0[i]);
            ((product + 0x4000) >> 15).clamp((-MOST).into(), MOST.into()) as i32
        }))
    }

    #[inline(always)]
    unsafe fn halved(self) -> Self {
        Wide(self.0.map(|a| a >> 1))
    }

    #[inline(always)]
    unsafe fn one_later(self, before: Self) -> Self {
        Wide(from_fn(|i| if i % 8 == 0 { before.0[i + 7] } else { self.0[i - 1] }))
    }

    #[inline(always)]
    unsafe fn to_last<const BYTES: i32>(self) -> Self {
        Wide(from_fn(|i| self.0[(i & 8) | ((i + BYTES as usize / 2) & 7)]))
    }

    #[inline(always)]
    unsafe fn by_turns(self, other: Self) -> (Self, Self) {
        let both = [self.0, other.0];
        let made = |result| {
            from_fn(|i| {
                let (vector, place) = turn(i, result);
                both[vector][place]
            })
        };
        (Wide(made(0)), Wide(made(4)))
    }

    #[inline(always)]
    unsafe fn peak(self, other: Self) -> Self {
        self.each(other, |a, b| a.max(b.abs()))
    }

    #[inline(always)]
    unsafe fn largest(self) -> i32 {
        self.0.iter().fold(0, |most, &a| most.max(a))
    }
}
