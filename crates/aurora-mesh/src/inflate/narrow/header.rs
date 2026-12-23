//! The header of a dynamic block with SSSE3: the code lengths of its two codes, themselves coded. Without it, `lengths` does it.
//!
//! A header has about 240 symbols, nine in ten of them plain lengths of 3 or 4 bits. A step takes two of them when they fit in the 8 bits
//! of the index. As in `steps`, a step waits for nothing but its index: the refill, the extra bits and the writes are beside that chain. No
//! branch either: which symbols repeat is not predictable. The steps go four by four, and the group in which the lengths end is done again
//! symbol by symbol.

use super::super::bits::{Window, early, load};
use super::super::lengths::{ORDER, REVERSED};
use super::{LENS, ssse3};
use std::hint::select_unpredictable;

// Bytes a group of steps may touch: it starts before the last length, and a step adds at most 138.
const _: () = assert!(316 + 4 * 138 + 8 <= LENS);

/// Extra bits and least number of times of the symbols from 16: the last length again, zeros, more zeros.
const REPEATS: [(u32, u32); 3] = [(2, 3), (3, 3), (7, 11)];

/// "Repeat the last length", in a cell.
const LAST: u32 = 1 << 15;

static MASKS: [u32; 16] = {
    let mut t = [0; 16];
    let mut i = 0;
    while i < 16 {
        t[i] = (1 << i) - 1;
        i += 1;
    }
    t
};

/// The code length code by its next 8 bits.
#[repr(C, align(64))]
pub(super) struct Table {
    /// What a step does:
    /// - byte 0: the bits used, extra ones included;
    /// - byte 1: those before the extra ones; bit 7 is `LAST` (a shift ignores it);
    /// - bytes 2 and 3, low halves: the first length, and the second one or the first again;
    /// - byte 2, high half: how many lengths, without what the extra bits add.
    pub cells: [u32; 256],
    /// The first symbol alone: 8 times it, and the bits of its code.
    pub ones: [u8; 256],
}

/// `v` holds the lengths sent, 3 bits each, then zeros.
#[target_feature(enable = "ssse3")]
#[inline]
fn table(v: u64) -> Result<Table, &'static str> {
    let mut lens = [0u8; 19];
    // Eight counters in a word, a byte each.
    let mut counts = 0u64;
    for (i, &symbol) in ORDER.iter().enumerate() {
        let n = v >> (3 * i) & 7;
        lens[symbol as usize] = n as u8;
        counts += 1 << (8 * n);
    }
    let (mut next, mut code) = (0u64, 0u64);
    for n in 1..8 {
        next |= (code & 127) << (8 * n);
        code += (counts >> (8 * n) & 255) << (7 - n);
    }
    let mut t = Table {
        cells: [0; 256],
        ones: [0; 256],
    };
    if code == 0 {
        // Not refused here by the reference: its table reads every length as a zero of one bit.
        t.ones.fill(1);
        lens = [0; 19];
    } else if code != 128 {
        return Err("invalid code lengths code");
    }
    let mut firsts = [0u8; 4];
    for (symbol, &n) in lens.iter().enumerate() {
        let n = n as u32 & 7;
        // The absent ones all write entry 128, which is written again below, and move a counter that is not read.
        let at = REVERSED[(next >> (8 * n) & 127) as usize] as usize;
        next = next.wrapping_add((128u64 >> n & 127) << (8 * n));
        t.ones[if n == 0 { 128 } else { at }] = (symbol as u32 * 8 + n) as u8;
        firsts[symbol.saturating_sub(15)] = at as u8;
    }

    ssse3::cells(&mut t);
    // The repetitions, over them.
    for (k, (extra, times)) in REPEATS.into_iter().enumerate() {
        let n = lens[16 + k] as u32;
        if n > 0 {
            let cell = times << 20 | if k == 0 { LAST } else { 0 } | n << 8 | (n + extra);
            let mut i = firsts[1 + k] as usize;
            while i < 256 {
                t.cells[i] = cell;
                i += 1 << n;
            }
        }
    }
    Ok(t)
}

