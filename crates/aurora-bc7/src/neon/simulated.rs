//! What each instruction of NEON does, in plain Rust and under its own name. On an ARM processor, a test holds each of them to the real
//! one: what the code for ARM gives in the tests of any processor is then what it gives there.
#![allow(dead_code, reason = "each crate has its own use of them")]
#![allow(non_camel_case_types, reason = "the names of the processor")]

use std::array::from_fn;
use std::ops::Index;

/// So many numbers of a type.
trait Register: Copy {
    type Number: Copy;
    fn of(number: impl Fn(usize) -> Self::Number) -> Self;
}
/// A register whose number at each place is what `number` says of it.
#[inline(always)]
fn each<R: Register>(number: impl Fn(usize) -> R::Number) -> R {
    R::of(number)
}

macro_rules! registers {
    ($($align:literal: $($register:ident [$number:ty; $count:literal])*;)*) => { $( $(
        #[derive(Clone, Copy, Debug)]
        #[repr(C, align($align))]
        pub struct $register([$number; $count]);

        impl Index<usize> for $register {
            type Output = $number;
            #[inline(always)]
            fn index(&self, place: usize) -> &$number {
                &self.0[place]
            }
        }
        impl Register for $register {
            type Number = $number;
            #[inline(always)]
            fn of(number: impl Fn(usize) -> $number) -> Self {
                $register(from_fn(number))
            }
        }
    )* )* };
}
registers! {
    16: uint8x16_t [u8; 16] uint16x8_t [u16; 8] uint32x4_t [u32; 4] uint64x2_t [u64; 2]
        int8x16_t [i8; 16] int16x8_t [i16; 8] int32x4_t [i32; 4] int64x2_t [i64; 2] float32x4_t [f32; 4];
    8: uint8x8_t [u8; 8] uint16x4_t [u16; 4] int8x8_t [i8; 8] int16x4_t [i16; 4];
}
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct uint8x16x2_t(pub uint8x16_t, pub uint8x16_t);
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct uint8x16x3_t(pub uint8x16_t, pub uint8x16_t, pub uint8x16_t);
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct uint8x16x4_t(pub uint8x16_t, pub uint8x16_t, pub uint8x16_t, pub uint8x16_t);

/// The byte at a place in some registers, one after the other, or zero past the last one.
#[inline(always)]
fn looked_up<const N: usize>(registers: [uint8x16_t; N], place: u8) -> u8 {
    let place = usize::from(place);
    if place < 16 * N { registers[place / 16][place % 16] } else { 0 }
}

/// The instructions between registers, one a line. A constant that an instruction has in it comes with the least it may be and the most,
/// then those that the test tries.
macro_rules! instructions {
    ($(
        $name:ident $(<$constant:ident of $least:literal $most:literal: $($tried:literal)*>)?
        ($($argument:ident: $type:ty),*) -> $result:ty { $($made:tt)* }
    )*) => {
        $(
            /// # Safety
            /// Nothing is asked for: it is the real one that asks for its processor.
            #[inline(always)]
            pub unsafe fn $name $(<const $constant: i32>)? ($($argument: $type),*) -> $result {
                $( const { assert!($least <= $constant && $constant <= $most) } )?
                $($made)*
            }
        )*

        #[cfg(target_arch = "aarch64")]
        #[test]
        fn each_instruction_does_what_the_real_one_does() {
            let mut numbers = real::Numbers(1);
            $( real::held!(numbers: $name $([$($tried)*])? ($($argument: $type),*) -> $result); )*
        }
    };
}

