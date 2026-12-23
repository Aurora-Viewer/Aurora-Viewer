//! The symbol loop, for any processor, and what it leaves to `symbol`.
//!
//! Most symbols are literals, so a step takes one or two of them, and a match is a branch: where a wide core would rather compute both, a
//! narrow one gains more from short steps than it loses by the wrong guesses. A step waits for one thing only, its index, which comes from
//! the bits left by the step before: the refill, the second literal and the writes are beside that chain.

use super::super::bits::{early, load};
use super::super::canon::LENGTHS;
pub(super) use super::super::chain::Stop;
use super::super::chain::{NO_DISTANCE, NO_SYMBOL, TOO_FAR};
use super::super::copy;
use super::tables::{Codes, MATCH, OTHER, SECOND, Shape, Tables, WHOLE};

/// The positions, and the memory they are in. Up to date only when the loop comes back.
pub(super) struct State {
    pub input: *const u8,
    /// Bit position at `input`.
    pub pos: usize,
    pub in_stop: usize,
    pub out: *mut u8,
    /// Bytes written at `out`.
    pub len: usize,
    pub out_stop: usize,
}

impl State {
    /// Whether a limit is passed.
    #[inline(always)]
    pub fn stop(&self) -> Option<Stop> {
        if self.pos > self.in_stop {
            Some(Stop::Input)
        } else if self.len > self.out_stop {
            Some(Stop::Output)
        } else {
            None
        }
    }
}

/// Decodes symbols until the end of the block or a limit. `SSSE3`: with its shuffles of bytes, for the matches that overlap themselves.
///
/// # Safety
/// - `PASS` bytes are readable at `input` from the byte of any bit position up to `in_stop`, a multiple of 8;
/// - the first `len` bytes at `out` are initialised, and `out_stop + ROOM` bytes are writable there;
/// - with `SSSE3`, the processor has it.
pub(super) unsafe fn run<const SSSE3: bool>(tables: &Tables, s: &mut State) -> Stop {
    loop {
        if let Some(stop) = s.stop() {
            return stop;
        }
        macro_rules! pass {
            ($($shape:tt)*) => {{
                #[cfg(target_arch = "x86_64")]
                let pass = if SSSE3 { pass_ssse3::<$($shape)*> } else { pass_plain::<$($shape)*> };
                #[cfg(not(target_arch = "x86_64"))]
                let pass = pass_plain::<$($shape)*>;
                pass(tables, s)
            }};
        }
        // SAFETY: the caller's promise, with the positions just checked.
        unsafe {
            let left = match tables.shape {
                Shape::Small => pass!(10, 5, false),
                Shape::Large => pass!(11, 3, true),
                Shape::Fixed => pass!(12, 3, true),
            };
            if left
                && s.pos <= s.in_stop
                && let Some(stop) = symbol(&tables.codes, s)
            {
                return stop;
            }
        }
    }
}

// Each compiled apart: the registers are few, and one function for the three shapes would keep the tables' address in memory.

/// [`pass`].
///
/// # Safety
/// As `pass`.
#[inline(never)]
unsafe fn pass_plain<const BITS: u32, const STEPS: usize, const PAIRS: bool>(tables: &Tables, s: &mut State) -> bool {
    // SAFETY: the caller's.
    unsafe { pass::<BITS, STEPS, PAIRS, false>(tables, s) }
}

/// [`pass`], with SSSE3.
///
/// # Safety
/// As `pass`, and SSSE3 is there.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "ssse3")]
#[inline(never)]
unsafe fn pass_ssse3<const BITS: u32, const STEPS: usize, const PAIRS: bool>(tables: &Tables, s: &mut State) -> bool {
    // SAFETY: the caller's.
    unsafe { pass::<BITS, STEPS, PAIRS, true>(tables, s) }
}