/// Reads the header after the block's type: the lengths of the literal and length code, then those of the distance code, then zeros, into
/// `all`, which holds zeros where they may be. Returns the number of the first ones. When the input ends too early the result means
/// nothing: the caller looks at the window.
#[target_feature(enable = "ssse3")]
pub(super) fn read(w: &mut Window, all: &mut [u8; LENS]) -> Result<usize, &'static str> {
    let v = w.peek();
    let literals = (v & 31) as usize + 257;
    let distances = (v >> 5 & 31) as usize + 1;
    let sent = (v >> 10 & 15) as u32 + 4;
    w.pos += 14;
    if literals > 286 || distances > 30 {
        return Err("too many length or distance symbols");
    }
    let v = w.peek() & ((1 << (3 * sent)) - 1);
    w.pos += 3 * sent as usize;
    let table = table(v)?;

    let total = literals + distances;
    let to = all.as_mut_ptr();
    let mut n = 0;
    // Eight times the last length. The first group cannot start by a repetition of it: it is done symbol by symbol.
    let mut last = 0u64;
    let first = table.ones[w.peek() as usize & 255];
    if first >> 3 == 16 {
        w.pos += (first & 7) as usize + 2;
        return Err("repeat of a code length before the first one");
    }
    'window: loop {
        if w.pos > w.stop && !w.advance() {
            return Err("truncated");
        }
        // The next bits, how many are counted, and the next byte to read: as in `steps`.
        let base = w.base();
        // SAFETY: `pos <= stop`.
        let mut b = unsafe { load(base, w.pos) };
        let mut counted = 56 - (w.pos & 7);
        let mut byte = w.pos / 8 + 7;
        loop {
            // Four steps use 56 bits at most: 8 are left of the 64 for the index after them, so it does not wait for the refill.
            let mut at = b as usize & 255;
            // SAFETY: the window has `PASS` bytes from the byte of `w.pos`, which is at `stop` at most; `byte` is at most 7 further.
            b |= unsafe { u64::from_le(base.add(byte).cast::<u64>().read_unaligned()) } << counted;
            byte += (63 - counted) >> 3;
            counted |= 56;
            let (start, mut m, mut l) = (b, n, last);
            // A macro, not a closure: the state must stay in registers.
            macro_rules! step {
                () => {
                    let e = table.cells[at];
                    let old = b as u32;
                    b = early(b >> (e & 63));
                    at = b as usize & 255;
                    counted -= (e & 63) as usize;
                    let extra = (old & MASKS[e as usize & 15]) >> (e >> 8 & 31);
                    let word = select_unpredictable(e & LAST != 0, l, (e >> 16 & 0xf0f) as u64);
                    // Longer runs are runs of zeros: eight at least are written, and a write before went at most seven past `m`.
                    // SAFETY: `m` is below 316 at the start of a group, and a step adds at most 138: see the assertion on `LENS`.
                    unsafe { to.add(m).cast::<u64>().write_unaligned(word) };
                    l = (word >> 8 & 255) * 0x0101_0101_0101_0101;
                    m += (e >> 20 & 15) as usize + extra as usize;
                };
            }
            step!();
            step!();
            step!();
            step!();
            let _ = at;
            if m < total {
                (n, last) = (m, l);
                w.pos = 8 * byte - counted;
                if w.pos > w.stop {
                    continue 'window;
                }
                continue;
            }
            b = start;
            while n < total {
                let one = table.ones[b as usize & 255];
                let (symbol, bits) = (one as u32 >> 3, one as u32 & 7);
                b >>= bits;
                w.pos += bits as usize;
                let mut times = 1;
                if symbol < 16 {
                    last = symbol as u64 * 0x0101_0101_0101_0101;
                } else {
                    let (extra, least) = REPEATS[(symbol as usize - 16).min(2)];
                    if symbol > 16 {
                        last = 0;
                    }
                    times = least as usize + (b as usize & ((1 << extra) - 1));
                    b >>= extra;
                    w.pos += extra as usize;
                }
                // SAFETY: `n < total`.
                unsafe { to.add(n).cast::<u64>().write_unaligned(last) };
                n += times;
            }
            break 'window;
        }
    }
    if n > total {
        return Err("repeat past the last code length");
    }
    // The steps after the last one wrote there; `Tables::build` reads 32 lengths of distances whatever their number.
    all[total..total + 32].fill(0);
    Ok(literals)
}
