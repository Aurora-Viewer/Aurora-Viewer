//! The header of a dynamic block: the code lengths of its two codes, themselves coded.

use super::bits::{self, Window};
use std::hint::select_unpredictable;

/// Order in which the lengths of the code length code are sent (RFC 1951).
pub(super) const ORDER: [u8; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

/// "Repeat the last length", in a cell.
const REPEAT: u32 = 1 << 15;

/// A cell of the code length table (7 bits of index), read by its bytes:
/// - 0: `used`, the bits of the code and of the repetition's extra bits;
/// - 1: `skip`, those of the code; bit 7 is `REPEAT` (a shift ignores it);
/// - 2: the length sent, and from bit 4 how many times (3 or 11 for the repetitions, whose extra bits add to it);
/// - 3: the last length sent: the same, or a second one when the next code is a plain length that fits in the 7 bits too.
const fn cell(symbol: u32, n: u32) -> u32 {
    let (extra, times, value) = match symbol {
        16 => (2, 3, 0),
        17 => (3, 3, 0),
        18 => (7, 11, 0),
        s => (0, 1, s),
    };
    value << 24 | times << 20 | value << 16 | if symbol == 16 { REPEAT } else { 0 } | n << 8 | (n + extra)
}

/// The cells without the code's length: 257 times it is to be added.
static CELLS: [u32; 19] = {
    let mut t = [0; 19];
    let mut s = 0;
    while s < 19 {
        t[s] = cell(s as u32, 0);
        s += 1;
    }
    t
};

/// 7 bits the other way round.
pub(super) const REVERSED: [u8; 128] = {
    let mut t = [0; 128];
    let mut i = 0;
    while i < 128 {
        t[i] = (i as u8).reverse_bits() >> 1;
        i += 1;
    }
    t
};

/// The table of the code length code, and the same with pairs of plain lengths. `v` holds the lengths sent, 3 bits each, then zeros.
#[inline(always)]
fn tables(v: u64) -> Result<([u32; 129], [u32; 128]), &'static str> {
    let mut lens = [0u8; 19];
    for (i, &symbol) in ORDER.iter().enumerate() {
        lens[symbol as usize] = (v >> (3 * i) & 7) as u8;
    }
    // Eight counters in a word, a byte each: no trip through memory.
    let counts = lens.iter().fold(0u64, |c, &n| c + (1 << (8 * n)));
    let (mut next, mut code) = (0u64, 0u64);
    for n in 1..8 {
        next |= (code & 127) << (8 * n);
        code += (counts >> (8 * n) & 255) << (7 - n);
    }
    if code != 128 {
        // No code at all is not refused here by the reference: its table reads every length as a zero of one bit.
        return if code == 0 {
            Ok(([cell(0, 1); 129], [cell(0, 1); 128]))
        } else {
            Err("invalid code lengths code")
        };
    }
    let mut table = [0u32; 129];
    for (&cell, &n) in CELLS.iter().zip(&lens) {
        let n = n as u32 & 7;
        let at = REVERSED[(next >> (8 * n) & 127) as usize] as usize;
        // Byte 0 stands for the absent symbols: it must stay as it is, or it would carry into byte 1.
        next += (128u64 >> n) << (8 * n) & !255;
        table[if n == 0 { 128 } else { at }] = cell + n * 0x101;
    }
    for level in 0..7 {
        let (low, high) = table.split_at_mut(1 << level);
        for (h, &l) in high[..low.len()].iter_mut().zip(low.iter()) {
            *h = if *h == 0 { l } else { *h };
        }
    }
    let mut pairs = [0u32; 128];
    for (i, pair) in pairs.iter_mut().enumerate() {
        let one = table[i];
        let two = table[i >> (one & 7)];
        // Plain lengths have `used == skip` and once; the second's code must be among the 7 bits known.
        let plain = (one >> 20 & 15 == 1) & (two >> 20 & 15 == 1) & ((one & 63) + (two & 63) <= 7);
        let both = (one & 0xff_ffff) + (two & 63) * 0x101 + (1 << 20) + (two & 0xff00_0000);
        *pair = if plain { both } else { one };
    }
    Ok((table, pairs))
}

/// Reads the header after the block's type: the lengths of the literal and length code, then those of the distance code, into `all`,
/// which holds zeros and keeps them after. Returns the number of the first ones. When the input ends too early the result means nothing:
/// the caller looks at the window.
#[inline(always)]
pub(super) fn read(w: &mut Window, all: &mut [u8; 512]) -> Result<usize, &'static str> {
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
    let (singles, pairs) = tables(v)?;
    let first = singles[w.peek() as usize & 127];
    if first & REPEAT != 0 {
        w.pos += (first & 63) as usize;
        return Err("repeat of a code length before the first one");
    }

    let total = literals + distances;
    let (mut n, mut last) = (0, 0u64);
    while n < total {
        if w.pos > w.stop && !w.advance() {
            return Err("truncated");
        }
        // The three views of `chain`: a step uses 14 bits at most, and 16 steps and a load stay within the window's `PASS` bytes.
        const _: () = assert!(16 * 14 / 8 + 8 < bits::PASS);
        let (base, mut p) = (w.base(), w.pos);
        // SAFETY: `pos <= stop`.
        let mut far = unsafe { bits::load(base, p) };
        let (mut near, mut now) = (far, far);
        // The last length must not be read as the first of a pair. Known by a branch (always the same but once), not by a choice in each
        // step: the steps would wait for the number of lengths of the one before.
        let (table, end) = if n + 1 < total {
            (&pairs, total - 1)
        } else {
            (singles.first_chunk().unwrap_or(&pairs), total)
        };
        for _ in 0..16 {
            if n >= end {
                break;
            }
            let e = table[now as usize & 127] as u64;
            // First the way to the next step; a shift takes the low 6 bits of its count by itself.
            now = bits::early(near >> (e & 63));
            let used = bits::early(e) & 63;
            let extra = near & ((1 << used) - 1);
            near = bits::early(far >> used);
            p += used as usize;
            // SAFETY: at most 16 steps after `stop`.
            far = bits::early(unsafe { bits::load(base, p) });
            let times = (e >> 20 & 15) + (extra >> (e >> 8 & 63));
            // The last length stays in a register: read back from `all`, each step would wait for the store of the one before.
            let repeat = e & REPEAT as u64 != 0;
            last = select_unpredictable(repeat, last, e >> 24);
            // Eight lengths are written each time. Those past `times` are covered by the next step, which writes as many from there on: so
            // what is 8 lengths ahead is still zero, as the longer runs want.
            let word = select_unpredictable(repeat, last * 0x0101_0101_0101_0101, e >> 16 & 0xf0f);
            all[n..n + 8].copy_from_slice(&word.to_le_bytes());
            n += times as usize;
        }
        w.pos = p;
    }
    // What the last step wrote too far.
    all[n..n + 8].fill(0);
    if n > total {
        return Err("repeat past the last code length");
    }
    Ok(literals)
}
