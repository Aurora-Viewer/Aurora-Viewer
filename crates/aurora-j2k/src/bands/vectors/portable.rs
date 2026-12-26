//! Vectors in plain Rust, one number after the other: the definition of what the others do, and what a processor without SSE4.1 runs.

use super::{Choice, Pixels, Vector};
use std::array::from_fn;

#[derive(Clone, Copy)]
#[repr(align(32))]
pub struct Portable([i16; 16]);

impl Portable {
    #[inline(always)]
    fn each(self, other: Self, operation: impl Fn(i16, i16) -> i16) -> Self {
        Portable(from_fn(|i| operation(self.0[i], other.0[i])))
    }
}

/// Eight numbers of a row, then eight of another.
///
/// # Safety
/// Eight numbers at each pointer.
#[inline(always)]
pub unsafe fn rows(first: *const i16, second: *const i16) -> [i16; 16] {
    // SAFETY: the caller's word.
    let rows = unsafe { [first, second].map(|row| row.cast::<[i16; 8]>().read_unaligned()) };
    from_fn(|i| rows[i / 8][i % 8])
}

/// See [`Vector::load_chosen`].
///
/// # Safety
/// Eight numbers at each pointer.
#[inline(always)]
pub unsafe fn chosen(before: [*const i16; 2], own: [*const i16; 2], choice: &Choice) -> [i16; 16] {
    // SAFETY: the caller's word.
    let from = unsafe { [rows(before[0], before[1]), rows(own[0], own[1])] };
    from_fn(|i| {
        let half = i & 8;
        // both bytes of a number come from the same one
        let place = choice.map(|bytes| usize::from(bytes[2 * (i % 8)]) / 2);
        (0..2)
            .find(|&side| place[side] < 8)
            .map_or(0, |side| from[side][half | place[side]])
    })
}

/// Which number of which vector comes in place `i` of [`Vector::by_turns`], for the first result (0) or the second (4).
#[inline(always)]
pub fn turn(i: usize, result: usize) -> (usize, usize) {
    (i & 1, (i & 8) + result + (i & 7) / 2)
}

impl Vector for Portable {
    type Number = i16;

    #[inline(always)]
    unsafe fn splat(value: i32) -> Self {
        Portable([value as i16; 16])
    }

    #[inline(always)]
    unsafe fn load(from: *const i16) -> Self {
        // SAFETY: the caller's word.
        Portable(unsafe { from.cast::<[i16; 16]>().read_unaligned() })
    }

    #[inline(always)]
    unsafe fn store(self, to: *mut i16) {
        // SAFETY: the caller's word.
        unsafe { to.cast::<[i16; 16]>().write_unaligned(self.0) }
    }

    #[inline(always)]
    unsafe fn load_rows(first: *const i16, second: *const i16) -> Self {
        // SAFETY: the caller's word.
        Portable(unsafe { rows(first, second) })
    }

    #[inline(always)]
    unsafe fn load_chosen(before: [*const i16; 2], own: [*const i16; 2], choice: &Choice) -> Self {
        // SAFETY: the caller's word.
        Portable(unsafe { chosen(before, own, choice) })
    }

    #[inline(always)]
    unsafe fn store_rows(self, first: *mut i16, second: *mut i16) {
        // SAFETY: the caller's word.
        unsafe {
            first.cast::<[i16; 8]>().write_unaligned(from_fn(|i| self.0[i]));
            second.cast::<[i16; 8]>().write_unaligned(from_fn(|i| self.0[i + 8]));
        }
    }

    #[inline(always)]
    unsafe fn store_samples(self, to: *mut i16) {
        // SAFETY: the caller's word.
        unsafe { self.store(to) }
    }

    #[inline(always)]
    unsafe fn add(self, other: Self) -> Self {
        self.each(other, i16::wrapping_add)
    }

    #[inline(always)]
    unsafe fn sub(self, other: Self) -> Self {
        self.each(other, i16::wrapping_sub)
    }

    #[inline(always)]
    unsafe fn saturating_add(self, other: Self) -> Self {
        self.each(other, i16::saturating_add)
    }

    #[inline(always)]
    unsafe fn saturating_sub(self, other: Self) -> Self {
        self.each(other, i16::saturating_sub)
    }

