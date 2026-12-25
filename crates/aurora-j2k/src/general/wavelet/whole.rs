//! A small component of a tile, made all at once instead of a row at a time: below some thousands of samples, going from a row to the next
//! costs as much as the rows themselves. The samples are the same.

use super::{Bands, Level, lift_row};
use crate::general::sample::Sample;
#[cfg(target_arch = "x86_64")]
use crate::processor::Processor;

/// Columns, and samples, of the largest one.
const COLUMNS: usize = 64;
const SAMPLES: usize = 4096;

/// Whether a component of that size is made so.
pub fn is_small(width: usize, height: usize) -> bool {
    width <= COLUMNS && width * height <= SAMPLES
}

/// Room for eight rows of a level, sample after sample: those of a column are side by side. There is one column more before them, and as
/// many after them as [`transpose`] writes.
#[repr(C, align(32))]
pub struct Columns<T>([T; 8 * (COLUMNS + 18)]);

impl<T: Sample> Default for Columns<T> {
    fn default() -> Self {
        Columns([T::default(); _])
    }
}

/// The size of a level, and whether its first column and its first row are odd ones.
#[derive(Clone, Copy)]
struct Shape {
    width: usize,
    height: usize,
    starts_high: (bool, bool),
}

/// Makes a component that [`is_small`] on the zeros of `out`, whose rows are `stride` apart.
pub fn whole<T: Sample>(levels: &mut [Level<T>], bands: &mut impl Bands<T>, columns: &mut Columns<T>, stride: usize, out: &mut [T]) {
    let last_band = 3 * levels.len();
    let Some((level, below)) = levels.split_last_mut() else {
        return bands.all(0, stride, out);
    };
    let shape = Shape {
        width: level.width,
        height: level.height,
        starts_high: level.starts_high,
    };
    let Shape { width, height, .. } = shape;
    if width * height == 0 {
        return;
    }
    // Each row is its low half, then its high half; a row of the low half of the picture and one of its high half come in turn. (Whole
    // groups of eight rows, and eight samples more than a row, for `transpose`.)
    let halves = &mut level.halves;
    halves.clear();
    halves.resize(width * height.next_multiple_of(8) + 8, T::default());
    let low_width = level.low.len() - 2;
    let low_rows = usize::from(shape.starts_high.1) * width;
    let high_rows = width - low_rows;
    if low_rows < width * height {
        whole(below, bands, columns, 2 * width, &mut halves[low_rows..]);
        bands.all(last_band - 2, 2 * width, &mut halves[low_rows + low_width..]);
    }
    if high_rows < width * height {
        bands.all(last_band - 1, 2 * width, &mut halves[high_rows..]);
        bands.all(last_band, 2 * width, &mut halves[high_rows + low_width..]);
    }
    lift_all_across(halves, shape, columns, stride, out);
    lift_all_down(shape, stride, out);
}

fn lift_all_across<T: Sample>(halves: &[T], shape: Shape, columns: &mut Columns<T>, stride: usize, out: &mut [T]) {
    #[cfg(target_arch = "x86_64")]
    if Processor::best() >= Processor::Avx2 {
        #[target_feature(enable = "avx2")]
        fn with_avx2<T: Sample>(halves: &[T], shape: Shape, columns: &mut Columns<T>, stride: usize, out: &mut [T]) {
            across::<T, true>(halves, shape, columns, stride, out);
        }
        // SAFETY: the processor has AVX2, which is all that the function asks.
        return unsafe { with_avx2(halves, shape, columns, stride, out) };
    }
    across::<T, false>(halves, shape, columns, stride, out);
}

/// Puts all the rows of a level together across. `AVX2`: the function that calls has it.
#[inline(always)]
fn across<T: Sample, const AVX2: bool>(halves: &[T], shape: Shape, columns: &mut Columns<T>, stride: usize, out: &mut [T]) {
    let Shape { width, height, .. } = shape;
    let starts_high = shape.starts_high.0;
    let low_width = if starts_high { width / 2 } else { width.div_ceil(2) };
    let columns = &mut columns.0;
    // Eight rows at a time, as columns in their final order: the samples that a lifting looks at are then a register each
    for top in (0..height).step_by(8) {
        for (start, count, is_odd) in [(0, low_width, starts_high), (low_width, width - low_width, !starts_high)] {
            for column in (0..count).step_by(8) {
                let from = &halves[top * width + start + column..];
                let to = &mut columns[8 * (1 + 2 * column + usize::from(is_odd))..];
                transpose::<T, AVX2>(from, width, to, 16);
            }
        }
        if width > 1 {
            for step in 0..T::LIFTS {
                // past its ends, a row goes on as its mirror
                columns.copy_within(16..24, 0);
                columns.copy_within(8 * (width - 1)..8 * width, 8 * (width + 1));
                let first = usize::from((step % 2 == 1) != starts_high);
                for column in (first..width).step_by(2) {
                    let three = &mut columns[8 * column..][..24];
                    for row in 0..8 {
                        three[8 + row] = T::lift(step, three[8 + row], three[row], three[16 + row]);
                    }
                }
            }
        } else if starts_high {
            for sample in &mut columns[8..16] {
                *sample = sample.halve();
            }
        }
        for column in (0..width).step_by(8) {
            let (from, to) = (&columns[8 * (1 + column)..], &mut out[top * stride + column..]);
            if column + 8 <= width && top + 8 <= height {
                transpose::<T, AVX2>(from, 8, to, stride);
                continue;
            }
            // at the right and at the bottom, not all of them are there
            let mut square = [T::default(); 64];
            transpose::<T, AVX2>(from, 8, &mut square, 8);
            let count = (width - column).min(8);
            let rows = to.chunks_mut(stride).zip(square.as_chunks::<8>().0);
            for (to, row) in rows.take(height - top) {
                to[..count].copy_from_slice(&row[..count]);
            }
        }
    }
}

