//! The samples of a row of the blocks of a band, from the time when they are decoded to the one when the picture asks for them.

use crate::block::SIDE;
use crate::general::any_block::BlockDecoder;
use crate::general::memory::{self, Full, pay};
use crate::general::sample::Sample;
use crate::general::wide::wide;
use std::ops::Range;

/// A sample as a strip keeps it, in halves of a quantiser step.
pub trait HalfSteps: Copy + Default + From<i16> + 'static {
    fn sample<T: Sample>(self, scale: f32) -> T;
}

impl HalfSteps for i16 {
    #[inline(always)]
    fn sample<T: Sample>(self, scale: f32) -> T {
        T::from_16(self, scale)
    }
}

impl HalfSteps for i32 {
    #[inline(always)]
    fn sample<T: Sample>(self, scale: f32) -> T {
        T::from_32(self, scale)
    }
}

impl HalfSteps for i64 {
    #[inline(always)]
    fn sample<T: Sample>(self, scale: f32) -> T {
        T::from_64(self, scale)
    }
}

/// Those of a strip, in the narrowest numbers that hold the longest one.
pub enum Samples {
    Bits16(Vec<i16>),
    Bits32(Vec<i32>),
    Bits64(Vec<i64>),
}

impl Default for Samples {
    fn default() -> Self {
        Samples::Bits16(vec![])
    }
}

/// Columns of a band that are side by side in a strip.
#[derive(Clone, Copy)]
pub struct Run {
    pub column: u32,
    pub width: u32,
}

/// The rows of a band that hold one row of its blocks, without the columns where none of them holds anything.
#[derive(Default)]
pub struct Strip {
    pub rows: Range<u32>,
    /// The strip that comes after it in the band, or [`NO_STRIP`].
    pub next: u32,
    /// Blocks that are not decoded yet.
    pub left: u32,
    /// Row after row, each one `width` long; zeros as long as no block was written there.
    pub samples: Samples,
    pub width: usize,
    /// Where its columns are in the band.
    pub runs: Vec<Run>,
}

/// The number of no strip.
pub const NO_STRIP: u32 = u32::MAX;

impl Strip {
    /// Copies as many of its rows as `out` has, from the one of number `first` on, to their columns in the band. The rows of `out` are
    /// `stride` apart, and what no block covers stays as it is there.
    pub fn read<T: Sample>(&self, first: u32, scale: f32, stride: usize, out: &mut [T]) {
        let start = first as usize * self.width;
        match &self.samples {
            Samples::Bits16(samples) => spread(&samples[start..], self.width, &self.runs, scale, stride, out),
            Samples::Bits32(samples) => spread(&samples[start..], self.width, &self.runs, scale, stride, out),
            Samples::Bits64(samples) => spread(&samples[start..], self.width, &self.runs, scale, stride, out),
        }
    }

    /// Writes a block of `size` that a machine left in a cell, `map` saying where, from column `column` on.
    pub fn write_cell(&mut self, cell: &[i16; SIDE * SIDE], map: u64, size: (usize, usize), column: usize) {
        match &mut self.samples {
            Samples::Bits16(samples) => write_cell(cell, map, size, self.width, &mut samples[column..]),
            Samples::Bits32(samples) => write_cell(cell, map, size, self.width, &mut samples[column..]),
            Samples::Bits64(samples) => write_cell(cell, map, size, self.width, &mut samples[column..]),
        }
    }

    /// The same for the block that `decoder` has just decoded.
    pub fn write_decoded(&mut self, decoder: &BlockDecoder, is_lossless: bool, column: usize) {
        match &mut self.samples {
            Samples::Bits16(samples) => decoder.write_16(is_lossless, self.width, &mut samples[column..]),
            Samples::Bits32(samples) => decoder.write_32(is_lossless, self.width, &mut samples[column..]),
            Samples::Bits64(samples) => decoder.write_64(is_lossless, self.width, &mut samples[column..]),
        }
    }