instructions! {
    // one number for all, one number out
    vdupq_n_u8(a: u8) -> uint8x16_t { each(|_| a) }
    vdupq_n_u16(a: u16) -> uint16x8_t { each(|_| a) }
    vdupq_n_u32(a: u32) -> uint32x4_t { each(|_| a) }
    vdupq_n_u64(a: u64) -> uint64x2_t { each(|_| a) }
    vdupq_n_s16(a: i16) -> int16x8_t { each(|_| a) }
    vdupq_n_s32(a: i32) -> int32x4_t { each(|_| a) }
    vdupq_n_s64(a: i64) -> int64x2_t { each(|_| a) }
    vdupq_n_f32(a: f32) -> float32x4_t { each(|_| a) }
    vgetq_lane_u64<N of 0 1: 0 1>(a: uint64x2_t) -> u64 { a[N as usize] }
    vmaxvq_u8(a: uint8x16_t) -> u8 { a.0.into_iter().fold(u8::MIN, u8::max) }
    vmaxvq_u16(a: uint16x8_t) -> u16 { a.0.into_iter().fold(u16::MIN, u16::max) }
    vmaxvq_u32(a: uint32x4_t) -> u32 { a.0.into_iter().fold(u32::MIN, u32::max) }
    vmaxvq_s32(a: int32x4_t) -> i32 { a.0.into_iter().fold(i32::MIN, i32::max) }
    vminvq_u8(a: uint8x16_t) -> u8 { a.0.into_iter().fold(u8::MAX, u8::min) }
    vminvq_u16(a: uint16x8_t) -> u16 { a.0.into_iter().fold(u16::MAX, u16::min) }
    vaddvq_u8(a: uint8x16_t) -> u8 { a.0.into_iter().fold(0, u8::wrapping_add) }
    vaddvq_u16(a: uint16x8_t) -> u16 { a.0.into_iter().fold(0, u16::wrapping_add) }
    vaddvq_u32(a: uint32x4_t) -> u32 { a.0.into_iter().fold(0, u32::wrapping_add) }
    vaddlvq_u8(a: uint8x16_t) -> u16 { a.0.into_iter().map(u16::from).sum() }

    // bits
    vandq_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| a[i] & b[i]) }
    vandq_u16(a: uint16x8_t, b: uint16x8_t) -> uint16x8_t { each(|i| a[i] & b[i]) }
    vandq_u32(a: uint32x4_t, b: uint32x4_t) -> uint32x4_t { each(|i| a[i] & b[i]) }
    vorrq_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| a[i] | b[i]) }
    veorq_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| a[i] ^ b[i]) }
    vbicq_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| a[i] & !b[i]) }
    vbslq_u8(a: uint8x16_t, b: uint8x16_t, c: uint8x16_t) -> uint8x16_t { each(|i| a[i] & b[i] | !a[i] & c[i]) }
    vtstq_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| if a[i] & b[i] != 0 { !0 } else { 0 }) }
    vtstq_u16(a: uint16x8_t, b: uint16x8_t) -> uint16x8_t { each(|i| if a[i] & b[i] != 0 { !0 } else { 0 }) }
    vcnt_u8(a: uint8x8_t) -> uint8x8_t { each(|i| a[i].count_ones() as u8) }
    vcntq_u8(a: uint8x16_t) -> uint8x16_t { each(|i| a[i].count_ones() as u8) }
    vcreate_u8(a: u64) -> uint8x8_t { each(|i| a.to_le_bytes()[i]) }
    vclzq_u8(a: uint8x16_t) -> uint8x16_t { each(|i| a[i].leading_zeros() as u8) }
    vclzq_u16(a: uint16x8_t) -> uint16x8_t { each(|i| a[i].leading_zeros() as u16) }
    vclzq_u32(a: uint32x4_t) -> uint32x4_t { each(|i| a[i].leading_zeros()) }
    vclsq_s32(a: int32x4_t) -> int32x4_t { each(|i| (a[i] ^ a[i] >> 31).leading_zeros() as i32 - 1) }

    // shifts, by a constant or by a signed byte at the bottom of each number: down when it is negative
    vshlq_n_u8<N of 0 7: 0 1 4 7>(a: uint8x16_t) -> uint8x16_t { each(|i| a[i] << N) }
    vshlq_n_s16<N of 0 15: 0 1 8 15>(a: int16x8_t) -> int16x8_t { each(|i| a[i] << N) }
    vshlq_n_s32<N of 0 31: 0 1 16 31>(a: int32x4_t) -> int32x4_t { each(|i| a[i] << N) }
    vshlq_n_u32<N of 0 31: 0 1 28 31>(a: uint32x4_t) -> uint32x4_t { each(|i| a[i] << N) }
    vshlq_n_u64<N of 0 63: 0 1 32 63>(a: uint64x2_t) -> uint64x2_t { each(|i| a[i] << N) }
    vshrq_n_s8<N of 1 8: 1 7 8>(a: int8x16_t) -> int8x16_t { each(|i| a[i] >> N.min(7)) }
    vshrq_n_s16<N of 1 16: 1 8 15 16>(a: int16x8_t) -> int16x8_t { each(|i| a[i] >> N.min(15)) }
    vshrq_n_s32<N of 1 32: 1 16 31 32>(a: int32x4_t) -> int32x4_t { each(|i| a[i] >> N.min(31)) }
    vshrq_n_u8<N of 1 8: 1 4 7 8>(a: uint8x16_t) -> uint8x16_t { each(|i| a[i].checked_shr(N as u32).unwrap_or(0)) }
    vshrq_n_u16<N of 1 16: 1 8 15 16>(a: uint16x8_t) -> uint16x8_t { each(|i| a[i].checked_shr(N as u32).unwrap_or(0)) }
    vshrq_n_u32<N of 1 32: 1 16 31 32>(a: uint32x4_t) -> uint32x4_t { each(|i| a[i].checked_shr(N as u32).unwrap_or(0)) }
    vshrq_n_u64<N of 1 64: 1 32 63 64>(a: uint64x2_t) -> uint64x2_t { each(|i| a[i].checked_shr(N as u32).unwrap_or(0)) }
    vsriq_n_u8<N of 1 8: 1 4 8>(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t {
        each(|i| b[i].checked_shr(N as u32).unwrap_or(0) | a[i] & !(0xFF >> N) as u8)
    }
    vsliq_n_u16<N of 0 15: 0 1 2 15>(a: uint16x8_t, b: uint16x8_t) -> uint16x8_t { each(|i| b[i] << N | a[i] & ((1 << N) - 1)) }
    vshll_n_u16<N of 0 15: 0 1 15>(a: uint16x4_t) -> uint32x4_t { each(|i| u32::from(a[i]) << N) }
    vshll_high_n_u16<N of 0 15: 0 1 15>(a: uint16x8_t) -> uint32x4_t { each(|i| u32::from(a[4 + i]) << N) }
    vshlq_u16(a: uint16x8_t, b: int16x8_t) -> uint16x8_t {
        each(|i| {
            let (by, up) = ((b[i] as i8).unsigned_abs().into(), b[i] as i8 > 0);
            if up { a[i].checked_shl(by) } else { a[i].checked_shr(by) }.unwrap_or(0)
        })
    }
    vshlq_u32(a: uint32x4_t, b: int32x4_t) -> uint32x4_t {
        each(|i| {
            let (by, up) = ((b[i] as i8).unsigned_abs().into(), b[i] as i8 > 0);
            if up { a[i].checked_shl(by) } else { a[i].checked_shr(by) }.unwrap_or(0)
        })
    }
    vshlq_u64(a: uint64x2_t, b: int64x2_t) -> uint64x2_t {
        each(|i| {
            let (by, up) = ((b[i] as i8).unsigned_abs().into(), b[i] as i8 > 0);
            if up { a[i].checked_shl(by) } else { a[i].checked_shr(by) }.unwrap_or(0)
        })
    }

    // sums, and those that stop at the ends of the type
    vaddq_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| a[i].wrapping_add(b[i])) }
    vaddq_u16(a: uint16x8_t, b: uint16x8_t) -> uint16x8_t { each(|i| a[i].wrapping_add(b[i])) }
    vaddq_u32(a: uint32x4_t, b: uint32x4_t) -> uint32x4_t { each(|i| a[i].wrapping_add(b[i])) }
    vaddq_s16(a: int16x8_t, b: int16x8_t) -> int16x8_t { each(|i| a[i].wrapping_add(b[i])) }
    vaddq_s32(a: int32x4_t, b: int32x4_t) -> int32x4_t { each(|i| a[i].wrapping_add(b[i])) }
    vsubq_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| a[i].wrapping_sub(b[i])) }
    vsubq_u16(a: uint16x8_t, b: uint16x8_t) -> uint16x8_t { each(|i| a[i].wrapping_sub(b[i])) }
    vsubq_u32(a: uint32x4_t, b: uint32x4_t) -> uint32x4_t { each(|i| a[i].wrapping_sub(b[i])) }
    vsubq_s16(a: int16x8_t, b: int16x8_t) -> int16x8_t { each(|i| a[i].wrapping_sub(b[i])) }
    vsubq_s32(a: int32x4_t, b: int32x4_t) -> int32x4_t { each(|i| a[i].wrapping_sub(b[i])) }
    vqaddq_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| a[i].saturating_add(b[i])) }
    vqaddq_s8(a: int8x16_t, b: int8x16_t) -> int8x16_t { each(|i| a[i].saturating_add(b[i])) }
    vqaddq_s16(a: int16x8_t, b: int16x8_t) -> int16x8_t { each(|i| a[i].saturating_add(b[i])) }
    vqsubq_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| a[i].saturating_sub(b[i])) }
    vqsubq_s16(a: int16x8_t, b: int16x8_t) -> int16x8_t { each(|i| a[i].saturating_sub(b[i])) }
    vqsubq_u16(a: uint16x8_t, b: uint16x8_t) -> uint16x8_t { each(|i| a[i].saturating_sub(b[i])) }
    vrhaddq_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| (u16::from(a[i]) + u16::from(b[i])).div_ceil(2) as u8) }
    vrhaddq_u16(a: uint16x8_t, b: uint16x8_t) -> uint16x8_t { each(|i| (u32::from(a[i]) + u32::from(b[i])).div_ceil(2) as u16) }
    vaddl_u8(a: uint8x8_t, b: uint8x8_t) -> uint16x8_t { each(|i| u16::from(a[i]) + u16::from(b[i])) }
    vaddl_high_u8(a: uint8x16_t, b: uint8x16_t) -> uint16x8_t { each(|i| u16::from(a[8 + i]) + u16::from(b[8 + i])) }
    vpaddlq_u8(a: uint8x16_t) -> uint16x8_t { each(|i| u16::from(a[2 * i]) + u16::from(a[2 * i + 1])) }
    vpaddlq_u16(a: uint16x8_t) -> uint32x4_t { each(|i| u32::from(a[2 * i]) + u32::from(a[2 * i + 1])) }
    vpaddlq_u32(a: uint32x4_t) -> uint64x2_t { each(|i| u64::from(a[2 * i]) + u64::from(a[2 * i + 1])) }
    vpaddq_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t {
        each(|i| [a, b][i / 8][2 * (i % 8)].wrapping_add([a, b][i / 8][2 * (i % 8) + 1]))
    }
    vpaddq_u16(a: uint16x8_t, b: uint16x8_t) -> uint16x8_t {
        each(|i| [a, b][i / 4][2 * (i % 4)].wrapping_add([a, b][i / 4][2 * (i % 4) + 1]))
    }
    vpaddq_u64(a: uint64x2_t, b: uint64x2_t) -> uint64x2_t { each(|i| [a, b][i][0].wrapping_add([a, b][i][1])) }
    vpaddq_s32(a: int32x4_t, b: int32x4_t) -> int32x4_t {
        each(|i| [a, b][i / 2][2 * (i % 2)].wrapping_add([a, b][i / 2][2 * (i % 2) + 1]))
    }
    vabsq_s16(a: int16x8_t) -> int16x8_t { each(|i| a[i].wrapping_abs()) }
    vabsq_s32(a: int32x4_t) -> int32x4_t { each(|i| a[i].wrapping_abs()) }
    vnegq_s8(a: int8x16_t) -> int8x16_t { each(|i| a[i].wrapping_neg()) }
    vnegq_s32(a: int32x4_t) -> int32x4_t { each(|i| a[i].wrapping_neg()) }

    // products: the low part, both, or the top one of twice the product, to the nearest
    vmulq_u16(a: uint16x8_t, b: uint16x8_t) -> uint16x8_t { each(|i| a[i].wrapping_mul(b[i])) }
    vmulq_u32(a: uint32x4_t, b: uint32x4_t) -> uint32x4_t { each(|i| a[i].wrapping_mul(b[i])) }
    vmulq_s16(a: int16x8_t, b: int16x8_t) -> int16x8_t { each(|i| a[i].wrapping_mul(b[i])) }
    vmulq_s32(a: int32x4_t, b: int32x4_t) -> int32x4_t { each(|i| a[i].wrapping_mul(b[i])) }
    vmlaq_u16(a: uint16x8_t, b: uint16x8_t, c: uint16x8_t) -> uint16x8_t { each(|i| a[i].wrapping_add(b[i].wrapping_mul(c[i]))) }
    vmlsq_u16(a: uint16x8_t, b: uint16x8_t, c: uint16x8_t) -> uint16x8_t { each(|i| a[i].wrapping_sub(b[i].wrapping_mul(c[i]))) }
    vmlsq_u32(a: uint32x4_t, b: uint32x4_t, c: uint32x4_t) -> uint32x4_t { each(|i| a[i].wrapping_sub(b[i].wrapping_mul(c[i]))) }
    vmlsl_high_u32(a: uint64x2_t, b: uint32x4_t, c: uint32x4_t) -> uint64x2_t {
        each(|i| a[i].wrapping_sub(u64::from(b[2 + i]) * u64::from(c[2 + i])))
    }
    vmull_u16(a: uint16x4_t, b: uint16x4_t) -> uint32x4_t { each(|i| u32::from(a[i]) * u32::from(b[i])) }
    vmull_high_u16(a: uint16x8_t, b: uint16x8_t) -> uint32x4_t { each(|i| u32::from(a[4 + i]) * u32::from(b[4 + i])) }
    vmull_s16(a: int16x4_t, b: int16x4_t) -> int32x4_t { each(|i| i32::from(a[i]) * i32::from(b[i])) }
    vmull_high_s16(a: int16x8_t, b: int16x8_t) -> int32x4_t { each(|i| i32::from(a[4 + i]) * i32::from(b[4 + i])) }
    vqrdmulhq_s16(a: int16x8_t, b: int16x8_t) -> int16x8_t {
        each(|i| ((i32::from(a[i]) * i32::from(b[i]) + (1 << 14)) >> 15).min(i16::MAX.into()) as i16)
    }
    vqrdmulhq_s32(a: int32x4_t, b: int32x4_t) -> int32x4_t {
        each(|i| ((i64::from(a[i]) * i64::from(b[i]) + (1 << 30)) >> 31).min(i32::MAX.into()) as i32)
    }

    // comparisons
    vminq_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| a[i].min(b[i])) }
    vminq_u16(a: uint16x8_t, b: uint16x8_t) -> uint16x8_t { each(|i| a[i].min(b[i])) }
    vminq_u32(a: uint32x4_t, b: uint32x4_t) -> uint32x4_t { each(|i| a[i].min(b[i])) }
    vminq_s16(a: int16x8_t, b: int16x8_t) -> int16x8_t { each(|i| a[i].min(b[i])) }
    vminq_s32(a: int32x4_t, b: int32x4_t) -> int32x4_t { each(|i| a[i].min(b[i])) }
    vmaxq_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| a[i].max(b[i])) }
    vmaxq_u16(a: uint16x8_t, b: uint16x8_t) -> uint16x8_t { each(|i| a[i].max(b[i])) }
    vmaxq_s16(a: int16x8_t, b: int16x8_t) -> int16x8_t { each(|i| a[i].max(b[i])) }
    vmaxq_s32(a: int32x4_t, b: int32x4_t) -> int32x4_t { each(|i| a[i].max(b[i])) }
    vpminq_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| [a, b][i / 8][2 * (i % 8)].min([a, b][i / 8][2 * (i % 8) + 1])) }
    vpmaxq_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| [a, b][i / 8][2 * (i % 8)].max([a, b][i / 8][2 * (i % 8) + 1])) }
    vceqq_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| if a[i] == b[i] { !0 } else { 0 }) }
    vceqq_u16(a: uint16x8_t, b: uint16x8_t) -> uint16x8_t { each(|i| if a[i] == b[i] { !0 } else { 0 }) }
    vceqq_u32(a: uint32x4_t, b: uint32x4_t) -> uint32x4_t { each(|i| if a[i] == b[i] { !0 } else { 0 }) }
    vceqzq_u32(a: uint32x4_t) -> uint32x4_t { each(|i| if a[i] == 0 { !0 } else { 0 }) }
    vcltq_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| if a[i] < b[i] { !0 } else { 0 }) }
    vcltzq_s8(a: int8x16_t) -> uint8x16_t { each(|i| if a[i] < 0 { !0 } else { 0 }) }
    vcgezq_s8(a: int8x16_t) -> uint8x16_t { each(|i| if a[i] >= 0 { !0 } else { 0 }) }
    vcgtq_s8(a: int8x16_t, b: int8x16_t) -> uint8x16_t { each(|i| if a[i] > b[i] { !0 } else { 0 }) }
    vcgtq_s16(a: int16x8_t, b: int16x8_t) -> uint16x8_t { each(|i| if a[i] > b[i] { !0 } else { 0 }) }
    vcgtq_s32(a: int32x4_t, b: int32x4_t) -> uint32x4_t { each(|i| if a[i] > b[i] { !0 } else { 0 }) }

    // order
    vqtbl1q_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| looked_up([a], b[i])) }
    vqtbl2q_u8(a: uint8x16x2_t, b: uint8x16_t) -> uint8x16_t { each(|i| looked_up([a.0, a.1], b[i])) }
    vqtbl3q_u8(a: uint8x16x3_t, b: uint8x16_t) -> uint8x16_t { each(|i| looked_up([a.0, a.1, a.2], b[i])) }
    vqtbl4q_u8(a: uint8x16x4_t, b: uint8x16_t) -> uint8x16_t { each(|i| looked_up([a.0, a.1, a.2, a.3], b[i])) }
    vqtbx1q_u8(a: uint8x16_t, b: uint8x16_t, c: uint8x16_t) -> uint8x16_t { each(|i| if c[i] < 16 { looked_up([b], c[i]) } else { a[i] }) }
    vget_low_u8(a: uint8x16_t) -> uint8x8_t { each(|i| a[i]) }
    vget_low_u16(a: uint16x8_t) -> uint16x4_t { each(|i| a[i]) }
    vget_low_s16(a: int16x8_t) -> int16x4_t { each(|i| a[i]) }
    vextq_u8<N of 0 15: 0 1 4 8 12 15>(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t {
        each(|i| { let from = N as usize + i; [a, b][from / 16][from % 16] })
    }
    vextq_s16<N of 0 7: 0 1 4 7>(a: int16x8_t, b: int16x8_t) -> int16x8_t {
        each(|i| { let from = N as usize + i; [a, b][from / 8][from % 8] })
    }
    vextq_s32<N of 0 3: 0 1 2 3>(a: int32x4_t, b: int32x4_t) -> int32x4_t {
        each(|i| { let from = N as usize + i; [a, b][from / 4][from % 4] })
    }
    vzip1q_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| [a, b][i % 2][i / 2]) }
    vzip1q_u16(a: uint16x8_t, b: uint16x8_t) -> uint16x8_t { each(|i| [a, b][i % 2][i / 2]) }
    vzip1q_u32(a: uint32x4_t, b: uint32x4_t) -> uint32x4_t { each(|i| [a, b][i % 2][i / 2]) }
    vzip1q_u64(a: uint64x2_t, b: uint64x2_t) -> uint64x2_t { each(|i| [a, b][i % 2][i / 2]) }
    vzip1q_s16(a: int16x8_t, b: int16x8_t) -> int16x8_t { each(|i| [a, b][i % 2][i / 2]) }
    vzip1q_s32(a: int32x4_t, b: int32x4_t) -> int32x4_t { each(|i| [a, b][i % 2][i / 2]) }
    vzip2q_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| [a, b][i % 2][8 + i / 2]) }
    vzip2q_u16(a: uint16x8_t, b: uint16x8_t) -> uint16x8_t { each(|i| [a, b][i % 2][4 + i / 2]) }
    vzip2q_u32(a: uint32x4_t, b: uint32x4_t) -> uint32x4_t { each(|i| [a, b][i % 2][2 + i / 2]) }
    vzip2q_u64(a: uint64x2_t, b: uint64x2_t) -> uint64x2_t { each(|i| [a, b][i % 2][1 + i / 2]) }
    vzip2q_s16(a: int16x8_t, b: int16x8_t) -> int16x8_t { each(|i| [a, b][i % 2][4 + i / 2]) }
    vzip2q_s32(a: int32x4_t, b: int32x4_t) -> int32x4_t { each(|i| [a, b][i % 2][2 + i / 2]) }
    vuzp1q_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| [a, b][i / 8][2 * (i % 8)]) }
    vuzp1q_u16(a: uint16x8_t, b: uint16x8_t) -> uint16x8_t { each(|i| [a, b][i / 4][2 * (i % 4)]) }
    vuzp1q_u32(a: uint32x4_t, b: uint32x4_t) -> uint32x4_t { each(|i| [a, b][i / 2][2 * (i % 2)]) }
    vuzp2q_u8(a: uint8x16_t, b: uint8x16_t) -> uint8x16_t { each(|i| [a, b][i / 8][2 * (i % 8) + 1]) }
    vuzp2q_u16(a: uint16x8_t, b: uint16x8_t) -> uint16x8_t { each(|i| [a, b][i / 4][2 * (i % 4) + 1]) }
    vuzp2q_u32(a: uint32x4_t, b: uint32x4_t) -> uint32x4_t { each(|i| [a, b][i / 2][2 * (i % 2) + 1]) }

    // twice as wide, or half as wide: to the nearest that the type has, or rounded
    vmovl_s16(a: int16x4_t) -> int32x4_t { each(|i| a[i].into()) }
    vmovl_high_s16(a: int16x8_t) -> int32x4_t { each(|i| a[4 + i].into()) }
    vqmovn_s32(a: int32x4_t) -> int16x4_t { each(|i| a[i].clamp(i16::MIN.into(), i16::MAX.into()) as i16) }
    vqmovn_s16(a: int16x8_t) -> int8x8_t { each(|i| a[i].clamp(i8::MIN.into(), i8::MAX.into()) as i8) }
    vqmovun_s16(a: int16x8_t) -> uint8x8_t { each(|i| a[i].clamp(0, u8::MAX.into()) as u8) }
    vqmovn_high_s32(a: int16x4_t, b: int32x4_t) -> int16x8_t {
        each(|i| if i < 4 { a[i] } else { b[i - 4].clamp(i16::MIN.into(), i16::MAX.into()) as i16 })
    }
    vqmovn_high_s16(a: int8x8_t, b: int16x8_t) -> int8x16_t {
        each(|i| if i < 8 { a[i] } else { b[i - 8].clamp(i8::MIN.into(), i8::MAX.into()) as i8 })
    }
    vqmovun_high_s16(a: uint8x8_t, b: int16x8_t) -> uint8x16_t {
        each(|i| if i < 8 { a[i] } else { b[i - 8].clamp(0, u8::MAX.into()) as u8 })
    }
    vrshrn_n_u16<N of 1 8: 1 2 8>(a: uint16x8_t) -> uint8x8_t { each(|i| ((u32::from(a[i]) + (1 << (N - 1))) >> N) as u8) }
    vrshrn_high_n_u16<N of 1 8: 1 2 8>(a: uint8x8_t, b: uint16x8_t) -> uint8x16_t {
        each(|i| if i < 8 { a[i] } else { ((u32::from(b[i - 8]) + (1 << (N - 1))) >> N) as u8 })
    }

    // numbers with a point
    vaddq_f32(a: float32x4_t, b: float32x4_t) -> float32x4_t { each(|i| a[i] + b[i]) }
    vsubq_f32(a: float32x4_t, b: float32x4_t) -> float32x4_t { each(|i| a[i] - b[i]) }
    vmulq_f32(a: float32x4_t, b: float32x4_t) -> float32x4_t { each(|i| a[i] * b[i]) }
    vdivq_f32(a: float32x4_t, b: float32x4_t) -> float32x4_t { each(|i| a[i] / b[i]) }
    vsqrtq_f32(a: float32x4_t) -> float32x4_t { each(|i| a[i].sqrt()) }
    vcltq_f32(a: float32x4_t, b: float32x4_t) -> uint32x4_t { each(|i| if a[i] < b[i] { !0 } else { 0 }) }
    vcgtq_f32(a: float32x4_t, b: float32x4_t) -> uint32x4_t { each(|i| if a[i] > b[i] { !0 } else { 0 }) }
    vcvtq_f32_s32(a: int32x4_t) -> float32x4_t { each(|i| a[i] as f32) }
    vcvtq_s32_f32(a: float32x4_t) -> int32x4_t { each(|i| a[i] as i32) }
    vcvtnq_s32_f32(a: float32x4_t) -> int32x4_t { each(|i| a[i].round_ties_even() as i32) }
}