/// Decodes until a limit, or a symbol left to `symbol` (`true`).
///
/// The bits are in a word, the next one lowest. A refill reads 8 bytes where the bits counted end and puts them over what is there: the
/// 64 bits are then all right, though only 56 to 63 are counted. It is done after the index of the next step is taken, so no step waits
/// for it. A group is a refill and `STEPS` steps; the steps before a group's last one leave a whole index and the bits of a match, and
/// what comes after is looked at, once: when the group has used too many bits for the next index, the word is read again.
///
/// The count is a byte, which goes below 0 before it is looked at: the entry's own low byte is taken from it as it is.
///
/// # Safety
/// As `run`, with both positions within their limits.
#[inline(always)]
unsafe fn pass<const BITS: u32, const STEPS: usize, const PAIRS: bool, const SSSE3: bool>(tables: &Tables, s: &mut State) -> bool {
    // Bits a group may use for the index after it to be right.
    let limit = 64 - BITS as u8;
    let mask = (1 << BITS) - 1;
    // The steps before the last one, then a length: what is counted after a refill holds them. Two literals use `BITS` + 8 bits at most:
    // `k` bits known after the first code tell a second one of `n` bits only if there are 2^(n - k) literals of `n` bits, so n <= k + 8.
    // 12 bits are for the fixed code only, whose literals have 9 bits at most and whose lengths have 8.
    const {
        let (step, length) = if BITS == 12 {
            (18, 8)
        } else if PAIRS {
            (BITS + 8, BITS)
        } else {
            (BITS, BITS)
        };
        assert!((STEPS as u32 - 1) * step + length + 5 <= 56);
        // The index of the last step and the one of its second literal; a whole match, with 13 more bits.
        assert!((STEPS as u32 - 1) * step + BITS + 13 <= 64);
        // The literals are written out below.
        assert!(STEPS == 3 || STEPS == 5);
    };
    // SAFETY: reads of the input start at `in_stop` + 7 bytes at most in a group, and a match reads once more, at most 7 bytes further, 8
    // bytes each time; the word read again starts where a group ends, not further. Writes: a group starts at `out_stop` at most, writes at
    // most 7 bytes, then one match with less than 64 bytes past its end. A match starts at the first byte or after, checked. The indices
    // are masked or bytes, but those of `masks` and `lengths`, which are masked too. Copies are untyped: past a match, the bytes read may
    // never have been written, and will not count.
    unsafe {
        let last = s.input.add(s.in_stop / 8 + 7);
        let full = s.out.add(s.out_stop);
        let start = s.out;
        let mut o = start.add(s.len);
        let (mut b, mut counted, mut next, mut i);
        // From the bit position `$pos`.
        macro_rules! from {
            ($pos:expr) => {
                let pos: usize = $pos;
                b = load(s.input, pos);
                counted = 56 - (pos & 7) as u8;
                next = s.input.add(pos / 8 + 7);
                i = b as usize & mask;
            };
        }
        macro_rules! position {
            () => {
                (8 * next.offset_from_unsigned(s.input)).wrapping_sub(counted.cast_signed() as usize)
            };
        }
        macro_rules! refill {
            () => {
                b |= u64::from_le(next.cast::<u64>().read_unaligned()) << (counted & 63);
                // (63 - counted, which is 0 to 63 here)
                next = next.add((usize::from(counted) ^ 63) >> 3);
                counted |= 56;
            };
        }
        macro_rules! done {
            ($left:expr) => {
                s.pos = position!();
                s.len = o.offset_from_unsigned(start);
                return $left;
            };
        }
        // A match that may overlap itself.
        macro_rules! overlapping {
            ($at:expr, $dist:expr, $len:expr) => {
                #[cfg(target_arch = "x86_64")]
                if SSSE3 && $dist < 16 && $at >= 16 {
                    repeat(o, $dist, $len);
                } else {
                    copy::copy_match(start, $at, $dist, $len);
                }
                #[cfg(not(target_arch = "x86_64"))]
                copy::copy_match(start, $at, $dist, $len);
            };
        }
        from!(s.pos);
        'group: loop {
            if next > last || o > full {
                done!(false);
            }
            refill!();
            let least = counted - limit;
            // The literals; what comes out is the entry of something else.
            let e = 'literals: {
                macro_rules! step {
                    ($k:expr) => {
                        let e = *tables.entries.get_unchecked(i);
                        if e & MATCH != 0 {
                            if !PAIRS {
                                o = o.add($k);
                            }
                            break 'literals e;
                        }
                        let old = b as u32;
                        b = early(b >> (e & 63));
                        i = b as usize & mask;
                        counted = counted.wrapping_sub(e as u8);
                        if PAIRS {
                            *o = (e >> 8) as u8;
                            // Written in any case, and counts or not.
                            let second = *tables
                                .entries
                                .get_unchecked((old >> (e >> 16 & 31)) as usize & ((1 << SECOND) - 1));
                            *o.add(1) = (second >> 8) as u8;
                            o = o.add((e >> 24) as usize);
                        } else {
                            *o.add($k) = (e >> 8) as u8;
                        }
                    };
                }
                step!(0);
                step!(1);
                step!(2);
                if STEPS == 5 {
                    step!(3);
                    step!(4);
                }
                if !PAIRS {
                    o = o.add(STEPS);
                }
                if counted.cast_signed() < least.cast_signed() {
                    from!(position!());
                }
                continue 'group;
            };
            if e & OTHER != 0 {
                done!(true);
            }
            let used = e as u8;
            let old = b as u32 & *tables.masks.get_unchecked(usize::from(used & 31));
            let at = o.offset_from_unsigned(start);
            if e & WHOLE != 0 {
                let more = *tables.more.get_unchecked(i);
                let dist = ((old >> (more & 31)) + (more >> 16)) as usize;
                let len = (more >> 8 & 255) as usize;
                if dist > at {
                    // `symbol` finds it again.
                    done!(true);
                }
                b = early(b >> (used & 63));
                i = b as usize & mask;
                counted = counted.wrapping_sub(used);
                if dist >= len {
                    std::ptr::copy(o.sub(dist), o, 16);
                } else {
                    overlapping!(at, dist, len);
                }
                o = o.add(len);
                if counted.cast_signed() < least.cast_signed() {
                    from!(position!());
                }
                continue 'group;
            }
            let length = *tables.lengths.get_unchecked((e >> 8) as usize & 31);
            let len = ((old >> (u32::from(used).wrapping_sub(length) & 31)) + (length >> 8)) as usize;
            // The distance, by the bits after a refill of its own.
            b >>= used & 63;
            counted = counted.wrapping_sub(used);
            refill!();
            let d = *tables.distances.get_unchecked(b as usize & 255);
            let far = d as u8;
            let old = b as u32 & *tables.masks.get_unchecked(usize::from(far & 31));
            let dist = ((old >> (d >> 8 & 31)) + (d >> 16)) as usize;
            // (0: a longer code, or none)
            if dist.wrapping_sub(1) >= at {
                // `symbol` finds the whole match again.
                s.pos = position!() - usize::from(used);
                s.len = at;
                return true;
            }
            b = early(b >> (far & 63));
            i = b as usize & mask;
            counted = counted.wrapping_sub(far);
            if dist >= len {
                let from = o.sub(dist);
                std::ptr::copy(from, o, 32);
                let mut done = 32;
                while done < len {
                    std::ptr::copy(from.add(done), o.add(done), 32);
                    done += 32;
                }
            } else {
                overlapping!(at, dist, len);
            }
            o = o.add(len);
        }
    }
}

