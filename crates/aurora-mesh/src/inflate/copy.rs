//! The copies of matches, wide and rarely looked at: the output always has room past its end.

use std::mem::MaybeUninit;
use std::ptr;

/// Copies `N` bytes at once (the two places may overlap: all are read before any is written).
///
/// # Safety
/// `N` bytes readable at `from` and writable at `to`; they may be uninitialised.
#[inline(always)]
pub(super) unsafe fn block<const N: usize>(from: *const u8, to: *mut u8) {
    // SAFETY: the caller's promise; `MaybeUninit` because the bytes after the output's end were never written.
    unsafe {
        let v = ptr::read_unaligned(from.cast::<MaybeUninit<[u8; N]>>());
        ptr::write_unaligned(to.cast::<MaybeUninit<[u8; N]>>(), v);
    }
}

/// `REPEATS[d]` times `d` bytes is these bytes repeated over 8, for `d` below 8.
const REPEATS: [u64; 8] = {
    let mut t = [0; 8];
    let mut d = 1;
    while d < 8 {
        let mut at = 0;
        while at < 8 {
            t[d] |= 1 << (8 * at);
            at += d;
        }
        d += 1;
    }
    t
};

/// Copies a match of at most 16 bytes that does not overlap itself, the common one.
///
/// # Safety
/// `len <= dist <= n`, `len <= 16`, `n` bytes written at `start` and `len + 64` writable after them.
#[inline(always)]
pub(super) unsafe fn copy_short(start: *mut u8, n: usize, dist: usize) {
    // SAFETY: the caller's. An untyped copy: past the `dist` bytes, those read may never have been written, and will not count.
    unsafe { std::ptr::copy(start.add(n - dist), start.add(n), 16) }
}

/// Copies a match of any length and distance.
///
/// # Safety
/// `0 < dist <= n`, `n` bytes written at `start` and `len + 64` writable after them.
#[inline]
pub(super) unsafe fn copy_match(start: *mut u8, n: usize, dist: usize, len: usize) {
    // SAFETY: a read of 16 or 8 bytes starts at least as many bytes before the write that it feeds, so it only meets written bytes. All
    // writes start before `n + len`.
    unsafe {
        let to = start.add(n);
        let mut i = 0;
        if dist >= 16 {
            while i < len {
                let v = to.add(i).sub(dist).cast::<[u8; 16]>().read();
                to.add(i).cast::<[u8; 16]>().write(v);
                i += 16;
            }
        } else if dist >= 8 {
            while i < len {
                let v = to.add(i).sub(dist).cast::<[u8; 8]>().read();
                to.add(i).cast::<[u8; 8]>().write(v);
                i += 8;
            }
        } else {
            // The period, alone: the last bytes written.
            let period = if n >= 8 {
                u64::from_le_bytes(to.sub(8).cast::<[u8; 8]>().read()) >> (64 - 8 * dist)
            } else {
                (0..dist).fold(0, |v, i| v | (*to.sub(dist).add(i) as u64) << (8 * i))
            };
            let v = period.wrapping_mul(REPEATS[dist & 7]).to_le_bytes();
            // Whole periods at a time.
            let step = 8 - 8 % dist;
            while i < len {
                to.add(i).cast::<[u8; 8]>().write(v);
                i += step;
            }
        }
    }
}