/// # Safety
/// 16 bytes may be read there.
#[inline(always)]
pub unsafe fn vld1q_u8(from: *const u8) -> uint8x16_t {
    // SAFETY: asked of the caller.
    uint8x16_t(unsafe { from.cast::<[u8; 16]>().read() })
}
/// # Safety
/// 16 bytes may be written there.
#[inline(always)]
pub unsafe fn vst1q_u8(to: *mut u8, a: uint8x16_t) {
    // SAFETY: asked of the caller.
    unsafe { to.cast::<[u8; 16]>().write(a.0) }
}
/// The first byte of each of the four registers, then the second one of each.
///
/// # Safety
/// 64 bytes may be written there.
#[inline(always)]
pub unsafe fn vst4q_u8(to: *mut u8, b: uint8x16x4_t) {
    let four = [b.0, b.1, b.2, b.3];
    // SAFETY: asked of the caller.
    unsafe { to.cast::<[u8; 64]>().write(from_fn(|i| four[i % 4][i / 4])) }
}

/// The real instructions, held to those of here.
#[cfg(target_arch = "aarch64")]
mod real {
    use super::{uint8x16x4_t, vld1q_u8, vst1q_u8, vst4q_u8};
    use std::arch::aarch64 as arm;

    /// Bytes as they come, or those at the ends of what a number holds: they are as frequent as the others.
    pub struct Numbers(pub u64);
    impl Numbers {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        /// An argument, whatever its type: every bit of it is a number.
        pub fn any<T: Copy>(&mut self) -> T {
            const { assert!(size_of::<T>() <= 64) }
            let kind = self.next() % 4;
            let bytes: [u8; 64] = std::array::from_fn(|i| {
                let byte = (self.next() >> 24) as u8;
                match kind {
                    0 => [0, 1, 0x7F, 0x80, 0xFF][usize::from(byte % 5)],
                    // small numbers with a point, and whole ones around zero
                    1 if i % 4 == 3 => 0x40 | byte & 0x83,
                    2 if i % 2 == 1 => 0u8.wrapping_sub(byte & 1),
                    _ => byte,
                }
            });
            // SAFETY: so many bytes at least, and any of them are such numbers.
            unsafe { bytes.as_ptr().cast::<T>().read_unaligned() }
        }
    }
    /// The same bits as another type, that of the real instructions or that of here.
    pub fn seen_as<A: Copy, B: Copy>(register: A) -> B {
        const { assert!(size_of::<A>() == size_of::<B>()) }
        // SAFETY: as many bytes, any of which are numbers.
        unsafe { std::mem::transmute_copy(&register) }
    }

