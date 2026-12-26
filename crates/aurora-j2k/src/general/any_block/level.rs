//! What each kind of processor has for the passes and for the samples. The results are the same.

use super::coder::{Desk, Floating, Portable, Registers, Step};
use super::magnitudes::{self, Depth};
use super::narrow;
use super::passes;
use super::raw::{self, Raw};
use super::samples::Samples;
use crate::processor::Processor;
use std::ops::Range;

#[cfg(target_arch = "x86_64")]
use super::{bmi2::Bmi2, laid_out, tile::bit_of};
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

/// What a kind of processor does its own way. Unsafe to call for one reason: it must have the instructions that the level wants.
pub trait Level {
    type Step: Step;

    /// The bit of `set` that has `n` others below it.
    ///
    /// # Safety
    /// See [`Level`].
    #[inline(always)]
    unsafe fn nth(mut set: u64, n: u32) -> u64 {
        for _ in 0..n {
            set &= set - 1;
        }
        set.isolate_lowest_one()
    }

    /// The lowest bits of `bits`, each at the place of one of `set`: 32 at most.
    ///
    /// # Safety
    /// See [`Level`].
    #[inline(always)]
    unsafe fn deposit(mut bits: u64, mut set: u64) -> u64 {
        let mut placed = 0;
        while set != 0 {
            let place = set.isolate_lowest_one();
            placed |= if bits & 1 != 0 { place } else { 0 };
            (bits, set) = (bits >> 1, set ^ place);
        }
        placed
    }

    /// The samples of a tile, row after row, from up to 8 words, a bit each, the first word highest.
    ///
    /// # Safety
    /// See [`Level`].
    #[inline(always)]
    unsafe fn bytes(words: &[u64]) -> [u8; 32] {
        /// Four bits, each alone in a byte.
        const ALONE: [u32; 16] = {
            let (mut alone, mut i) = ([0; 16], 0);
            while i < 16 {
                alone[i] = i as u32 & 1 | (i as u32 >> 1 & 1) << 8 | (i as u32 >> 2 & 1) << 16 | (i as u32 >> 3) << 24;
                i += 1;
            }
            alone
        };
        let mut bytes = [0; 32];
        for column in 0..8 {
            let four = words
                .iter()
                .fold(0, |four, word| four * 2 + ALONE[(word >> (6 * column + 7) & 15) as usize]);
            for row in 0..4 {
                bytes[8 * row + column] = (four >> (8 * row)) as u8;
            }
        }
        bytes
    }
}

impl Level for Portable {
    type Step = Portable;
}

/// An x86-64 processor with AVX2, BMI1, BMI2, LZCNT and POPCNT.
#[cfg(target_arch = "x86_64")]
struct Avx2;

#[cfg(target_arch = "x86_64")]
impl Level for Avx2 {
    type Step = Bmi2;

    /// The word of a plane is copied everywhere, and each byte keeps the bit of its own sample.
    #[inline(always)]
    unsafe fn bytes(words: &[u64]) -> [u8; 32] {
        #[repr(C, align(32))]
        struct Bytes([u8; 32]);
        /// For each sample: the byte of the word that holds it, and its bit in that byte.
        static BYTE: Bytes = {
            let (mut byte, mut i) = ([0; 32], 0);
            while i < 32 {
                byte[i] = (bit_of(i) / 8) as u8;
                i += 1;
            }
            Bytes(byte)
        };
        static BIT: Bytes = {
            let (mut bit, mut i) = ([0; 32], 0);
            while i < 32 {
                bit[i] = 1 << (bit_of(i) % 8);
                i += 1;
            }
            Bytes(bit)
        };
        let mut bytes = Bytes([0; 32]);
        // SAFETY: the processor has AVX2, which is asked of the caller; three arrays of 32 bytes, aligned on as many.
        unsafe {
            let (byte, bit) = (
                _mm256_load_si256((&raw const BYTE).cast()),
                _mm256_load_si256((&raw const BIT).cast()),
            );
            let mut sum = _mm256_setzero_si256();
            for &word in words {
                let copies = _mm256_shuffle_epi8(_mm256_set1_epi64x(word as i64), byte);
                // -1 for each sample whose bit is set
                let set = _mm256_cmpeq_epi8(_mm256_and_si256(copies, bit), bit);
                sum = _mm256_sub_epi8(_mm256_add_epi8(sum, sum), set);
            }
            _mm256_store_si256((&raw mut bytes).cast(), sum);
        }
        bytes.0
    }
}

/// The same, whose PEXT and PDEP are operations like the others.
#[cfg(target_arch = "x86_64")]
struct Avx2Pext;

#[cfg(target_arch = "x86_64")]
impl Level for Avx2Pext {
    type Step = Bmi2;

    #[inline(always)]
    unsafe fn nth(set: u64, n: u32) -> u64 {
        // SAFETY: asked of the caller.
        unsafe { _pdep_u64(1 << n, set) }
    }

    #[inline(always)]
    unsafe fn deposit(bits: u64, set: u64) -> u64 {
        // SAFETY: asked of the caller.
        unsafe { _pdep_u64(bits, set) }
    }

    #[inline(always)]
    unsafe fn bytes(words: &[u64]) -> [u8; 32] {
        // SAFETY: asked of the caller.
        unsafe { Avx2::bytes(words) }
    }
}

