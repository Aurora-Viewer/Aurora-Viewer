//! The mips: each level is made of means of 2 x 2 pixels of the one before it. The last row or column of an odd side is left out, and a
//! side of 1 is taken twice.

use super::loops::Loops;
use super::strips::LEVELS_BY_STRIP;
use super::vectors::Pixels;
use super::{Layout, Mip};
use std::ops::Range;

/// `rows` rows of `groups` times eight pixels. `below`: from a row to the one that it is mixed with, in bytes; the next pair of rows is
/// twice as far.
///
/// # Safety
/// The processor has what `V` is named after. Valid: `64 * groups` bytes in all these rows, and half of that in those of `out`, which
/// may not lie in them.
#[inline(always)]
pub unsafe fn halve<V: Pixels>(from: *const u8, below: usize, out: *mut u8, out_stride: usize, rows: usize, groups: usize) {
    // SAFETY: the caller's word.
    unsafe {
        for row in 0..rows {
            let (first, out) = (from.add(2 * row * below), out.add(row * out_stride));
            let second = first.add(below);
            for group in 0..groups {
                V::halve(first.add(64 * group), second.add(64 * group), out.add(32 * group));
            }
        }
    }
}

/// Rows `rows` of `to`, out of the level before it.
///
/// # Safety
/// `picture` holds both levels, the rows of `from` that these ones are made of are there, and nothing else touches `rows`.
pub unsafe fn halve_level(loops: &Loops, from: &Mip, to: &Mip, rows: Range<usize>, picture: *mut u8) {
    if rows.is_empty() {
        return;
    }
    let first = picture.wrapping_add(from.start + 8 * from.width * rows.start).cast_const();
    let out = picture.wrapping_add(to.start + 4 * to.width * rows.start);
    let below = if from.height == 1 { 0 } else { 4 * from.width };
    if to.width >= 8 {
        // SAFETY: the caller's word.
        unsafe { (loops.halve)(first, below, out, 4 * to.width, rows.len(), to.width / 8) }
        if !to.width.is_multiple_of(8) {
            // the last ones once more, with some that are done
            let skipped = to.width - 8;
            // SAFETY: as above.
            unsafe { (loops.halve)(first.add(8 * skipped), below, out.add(4 * skipped), 4 * to.width, rows.len(), 1) }
        }
        return;
    }
    let next = if from.width > 1 { 4 } else { 0 };
    for row in 0..rows.len() {
        let above = first.wrapping_add(8 * from.width * row);
        for byte in 0..4 * to.width {
            let left = above.wrapping_add(byte / 4 * 8 + byte % 4);
            let four = [
                left,
                left.wrapping_add(next),
                left.wrapping_add(below),
                left.wrapping_add(below + next),
            ];
            // SAFETY: the caller's word.
            unsafe {
                let sum: u16 = four.iter().map(|&pixel| u16::from(*pixel)).sum();
                *out.add(4 * to.width * row + byte) = ((sum + 2) >> 2) as u8;
            }
        }
    }
}

/// The mips that are too small for the strips to make them, once every strip of `layout` is made.
///
/// # Safety
/// `picture` is valid for `layout.size()` bytes, the strips are all in it, and nothing else writes in it during the call.
pub unsafe fn finish(layout: &Layout, picture: *mut u8) {
    let loops = Loops::best();
    for two in layout.levels().windows(2).skip(LEVELS_BY_STRIP - 1) {
        // SAFETY: the caller's word.
        unsafe { halve_level(loops, &two[0], &two[1], 0..two[1].height, picture) }
    }
}