    pub fn held(&self) -> usize {
        let samples = match &self.samples {
            Samples::Bits16(samples) => memory::held(samples),
            Samples::Bits32(samples) => memory::held(samples),
            Samples::Bits64(samples) => memory::held(samples),
        };
        memory::held(&self.runs) + samples
    }
}

/// The memory of the strips that were read.
#[derive(Default)]
pub struct Spare {
    bits_16: Vec<Vec<i16>>,
    bits_32: Vec<Vec<i32>>,
    bits_64: Vec<Vec<i64>>,
}

impl Spare {
    pub fn put(&mut self, samples: Samples) {
        match samples {
            Samples::Bits16(samples) if samples.capacity() == 0 => {}
            Samples::Bits16(samples) => self.bits_16.push(samples),
            Samples::Bits32(samples) => self.bits_32.push(samples),
            Samples::Bits64(samples) => self.bits_64.push(samples),
        }
    }

    /// `count` zeros, in numbers of more than `bits` bits.
    pub fn zeros(&mut self, bits: u32, count: usize, free: &mut usize) -> Result<Samples, Full> {
        Ok(match bits {
            ..16 => Samples::Bits16(zeros(&mut self.bits_16, count, free)?),
            16..32 => Samples::Bits32(zeros(&mut self.bits_32, count, free)?),
            _ => Samples::Bits64(zeros(&mut self.bits_64, count, free)?),
        })
    }

    pub fn held(&self) -> usize {
        fn of<V>(spare: &[Vec<V>]) -> usize {
            spare.iter().map(memory::held).sum()
        }
        of(&self.bits_16) + of(&self.bits_32) + of(&self.bits_64)
    }
}

fn zeros<V: HalfSteps>(spare: &mut Vec<Vec<V>>, count: usize, free: &mut usize) -> Result<Vec<V>, Full> {
    let large_enough = spare.iter().position(|samples| samples.capacity() >= count);
    let mut samples = match large_enough {
        Some(index) => spare.swap_remove(index),
        None => spare.pop().unwrap_or_default(),
    };
    if samples.capacity() < count {
        *free += memory::held(&samples);
        // (before the others are there: never both at a time)
        drop(samples);
        pay(free, count * size_of::<V>())?;
        samples = Vec::with_capacity(count);
    }
    samples.clear();
    samples.resize(count, V::default());
    Ok(samples)
}

wide! {
    /// Writes a block among the zeros of a strip, whose rows are `stride` apart. `map`: which groups of 8 x 8 samples the machine wrote,
    /// for the others are not in the cell.
    fn write_cell<V: HalfSteps>(cell: &[i16; SIDE * SIDE], map: u64, size: (usize, usize), stride: usize, out: &mut [V]) {
        let (width, height) = size;
        let all = (1u32 << width.div_ceil(8)) - 1;
        for (row, (out, from)) in out.chunks_mut(stride).zip(cell.as_chunks::<SIDE>().0).enumerate().take(height) {
            let written = (map >> (row / 8 * 8)) as u32 & 0xFF;
            if written == all {
                for (out, &sample) in out[..width].iter_mut().zip(from) {
                    *out = sample.into();
                }
            } else if written != 0 {
                for (group, (out, from)) in out[..width].chunks_mut(8).zip(from.as_chunks::<8>().0).enumerate() {
                    if written >> group & 1 == 1 {
                        for (out, &sample) in out.iter_mut().zip(from) {
                            *out = sample.into();
                        }
                    }
                }
            }
        }
    }
}

wide! {
    /// Rows of a strip, each `width` samples long, to the columns `runs`.
    fn spread<T: Sample, V: HalfSteps>(from: &[V], width: usize, runs: &[Run], scale: f32, stride: usize, out: &mut [T]) {
        for (out, from) in out.chunks_mut(stride).zip(from.chunks_exact(width)) {
            let mut at = 0;
            for run in runs {
                let (column, width) = (run.column as usize, run.width as usize);
                for (out, sample) in out[column..column + width].iter_mut().zip(&from[at..at + width]) {
                    *out = sample.sample(scale);
                }
                at += width;
            }
        }
    }
}