/// Row `d`: the places, in the last 16 bytes, of the last `d` ones over and over; then the largest multiple of `d` in 16.
#[cfg(target_arch = "x86_64")]
static PERIODS: ([[u8; 16]; 16], [u8; 16]) = {
    let (mut t, mut steps) = ([[0; 16]; 16], [16; 16]);
    let mut d = 1;
    while d < 16 {
        let mut i = 0;
        while i < 16 {
            t[d][i] = (16 - d + i % d) as u8;
            i += 1;
        }
        steps[d] = (16 - 16 % d) as u8;
        d += 1;
    }
    (t, steps)
};

/// Copies a match that starts `dist` bytes before, 1 to 15.
///
/// # Safety
/// 16 bytes written before `to`, `len + 64` writable from there; SSSE3 is there.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn repeat(to: *mut u8, dist: usize, len: usize) {
    use std::arch::x86_64::*;
    // SAFETY: the caller's; the last write starts before `to + len`.
    unsafe {
        let last = _mm_loadu_si128(to.sub(16).cast());
        let v = _mm_shuffle_epi8(last, _mm_loadu_si128(PERIODS.0[dist & 15].as_ptr().cast()));
        let step = usize::from(PERIODS.1[dist & 15]);
        let mut done = 0;
        while done < len {
            _mm_storeu_si128(to.add(done).cast(), v);
            done += step;
        }
    }
}

/// Decodes one symbol, whatever it is.
///
/// # Safety
/// As `run`, with `pos` at most at `in_stop` and room for one match after `len`.
#[cold]
#[inline(never)]
pub(super) unsafe fn symbol(codes: &Codes, s: &mut State) -> Option<Stop> {
    // SAFETY: the caller's promise.
    let bits = unsafe { load(s.input, s.pos) };
    let Some((symbol, n)) = codes.symbol(bits) else {
        s.pos += 1;
        return Some(Stop::Corrupt(NO_SYMBOL));
    };
    s.pos += n as usize;
    if symbol < 256 {
        // SAFETY: room after `len`.
        unsafe { *s.out.add(s.len) = symbol as u8 };
        s.len += 1;
        return None;
    }
    if symbol == 256 {
        return Some(Stop::Block);
    }
    let Some(&(base, extra)) = LENGTHS.get(symbol as usize - 257) else {
        return Some(Stop::Corrupt(NO_SYMBOL));
    };
    // Length symbol, extra bits, distance symbol, extra bits: at most 15 + 5 + 15 + 13 = 48 of the 57 bits.
    let len = base as usize + (bits >> n) as usize % (1 << extra);
    let bits = bits >> (n + extra as u32);
    s.pos += extra as usize;
    let Some((cell, n)) = codes.distance(bits) else {
        s.pos += 1;
        return Some(Stop::Corrupt(NO_DISTANCE));
    };
    let (extra, base) = (cell & 63, (cell >> 16) as usize);
    s.pos += (n + extra) as usize;
    if base == 0 {
        return Some(Stop::Corrupt(NO_DISTANCE));
    }
    let dist = base + (bits >> n) as usize % (1 << extra);
    if dist > s.len {
        return Some(Stop::Corrupt(TOO_FAR));
    }
    // SAFETY: `1 <= dist <= len`, and `ROOM` holds the longest match after a group.
    unsafe { copy::copy_match(s.out, s.len, dist, len) };
    s.len += len;
    None
}