    macro_rules! held {
        ($numbers:ident: $name:ident [$($tried:literal)*] $arguments:tt -> $result:ty) => { $(
            real::held!(@ $numbers: $name [$tried] $arguments -> $result);
        )* };
        ($numbers:ident: $name:ident $arguments:tt -> $result:ty) => {
            real::held!(@ $numbers: $name [] $arguments -> $result);
        };
        (@ $numbers:ident: $name:ident [$($constant:literal)?] ($($argument:ident: $type:ty),*) -> $result:ty) => {
            for _ in 0..2000 {
                $( let $argument: $type = $numbers.any(); )*
                // SAFETY: this processor has NEON.
                let (here, there): ($result, $result) = unsafe {
                    (
                        $name $(::<$constant>)? ($($argument),*),
                        real::seen_as(std::arch::aarch64::$name $(::<$constant>)? ($( real::seen_as($argument) ),*)),
                    )
                };
                // (as text: what is not a number is then the same as any other such thing)
                let (here, there) = (format!("{here:?}"), format!("{there:?}"));
                assert_eq!(here, there, "{} of {:?}", stringify!($name $($constant)?), ($($argument,)*));
            }
        };
    }
    pub(super) use held;

    #[test]
    fn memory_is_read_and_written_as_the_real_ones_do() {
        let mut numbers = Numbers(2);
        for _ in 0..200 {
            let four: [[u8; 16]; 4] = std::array::from_fn(|_| numbers.any());
            let (mut here, mut there) = ([0u8; 80], [0u8; 80]);
            // SAFETY: 16 bytes are read from arrays of so many; 64 are written from the first ones on, then 16 behind them.
            unsafe {
                let [a, b, c, d] = four.map(|bytes| vld1q_u8(bytes.as_ptr()));
                vst4q_u8(here.as_mut_ptr(), uint8x16x4_t(a, b, c, d));
                vst1q_u8(here.as_mut_ptr().add(64), b);
                let [a, b, c, d] = four.map(|bytes| arm::vld1q_u8(bytes.as_ptr()));
                arm::vst4q_u8(there.as_mut_ptr(), arm::uint8x16x4_t(a, b, c, d));
                arm::vst1q_u8(there.as_mut_ptr().add(64), b);
            }
            assert_eq!(here, there);
        }
    }
}
