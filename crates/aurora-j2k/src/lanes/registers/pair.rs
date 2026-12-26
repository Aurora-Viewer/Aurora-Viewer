//! Two registers of 16 bytes as one of 32: a side each.

use super::Register;
use std::ops::{BitAnd, BitOr, BitXor};

#[derive(Clone, Copy)]
#[repr(C)]
pub struct Pair<R>(R, R);

macro_rules! bits {
    ($($trait:ident $name:ident $sign:tt)*) => { $(
        impl<R: Register> $trait for Pair<R> {
            type Output = Self;
            #[inline(always)]
            fn $name(self, other: Self) -> Self {
                Pair(self.0 $sign other.0, self.1 $sign other.1)
            }
        }
    )* };
}
bits! { BitAnd bitand & BitOr bitor | BitXor bitxor ^ }

/// Operations that each side does for itself.
macro_rules! of_two {
    ($($name:ident)*) => { $(
        #[inline(always)]
        fn $name(self, other: Self) -> Self {
            Pair(self.0.$name(other.0), self.1.$name(other.1))
        }
    )* };
}
macro_rules! shifts {
    ($($name:ident)*) => { $(
        #[inline(always)]
        fn $name<const N: i32>(self) -> Self {
            Pair(self.0.$name::<N>(), self.1.$name::<N>())
        }
    )* };
}
/// Those that make a register out of a number.
macro_rules! of_number {
    ($($name:ident $number:ty)*) => { $(
        #[inline(always)]
        unsafe fn $name(number: $number) -> Self {
            // SAFETY: asked of the caller.
            let side = unsafe { R::$name(number) };
            Pair(side, side)
        }
    )* };
}

// SAFETY: 32 bytes, those of two registers of 16.
unsafe impl<R: Register> Register for Pair<R> {
    const BYTES: usize = 32;

    #[inline(always)]
    unsafe fn read(from: *const u8) -> Self {
        // SAFETY: asked of the caller: 32 bytes.
        unsafe { Pair(R::read(from), R::read(from.add(16))) }
    }
    #[inline(always)]
    unsafe fn read_sides(first: *const u8, second: *const u8) -> Self {
        // SAFETY: asked of the caller.
        unsafe { Pair(R::read(first), R::read(second)) }
    }
    of_number! { sides &[u8; 16] words [u32; 4] all_8 u8 all_16 u16 all_32 u32 all_64 u64 }
    #[inline(always)]
    unsafe fn zero() -> Self {
        // SAFETY: asked of the caller.
        unsafe { Pair(R::zero(), R::zero()) }
    }

    #[inline(always)]
    unsafe fn write(self, to: *mut u8) {
        // SAFETY: asked of the caller: 32 bytes.
        unsafe { self.write_sides(to, to.add(16)) }
    }
    #[inline(always)]
    unsafe fn write_sides(self, first: *mut u8, second: *mut u8) {
        // SAFETY: asked of the caller.
        unsafe {
            self.0.write(first);
            self.1.write(second);
        }
    }
    #[inline(always)]
    fn pairs(self) -> [u64; 2] {
        self.0.pairs()
    }
    #[inline(always)]
    unsafe fn words_at(self, from: *const u8) -> [Self; 2] {
        // SAFETY: asked of the caller.
        let ([a, b], [c, d]) = unsafe { (self.0.words_at(from), self.1.words_at(from)) };
        [Pair(a, c), Pair(b, d)]
    }
    #[inline(always)]
    fn hidden(self) -> Self {
        Pair(self.0.hidden(), self.1.hidden())
    }

    #[inline(always)]
    fn is_zero(self) -> bool {
        (self.0 | self.1).is_zero()
    }
    #[inline(always)]
    fn meets(self, other: Self) -> bool {
        !(self & other).is_zero()
    }
    #[inline(always)]
    fn tops_8(self) -> u32 {
        self.0.tops_8() | self.1.tops_8() << 16
    }
    #[inline(always)]
    fn tops_of_lanes(self) -> u32 {
        unreachable!("no lanes in the registers of stripes")
    }
    #[inline(always)]
    fn zeros_32(self) -> u32 {
        self.0.zeros_32() | self.1.zeros_32() << 4
    }
    shifts! { up_32 up_64 down_16 down_32 down_64 down_signed_16 down_signed_32 }
    #[inline(always)]
    fn up_64_by(self, count: u32) -> Self {
        Pair(self.0.up_64_by(count), self.1.up_64_by(count))
    }
    #[inline(always)]
    fn down_64_by(self, count: u32) -> Self {
        Pair(self.0.down_64_by(count), self.1.down_64_by(count))
    }

    of_two! {
        without
        add_8 add_16 add_32 sub_8 sub_16 sub_32 add_capped_8 add_signed_capped_8 mean_8
        mul_16 mul_top_16 mul_fraction_16 mul_32
        max_8 max_16 min_16 min_32
        is_8 is_16 is_32 is_above_8 where_some_8 weigh
        look_up zip_low_8 zip_high_8 zip_low_16 zip_high_16 zip_low_32 zip_high_32 zip_low_64 zip_high_64 first_then_second
        pack_32 pack_16 pack_unsigned_32 pack_unsigned_16
    }
    #[inline(always)]
    fn after_word(self, before: Self) -> Self {
        Pair(self.0.after_word(before.1), self.1.after_word(self.0))
    }
    #[inline(always)]
    fn before_word(self, after: Self) -> Self {
        Pair(self.0.before_word(self.1), self.1.before_word(after.0))
    }
    #[inline(always)]
    fn first_pairs(self, other: Self) -> Self {
        Pair(self.0.zip_low_64(self.1), other.0.zip_low_64(other.1))
    }

    type Own = R::Own;
    #[inline(always)]
    unsafe fn own() -> R::Own {
        // SAFETY: asked of the caller.
        unsafe { R::own() }
    }
    #[inline(always)]
    fn places([a, b, c, d]: [Self; 4], own: &R::Own) -> Self {
        Pair(R::places([a.0, b.0, c.0, d.0], own), R::places([a.1, b.1, c.1, d.1], own))
    }
    #[inline(always)]
    fn raise(self, other: Self, own: &R::Own) -> [Self; 3] {
        let ([a, b, c], [d, e, f]) = (self.0.raise(other.0, own), self.1.raise(other.1, own));
        [Pair(a, d), Pair(b, e), Pair(c, f)]
    }
    #[inline(always)]
    fn raised_by([a, b, c, d]: [Self; 4], own: &R::Own) -> Self {
        Pair(R::raised_by([a.0, b.0, c.0, d.0], own), R::raised_by([a.1, b.1, c.1, d.1], own))
    }
    #[inline(always)]
    fn closed_up(self, first: [u32; 2]) -> [u64; 2] {
        self.0.closed_up(first)
    }
}