/// An arithmetic-coded pass, and a raw one, on the last plane of a block.
type Pass = unsafe fn(&mut Registers, &mut Desk, &mut Samples);
/// All the passes of a segment, in a block of 8 columns at most: see `narrow`.
type Passes = unsafe fn(&mut Registers, &mut Desk, &mut Samples, usize, Range<u32>);
type RawPass = unsafe fn(&mut Raw, &mut Samples);
pub type Write<V> = unsafe fn(&Samples, &Depth, bool, usize, &mut [V]);

/// The functions of a level. Unsafe to call for one reason: the processor must have what the level wants.
#[derive(Clone, Copy)]
pub struct Functions {
    /// The significance passes and the clean-up: first those of the usual planes, then those of the late ones (`calm`), by band. The
    /// refinement is the same everywhere.
    pub significance: [[Pass; 4]; 2],
    pub refinement: Pass,
    pub cleanup: [[Pass; 4]; 2],
    pub narrow: [[Passes; 4]; 2],
    pub raw_significance: RawPass,
    pub raw_refinement: RawPass,
    pub write_16: Write<i16>,
    pub write_32: Write<i32>,
    pub write_64: Write<i64>,
}

/// The functions of a level, compiled for the features that it wants.
macro_rules! functions {
    ($name:ident, $level:ty $(, #[$features:meta])?) => {
        mod $name {
            use super::*;
            $(#[$features])?
            unsafe fn significance<const BAND: usize, const IS_DEEP: bool>(
                registers: &mut Registers,
                desk: &mut Desk,
                samples: &mut Samples,
            ) {
                // SAFETY: this function wants the same as the level.
                let mut coder = unsafe { Floating::<<$level as Level>::Step>::take(registers) };
                passes::significance::<_, BAND, IS_DEEP>(&mut coder, desk, samples);
                *registers = coder.leave();
            }
            $(#[$features])?
            unsafe fn refinement(registers: &mut Registers, desk: &mut Desk, samples: &mut Samples) {
                // SAFETY: the same.
                let mut coder = unsafe { Floating::<<$level as Level>::Step>::take(registers) };
                passes::refinement(&mut coder, desk, samples);
                *registers = coder.leave();
            }
            $(#[$features])?
            unsafe fn cleanup<const BAND: usize, const IS_DEEP: bool>(registers: &mut Registers, desk: &mut Desk, samples: &mut Samples) {
                // SAFETY: the same.
                let mut coder = unsafe { Floating::<<$level as Level>::Step>::take(registers) };
                passes::cleanup::<_, BAND, IS_DEEP>(&mut coder, desk, samples);
                *registers = coder.leave();
            }
            $(#[$features])?
            unsafe fn narrow<const BAND: usize, const IS_DEEP: bool>(
                registers: &mut Registers,
                desk: &mut Desk,
                samples: &mut Samples,
                plane: usize,
                numbers: Range<u32>,
            ) {
                // SAFETY: the same.
                let mut coder = unsafe { Floating::<<$level as Level>::Step>::take(registers) };
                narrow::passes::<_, BAND, IS_DEEP>(&mut coder, desk, samples, plane, numbers);
                *registers = coder.leave();
            }
            $(#[$features])?
            unsafe fn raw_significance(raw: &mut Raw, samples: &mut Samples) {
                raw::significance::<$level>(raw, samples);
            }
            $(#[$features])?
            unsafe fn raw_refinement(raw: &mut Raw, samples: &mut Samples) {
                raw::refinement::<$level>(raw, samples);
            }
            $(#[$features])?
            unsafe fn write<V: magnitudes::Value>(samples: &Samples, depth: &Depth, is_lossless: bool, stride: usize, out: &mut [V]) {
                magnitudes::write::<$level, V>(samples, depth, is_lossless, stride, out);
            }
            pub const FUNCTIONS: Functions = Functions {
                // (LH has the contexts of LL)
                significance: [
                    [significance::<0, false>, significance::<1, false>, significance::<0, false>, significance::<3, false>],
                    [significance::<0, true>, significance::<1, true>, significance::<0, true>, significance::<3, true>],
                ],
                refinement,
                cleanup: [
                    [cleanup::<0, false>, cleanup::<1, false>, cleanup::<0, false>, cleanup::<3, false>],
                    [cleanup::<0, true>, cleanup::<1, true>, cleanup::<0, true>, cleanup::<3, true>],
                ],
                narrow: [
                    [narrow::<0, false>, narrow::<1, false>, narrow::<0, false>, narrow::<3, false>],
                    [narrow::<0, true>, narrow::<1, true>, narrow::<0, true>, narrow::<3, true>],
                ],
                raw_significance,
                raw_refinement,
                write_16: write::<i16>,
                write_32: write::<i32>,
                write_64: write::<i64>,
            };
        }
    };
}
functions!(portable, Portable);
#[cfg(target_arch = "x86_64")]
functions!(avx2, Avx2, #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]);
#[cfg(target_arch = "x86_64")]
functions!(avx2_pext, Avx2Pext, #[target_feature(enable = "avx2,bmi1,bmi2,lzcnt,popcnt")]);

impl Functions {
    /// Those of this processor.
    pub fn best() -> Functions {
        match Processor::best() {
            #[cfg(target_arch = "x86_64")]
            Processor::Avx2Pext => Functions {
                refinement: laid_out::refinement,
                ..avx2_pext::FUNCTIONS
            },
            #[cfg(target_arch = "x86_64")]
            Processor::Avx2 => avx2::FUNCTIONS,
            _ => portable::FUNCTIONS,
        }
    }
}