    #[inline(always)]
    unsafe fn times(self, factor: Self) -> Self {
        self.each(factor, |a, factor| ((i32::from(a) * i32::from(factor) + 0x4000) >> 15) as i16)
    }

    #[inline(always)]
    unsafe fn scaled(self, whole: Self, part: Self) -> Self {
        // SAFETY: nothing to ask of the processor.
        unsafe { self.each(whole, i16::wrapping_mul).times(part) }
    }

    #[inline(always)]
    unsafe fn halved(self) -> Self {
        Portable(self.0.map(|a| a >> 1))
    }

    #[inline(always)]
    unsafe fn one_later(self, before: Self) -> Self {
        Portable(from_fn(|i| if i % 8 == 0 { before.0[i + 7] } else { self.0[i - 1] }))
    }

    #[inline(always)]
    unsafe fn to_last<const BYTES: i32>(self) -> Self {
        Portable(from_fn(|i| self.0[(i & 8) | ((i + BYTES as usize / 2) & 7)]))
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
        (Portable(made(0)), Portable(made(4)))
    }

    #[inline(always)]
    unsafe fn peak(self, other: Self) -> Self {
        // (-32768 has no positive one: the numbers are taken as unsigned ones)
        self.each(other, |a, b| (a as u16).max(b.unsigned_abs()) as i16)
    }

    #[inline(always)]
    unsafe fn largest(self) -> i32 {
        self.0.iter().fold(0, |most, &a| most.max(i32::from(a as u16)))
    }
}

impl Pixels for Portable {
    type Bytes = [u8; 32];

    #[inline(always)]
    unsafe fn to_bytes(self, other: Self) -> [u8; 32] {
        let both = [self.0, other.0];
        from_fn(|i| both[i / 8 % 2][i / 16 * 8 + i % 8].clamp(0, 255) as u8)
    }

    #[inline(always)]
    unsafe fn opaque() -> [u8; 32] {
        [255; 32]
    }

    #[inline(always)]
    unsafe fn store_pixels(channels: [[u8; 32]; 4], first: *mut u8, second: *mut u8) {
        for x in 0..16 {
            let i = x / 8 * 16 + x % 8;
            // SAFETY: the caller's word: 64 bytes in each row.
            unsafe {
                first.add(4 * x).cast::<[u8; 4]>().write(channels.map(|bytes| bytes[i]));
                second.add(4 * x).cast::<[u8; 4]>().write(channels.map(|bytes| bytes[i + 8]));
            }
        }
    }

    #[inline(always)]
    unsafe fn nothing_counted() -> [[u8; 32]; 3] {
        [[0; 32], [0; 32], [255; 32]]
    }

    #[inline(always)]
    unsafe fn count(alpha: [u8; 32], counts: [[u8; 32]; 3]) -> [[u8; 32]; 3] {
        [
            from_fn(|i| counts[0][i] + u8::from(alpha[i] < 250)),
            from_fn(|i| counts[1][i] + u8::from((13..243).contains(&alpha[i]))),
            from_fn(|i| counts[2][i].min(alpha[i])),
        ]
    }

    #[inline(always)]
    unsafe fn total(counts: [[u8; 32]; 3]) -> ([usize; 2], u8) {
        let sum = |lanes: [u8; 32]| lanes.iter().map(|&count| usize::from(count)).sum();
        (
            [sum(counts[0]), sum(counts[1])],
            counts[2].iter().fold(255, |least, &alpha| least.min(alpha)),
        )
    }

    #[inline(always)]
    unsafe fn halve(first: *const u8, second: *const u8, to: *mut u8) {
        // SAFETY: the caller's word: sixteen pixels in each row, room for eight.
        unsafe {
            let rows = [first, second].map(|row| row.cast::<[u8; 64]>().read());
            let mean = |i: usize| {
                let left = i / 4 * 8 + i % 4;
                let sum: u16 = rows.iter().map(|row| u16::from(row[left]) + u16::from(row[left + 4])).sum();
                ((sum + 2) >> 2) as u8
            };
            to.cast::<[u8; 32]>().write(from_fn(mean));
        }
    }
}
