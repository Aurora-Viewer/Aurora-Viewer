//! The loops, compiled once for each kind of processor: all of them give the same bytes.

#[cfg(test)]
mod tests;

use super::across::{self, Across};
use super::colour::{self, APART, Counts, LOSSLESS, Paint};
use super::down::{self, Down};
use super::lifting::{Scale, Seen};
use super::mips;
#[cfg(target_arch = "x86_64")]
use super::vectors::{Avx2, Sse41, WideAvx2, WideSse41};
#[cfg(any(target_arch = "aarch64", test))]
use super::vectors::{Neon, WideNeon};
use super::vectors::{Portable, Wide};
use crate::processor::Processor;

type AcrossLoop<Number> = unsafe fn(&Across<Number>) -> Seen;
type DownLoop<Number> = unsafe fn(&Down<Number>) -> Seen;
type ScaleLoop = unsafe fn(&[*const i16; 8], Scale, usize, *mut i16, usize) -> i32;
pub type PaintLoop = unsafe fn(&Paint, &mut Counts);
type HalveLoop = unsafe fn(*const u8, usize, *mut u8, usize, usize, usize);

/// What a pass tells of its numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tells {
    /// Nothing: that they fit is known.
    Nothing,
    /// The largest sample that came out.
    Largest,
    /// Whether 16 bits did.
    Whether,
}

/// The loops of the wavelets. Those of a pass are one for each set of its options, in the order of [`options`], by what they tell.
pub struct Wavelets {
    /// Lossless, high coefficients, low ones from a ring.
    pub across: [[AcrossLoop<i16>; 8]; 3],
    /// Lossless, high rows.
    pub down: [[DownLoop<i16>; 4]; 3],
    pub scale: ScaleLoop,
}

/// The same in 32 bits, for the tiles where 16 do not do. They read the high coefficients even if there are none, check nothing, and give
/// the largest sample that comes out of the pass down.
pub struct WideWavelets {
    /// Lossless, low coefficients from a ring.
    pub across: [AcrossLoop<i32>; 4],
    /// Lossless.
    pub down: [DownLoop<i32>; 2],
    pub scale: ScaleLoop,
}

pub struct Loops {
    pub wavelets: Wavelets,
    pub wide: WideWavelets,
    /// See [`Loops::paint`].
    paint: [PaintLoop; 8],
    pub halve: HalveLoop,
}

/// The place of a loop that has these options.
#[inline(always)]
pub const fn options<const COUNT: usize>(set: [bool; COUNT]) -> usize {
    let (mut place, mut i) = (0, 0);
    while i < COUNT {
        place |= (set[i] as usize) << i;
        i += 1;
    }
    place
}

macro_rules! across_by_options {
    ($check:literal, $largest:literal) => {
        [
            across::<false, false, false, $check, $largest>,
            across::<true, false, false, $check, $largest>,
            across::<false, true, false, $check, $largest>,
            across::<true, true, false, $check, $largest>,
            across::<false, false, true, $check, $largest>,
            across::<true, false, true, $check, $largest>,
            across::<false, true, true, $check, $largest>,
            across::<true, true, true, $check, $largest>,
        ]
    };
}

macro_rules! down_by_options {
    ($check:literal, $largest:literal) => {
        [
            down::<false, false, $check, $largest>,
            down::<true, false, $check, $largest>,
            down::<false, true, $check, $largest>,
            down::<true, true, $check, $largest>,
        ]
    };
}