/// Then the columns. A row is lifted by a function of its own: when the loop over the rows was compiled for AVX2 as well, the compiler made
/// vectors of the checks of its bounds, and all took five times as long (Rust 1.100, December 2026).
fn lift_all_down<T: Sample>(shape: Shape, stride: usize, out: &mut [T]) {
    let Shape { width, height, .. } = shape;
    let starts_high = shape.starts_high.1;
    if height == 1 {
        if starts_high {
            out[..width].iter_mut().for_each(|sample| *sample = sample.halve());
        }
        return;
    }
    for step in 0..T::LIFTS {
        for row in (usize::from((step % 2 == 1) != starts_high)..height).step_by(2) {
            let is_last = row + 1 == height;
            let (before, from_row) = out.split_at_mut(row * stride);
            let (own, after) = from_row.split_at_mut(if is_last { width } else { stride });
            // past the first row and the last one, the mirror
            let above = if row > 0 {
                &before[(row - 1) * stride..][..width]
            } else {
                &after[..width]
            };
            let below = if is_last { above } else { &after[..width] };
            lift_row(step, &mut own[..width], above, below);
        }
    }
}

/// Eight rows of eight samples, `stride` apart, become columns: sample `column` of row `row` goes to `to[column * apart + row]`. `AVX2`:
/// the function that calls has it.
#[inline(always)]
fn transpose<T: Copy, const AVX2: bool>(from: &[T], stride: usize, to: &mut [T], apart: usize) {
    let (from, to) = (&from[..7 * stride + 8], &mut to[..7 * apart + 8]);
    #[cfg(target_arch = "x86_64")]
    if AVX2 && size_of::<T>() == 4 {
        // SAFETY: the processor has AVX, as `AVX2` says; the samples have 4 bytes; and the slices were cut above to the eight rows of eight
        // that are read and written.
        unsafe { transpose_with_avx(from.as_ptr().cast(), stride, to.as_mut_ptr().cast(), apart) };
        return;
    }
    for row in 0..8 {
        for column in 0..8 {
            to[column * apart + row] = from[row * stride + column];
        }
    }
}

/// # Safety
/// The processor has AVX; `from` is good for reading eight rows of eight, `stride` apart, and `to` for writing them, `apart` apart.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn transpose_with_avx(from: *const f32, stride: usize, to: *mut f32, apart: usize) {
    use std::arch::x86_64::*;
    for half in [0, 4] {
        // SAFETY: as the caller vouches. Rows 0 and 4 are the two halves of a register, and so on.
        unsafe {
            let load = |row: usize| _mm_loadu_ps(from.add(row * stride + half));
            let pair = |row: usize| _mm256_insertf128_ps::<1>(_mm256_castps128_ps256(load(row)), load(row + 4));
            let rows = [pair(0), pair(1), pair(2), pair(3)];
            let (low_01, high_01) = (_mm256_unpacklo_ps(rows[0], rows[1]), _mm256_unpackhi_ps(rows[0], rows[1]));
            let (low_23, high_23) = (_mm256_unpacklo_ps(rows[2], rows[3]), _mm256_unpackhi_ps(rows[2], rows[3]));
            let columns = [
                _mm256_shuffle_ps::<0x44>(low_01, low_23),
                _mm256_shuffle_ps::<0xEE>(low_01, low_23),
                _mm256_shuffle_ps::<0x44>(high_01, high_23),
                _mm256_shuffle_ps::<0xEE>(high_01, high_23),
            ];
            for (index, column) in columns.into_iter().enumerate() {
                _mm256_storeu_ps(to.add((half + index) * apart), column);
            }
        }
    }
}