/// The loops of the wavelets for the vectors `$vector`, compiled for the processors that have `$feature`.
macro_rules! passes {
    ($vector:ty, $number:ty $(, $feature:literal)?) => {
        $(#[target_feature(enable = $feature)])?
        unsafe fn across<const A: bool, const B: bool, const C: bool, const D: bool, const E: bool>(work: &Across<$number>) -> Seen {
            // SAFETY: the caller's word, and the processor has what `$vector` wants.
            unsafe { across::across::<$vector, A, B, C, D, E>(work) }
        }
        $(#[target_feature(enable = $feature)])?
        unsafe fn down<const A: bool, const B: bool, const C: bool, const D: bool>(work: &Down<$number>) -> Seen {
            // SAFETY: as above.
            unsafe { down::down::<$vector, A, B, C, D>(work) }
        }
        $(#[target_feature(enable = $feature)])?
        unsafe fn scale(from: &[*const i16; 8], by: Scale, rows: usize, out: *mut i16, stride: usize) -> i32 {
            // SAFETY: as above.
            unsafe { colour::scale::<$vector>(from, by, rows, out, stride) }
        }
    };
}

macro_rules! wavelets {
    ($vector:ty $(, $feature:literal)?) => {{
        passes!($vector, i16 $(, $feature)?);
        Wavelets {
            across: [
                across_by_options!(false, false),
                across_by_options!(false, true),
                across_by_options!(true, true),
            ],
            down: [
                down_by_options!(false, false),
                down_by_options!(false, true),
                down_by_options!(true, true),
            ],
            scale,
        }
    }};
}

macro_rules! wide_wavelets {
    ($vector:ty $(, $feature:literal)?) => {{
        passes!($vector, i32 $(, $feature)?);
        WideWavelets {
            across: [
                across::<false, true, false, false, false>,
                across::<true, true, false, false, false>,
                across::<false, true, true, false, false>,
                across::<true, true, true, false, false>,
            ],
            down: [down::<false, true, false, true>, down::<true, true, false, true>],
            scale,
        }
    }};
}

/// All the loops: with the vectors `$vector`, or `$wide` in 32 bits.
macro_rules! loops {
    ($vector:ty, $wide:ty $(, $feature:literal)?) => {{
        $(#[target_feature(enable = $feature)])?
        unsafe fn paint<const KIND: u8, const ALPHA: bool>(work: &Paint, counts: &mut Counts) {
            // SAFETY: the caller's word, and the processor has what `$vector` wants.
            unsafe { colour::paint::<$vector, KIND, ALPHA>(work, counts) }
        }
        $(#[target_feature(enable = $feature)])?
        unsafe fn halve(from: *const u8, below: usize, out: *mut u8, stride: usize, rows: usize, groups: usize) {
            // SAFETY: as above.
            unsafe { mips::halve::<$vector>(from, below, out, stride, rows, groups) }
        }
        Loops {
            wavelets: wavelets!($vector $(, $feature)?),
            wide: wide_wavelets!($wide $(, $feature)?),
            paint: [
                paint::<0, false>,
                paint::<1, false>,
                paint::<2, false>,
                paint::<3, false>,
                paint::<0, true>,
                paint::<1, true>,
                paint::<2, true>,
                paint::<3, true>,
            ],
            halve,
        }
    }};
}

static PORTABLE: Loops = loops!(Portable, Wide);
#[cfg(any(target_arch = "aarch64", test))]
static NEON: Loops = loops!(Neon, WideNeon);
#[cfg(target_arch = "x86_64")]
static SSE41: Loops = loops!(Sse41, WideSse41, "sse4.1");
#[cfg(target_arch = "x86_64")]
static AVX: Loops = loops!(Sse41, WideSse41, "avx");
#[cfg(target_arch = "x86_64")]
static AVX2: Loops = loops!(Avx2, WideAvx2, "avx2");

impl Loops {
    /// The best ones that this processor runs.
    pub fn best() -> &'static Loops {
        match Processor::best() {
            #[cfg(target_arch = "x86_64")]
            Processor::Avx2 | Processor::Avx2Pext => &AVX2,
            #[cfg(target_arch = "x86_64")]
            Processor::Avx => &AVX,
            #[cfg(target_arch = "x86_64")]
            Processor::Sse41 => &SSE41,
            #[cfg(any(target_arch = "aarch64", test))]
            Processor::Neon => &NEON,
            Processor::Portable => &PORTABLE,
        }
    }

    /// The loop that makes the pixels of such a picture.
    pub fn paint(&self, lossless: bool, has_colour_transform: bool, has_alpha: bool) -> PaintLoop {
        let kind = if lossless { LOSSLESS } else { 0 } + if has_colour_transform { 0 } else { APART };
        self.paint[usize::from(kind) + if has_alpha { 4 } else { 0 }]
    }
}
