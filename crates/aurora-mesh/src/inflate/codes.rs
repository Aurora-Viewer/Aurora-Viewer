//! Prefix codes of a block, and the tables the symbol loop reads.
//!
//! **One entry for a whole match.** The main table is indexed by the next `bits` bits. When a match has its length code, its length's
//! extra bits and its distance code all within those bits, one entry describes the whole match: only the distance's extra bits are left
//! to read, and the entry says where they are. So a literal and a usual match are the same step for the loop, and nothing has to be
//! predicted between them.
//!
//! **Two literals in one step.** After a literal's code, the bits left in the index start the next code. They are rarely enough to know
//! the next symbol, but often enough to know that it is a literal and *how long its code is*: canonical codes of one length are
//! neighbours, so the first 3 or 4 bits usually tell. The step then uses the bits of both codes at once, and reads the second literal
//! with a second look at the table that no other step waits for. On the measured sections a step decodes 1.3 to 1.5 symbols. Finding
//! these literals while the table is built only pays with vectors (`avx2::pairs`); the fixed code always has them.
//!
//! An entry is in three arrays:
//!
//! | field | literal | match | slow |
//! |---|---|---|---|
//! | `used`: all the bits of the step | code, or two codes | codes + every extra bit | 0 |
//! | `first` | `PAIR` + bits of the first code, or `ALONE` | `ALONE` | length symbol: bits before the distance's code |
//! | cell, byte 0, `skip`: bits before the distance's extra bits | code | codes + length's extra bits | code |
//! | cell, byte 1, `more`: length - 1 | 0 | 2 to 31 | 63 |
//! | cell, bytes 2-3, `base` | the literal | smallest distance - 1 | what it is: length symbol - 257, `END`, `LONG`, `INVALID` |
//!
//! The extra bits of the distance are the bits `skip..used`, so `distance - 1 = base + (next `used` bits >> skip)`. A slow entry has
//! `distance < length`, as a match that overlaps itself has: one test finds both.
//!
//! **Building** is done as `canon` explains: one entry per symbol, then the repetitions.

use super::canon::{self, Canon, LENGTHS, complete, double};

/// Largest index of the main table.
pub(super) const MAIN_MAX: u32 = 12;
/// Largest index of the distance table.
pub(super) const DIST_MAX: u32 = 8;
/// The most bits a step may use, so that two steps after a load of 57 bits leave a full index (see `chain`). `join` checks it for the
/// matches; two literals use at most `MAIN_MAX + 8` bits, as `avx2::next_lengths` explains.
pub(super) const STEP_MAX: u32 = (57 - MAIN_MAX) / 2;
/// The longest match a cell holds: what the loop copies without a test.
pub(super) const INLINE: usize = 32;

/// Kinds of slow cells, after the 29 length symbols.
pub(super) const END: u32 = 32;
pub(super) const LONG: u32 = 33;
pub(super) const INVALID: u32 = 34;

const fn slow(kind: u32, code_bits: u32) -> u32 {
    kind << 16 | 63 << 8 | code_bits
}

/// A code longer than the index. Byte 0 is what `used` holds while the table is built.
const TOO_LONG: u32 = slow(LONG, IS_SLOW as u32);

/// `first` of the entries without a second literal: the shift by 63 gives 0, whose cell is read for nothing.
pub(super) const ALONE: u8 = 63;
/// Added in `first` when there is one.
pub(super) const PAIR: u8 = 64;

/// While the table is built, `used` tells the kinds of entries: these are added to it. A slow entry then has its `first` there.
pub(super) const IS_MATCH: u8 = 32;
const IS_SLOW: u8 = 64;

/// A distance symbol whose code has `n` bits: byte 0, `used`, with its extra bits; byte 1, `skip`, without; bytes 2-3, `base`, the smallest
/// distance - 1. `used = 0` marks what the distance table cannot tell (`no_dist`).
pub(super) const fn dist_cell(symbol: u32, n: u32) -> u32 {
    // RFC 1951's table in closed form.
    let (extra, head) = if symbol < 4 {
        (0, symbol)
    } else {
        (symbol / 2 - 1, 2 | symbol & 1)
    };
    (head << extra) << 16 | n << 8 | (n + extra)
}
/// For `LONG` or `INVALID`: a `skip` too large for every use.
const fn no_dist(kind: u32) -> u32 {
    kind << 16 | 63 << 8
}

/// The distance cells without the code's length.
static DIST_CELLS: [u32; 32] = {
    let mut t = [0; 32];
    let mut s = 0;
    while s < 32 {
        t[s] = dist_cell(s as u32, 0);
        s += 1;
    }
    t
};

const MAIN: usize = 1 << MAIN_MAX;
const MASK: usize = MAIN - 1;

/// The codes of a block, ready for the symbol loop.
#[repr(C, align(64))]
pub(super) struct Codes {
    /// The margin: a load of 32 bytes from a cell's literal must stay in the struct, and what must not be written goes to index `MAIN`.
    pub cells: [u32; MAIN + 8],
    pub used: [u8; MAIN + 32],
    pub first: [u8; MAIN],
    /// Memory of the build.
    #[cfg(target_arch = "x86_64")]
    nodes: [u8; MAIN],
    pub bits: u32,
    /// `(1 << bits) - 1`.
    pub mask: usize,
    /// One cell more, for what must not be written.
    pub dist: [u32; (1 << DIST_MAX) + 1],
    pub dist_bits: u32,
    pub dist_mask: usize,
    /// For the codes longer than the tables' indices.
    pub main_order: Order,
    pub dist_order: Order,
}

/// A code in canonical order: symbols by code length, then value.
pub(super) struct Order {
    /// First code of each length, left-aligned on 16 bits, and the end of the last one.
    first: [u32; 17],
    /// Index in `symbols` of the first symbol of each length.
    start: [u16; 17],
    symbols: [u16; 288],
}

impl Order {
    const EMPTY: Order = Order {
        first: [0; 17],
        start: [0; 17],
        symbols: [0; 288],
    };

    /// The symbol whose code, longer than `min`, starts the bits `v`, and the code's length.
    pub fn find(&self, v: u64, min: u32) -> Option<(u32, u32)> {
        let code = (v as u16).reverse_bits() as u32;
        let n = (min as usize + 1..16).find(|&n| code < self.first[n + 1])?;
        let rank = (code.wrapping_sub(self.first[n]) & 0xffff) >> (16 - n);
        Some((*self.symbols.get(self.start[n] as usize + rank as usize)? as u32, n as u32))
    }

    /// Fills the order for the codes longer than `min` (only needed when a code is longer than its table's index).
    fn sort<const N: usize>(&mut self, lens: &[u8; N], codes: &[u16], counts: &[u32; 16], first: &[u32; 17], min: u32) {
        self.first = *first;
        for n in 1..16 {
            self.start[n + 1] = self.start[n] + counts[n] as u16;
        }
        // Few codes are that long: they are listed first, without a branch to predict.
        let (mut list, mut count) = ([0u16; N], 0);
        for (symbol, &n) in lens.iter().enumerate() {
            list[count] = symbol as u16;
            count += (n as u32 > min) as usize;
        }
        for &symbol in &list[..count] {
            let n = lens[symbol as usize] as usize & 15;
            let rank = (codes[symbol as usize] as u32).wrapping_sub(self.first[n]) >> (16 - n);
            let at = self.start[n] as usize + rank as usize;
            if let Some(slot) = self.symbols.get_mut(at) {
                *slot = symbol;
            }
        }
    }
}

/// `used` and `first` of an entry without a second literal, from its mark.
#[inline(always)]
fn unmark(used: u8) -> (u8, u8) {
    let slow = if used >= IS_SLOW { 255u8 } else { 0 };
    ((used % IS_MATCH) & !slow, (used & slow) | (ALONE & !slow))
}

/// How to build the main table.
pub(super) struct Plan {
    /// Bits of its index, 9 to `MAIN_MAX`.
    pub bits: u32,
    /// Whether to look for second literals, with AVX2 only.
    pub pairs: bool,
}

impl Codes {
    pub const fn empty() -> Self {
        Codes {
            cells: [0; MAIN + 8],
            used: [0; MAIN + 32],
            first: [ALONE; MAIN],
            bits: 1,
            mask: 1,
            #[cfg(target_arch = "x86_64")]
            nodes: [0; MAIN],
            dist: [0; (1 << DIST_MAX) + 1],
            dist_bits: 1,
            dist_mask: 1,
            main_order: Order::EMPTY,
            dist_order: Order::EMPTY,
        }
    }

    /// The tables of the code lengths read from a block's header: `lens` holds `literals` lengths, then those of the distances, then zeros.
    #[inline(always)]
    pub fn build<const WIDE: bool>(&mut self, lens: &[u8; 512], literals: usize, plan: Plan) -> Result<(), &'static str> {
        let canon = Canon::new::<WIDE>(lens, literals)?;
        let (lit_lens, codes) = (&canon.lens, canon.codes.as_flattened());

        // The empty table. The arrays below keep the work in plain loops, which the compiler turns into vectors.
        let bits = plan.bits.clamp(9, MAIN_MAX);
        let size = 1usize << bits;
        (self.bits, self.mask) = (bits, size - 1);
        self.cells[..size].fill(0);
        self.used[..size].fill(0);

        let mut places = [0u16; 288];
        for (place, (&code, &n)) in places.iter_mut().zip(codes.iter().zip(lit_lens)) {
            *place = canon::place(code, n, size);
        }

        // The literals.
        let mut cells = [0u32; 256];
        for (symbol, (cell, &n)) in cells.iter_mut().zip(lit_lens).enumerate() {
            let n = n as u32;
            *cell = if n > bits { TOO_LONG } else { (symbol as u32) << 16 | n };
        }
        for (&at, &cell) in places.iter().zip(&cells) {
            self.cells[at as usize & (2 * MAIN - 1)] = cell;
            self.used[at as usize & (2 * MAIN - 1)] = cell as u8;
        }
        let (end, at) = (lit_lens[256] as u32, places[256] as usize);
        (self.cells[at], self.used[at]) = (if end > bits { TOO_LONG } else { slow(END, end) }, IS_SLOW);
        if canon.counts.iter().sum::<u32>() == 1 {
            // Only an end-of-block code: the other value of its bit means nothing.
            (self.cells[1], self.used[1]) = (slow(INVALID, 1), IS_SLOW);
        }

        // The distances' table, of 8 cells at least: `join` reads them by 8.
        let dist_bits = canon.dist_max.clamp(3, DIST_MAX);
        (self.dist_bits, self.dist_mask) = (dist_bits, (1 << dist_bits) - 1);
        self.dist[..1 << dist_bits].fill(0);
        if canon.dist_max < 2 {
            // No code, or one of one bit: the other values are invalid.
            (self.dist[0], self.dist[1]) = (no_dist(INVALID), no_dist(INVALID));
        }
        for ((&code, &n), &cell) in canon.dist_codes.iter().zip(&canon.dist_lens).zip(&DIST_CELLS) {
            let at = canon::place(code, n, 1 << dist_bits) as usize;
            let n = n as u32;
            self.dist[at] = if n > dist_bits { no_dist(LONG) } else { cell + n * 0x101 };
        }
        complete::<WIDE, _>(&mut self.dist[..1 << dist_bits], 0, dist_bits, 0);

        // The lengths, joined to the distances.
        let shortest = (1..16).find(|&n| canon.dist_counts[n as usize] > 0).unwrap_or(16);
        for symbol in 0..29 {
            let n = lit_lens[257 + symbol];
            if n > 0 {
                self.join(places[257 + symbol] as usize, n as u32, symbol, shortest);
            }
        }
        // Every other entry repeats one of these.
        let from = (1..16).find(|&n| canon.counts[n as usize] > 0).unwrap_or(1).min(bits);
        complete::<WIDE, _>(&mut self.cells, from, bits, 0);
        let pairs = WIDE && plan.pairs;
        #[cfg(target_arch = "x86_64")]
        if pairs {
            let (used, first) = (&mut self.used[..size], &mut self.first[..size]);
            // SAFETY: `WIDE` is only true when AVX2 was detected.
            unsafe { super::avx2::pairs(&canon, bits, used, first, &mut self.nodes[..size]) };
        }
        if !pairs {
            (from..bits).for_each(|level| double(&mut self.used[..size], level, 0));
            for (used, first) in self.used[..size].iter_mut().zip(&mut self.first[..size]) {
                (*used, *first) = unmark(*used);
            }
        }

        if canon.max > bits {
            self.main_order.sort(lit_lens, codes, &canon.counts, &canon.first, bits);
        }
        if canon.dist_max > dist_bits {
            self.dist_order.sort(
                &canon.dist_lens,
                &canon.dist_codes,
                &canon.dist_counts,
                &canon.dist_first,
                dist_bits,
            );
        }
        Ok(())
    }

    /// Writes the first entry of a length symbol, or every entry of the whole matches that start with it when the `shortest` distance
    /// code fits. The symbol's code, of `n` bits, is `code` from the low bit.
    #[inline(always)]
    fn join(&mut self, code: usize, n: u32, symbol: usize, shortest: u32) {
        let (bits, mask) = (self.bits, self.mask & MASK);
        let (base, extra) = LENGTHS[symbol];
        let (base, extra) = (base as usize, extra as u32);
        let k = n + extra;
        if k + shortest > bits || base > INLINE {
            (self.cells[code & mask], self.used[code & mask]) =
                (if n > bits { TOO_LONG } else { slow(symbol as u32, n) }, IS_SLOW + k as u8);
            return;
        }
        // Both limits are tested at once: `spare` takes the fields `used` and `skip` over 127 when they are too large, and the top bits
        // of their bytes are then set.
        let spare = (127 - bits) << 8 | (127 - STEP_MAX);
        for x in 0..1usize << extra {
            let len = base + x;
            let (code, k) = (code | x << n, k & 15);
            let (head, spare) = ((len as u32 - 1) << 8 | k, if len <= INLINE { spare } else { 0x80 });
            // The bits left of the index, by the distances' table. Always by 8: when there are fewer, the same entries are written again.
            for i in (0..1usize << (bits - k)).step_by(8) {
                let from = i & self.dist_mask & !7;
                let Some(distances) = self.dist[from..].first_chunk::<8>() else {
                    return;
                };
                let (mut cells, mut used) = ([0; 8], [0; 8]);
                for ((cell, used), &d) in cells.iter_mut().zip(&mut used).zip(distances) {
                    let fits = (d + k * 0x101).wrapping_add(spare) & 0x8080 == 0;
                    // `head` and the distance's `skip` and `base`.
                    *cell = if fits {
                        (d & 0xffff_0000) + (d >> 8 & 63) + head
                    } else {
                        slow(symbol as u32, n)
                    };
                    *used = if fits { (d & 63) + k + IS_MATCH as u32 } else { IS_SLOW as u32 + k };
                }
                for j in 0..8 {
                    let at = (code | (i + j) << k) & mask;
                    (self.cells[at], self.used[at]) = (cells[j], used[j] as u8);
                }
            }
        }
    }
}

/// The code of the fixed blocks, made at compile time: RFC 1951 gives its lengths.
pub(super) static FIXED: Codes = {
    let mut codes = Codes::empty();
    codes.bits = MAIN_MAX;
    codes.mask = MASK;
    codes.dist_bits = 5;
    codes.dist_mask = 31;
    let mut i = 0;
    while i < 32 {
        let symbol = (i as u32).reverse_bits() >> 27;
        codes.dist[i] = if symbol < 30 { dist_cell(symbol, 5) } else { no_dist(INVALID) };
        i += 1;
    }
    let mut i = 0;
    while i < MAIN {
        let (symbol, n) = fixed_symbol(i as u32);
        if symbol < 256 {
            codes.cells[i] = symbol << 16 | n;
            codes.used[i] = n as u8;
            // The next code, if every value of the bits not known gives a literal of the same length.
            let known = MAIN_MAX - n;
            let (low, high) = (fixed_symbol(i as u32 >> n), fixed_symbol(i as u32 >> n | 0xffff << known));
            if low.1 == high.1 && low.0 < 256 && high.0 < 256 {
                codes.used[i] += low.1 as u8;
                codes.first[i] = PAIR + n as u8;
            }
        } else if symbol == 256 {
            codes.cells[i] = slow(END, n);
        } else if symbol > 285 {
            codes.cells[i] = slow(INVALID, n);
        } else {
            let (base, extra) = LENGTHS[symbol as usize - 257];
            let k = n + extra as u32;
            let len = base as u32 + (i as u32 >> n & ((1 << extra) - 1));
            let d = codes.dist[i >> k & 31];
            let used = (d & 63) + k;
            codes.cells[i] = if k + 5 > MAIN_MAX || d & 63 == 0 || used > STEP_MAX || len > INLINE as u32 {
                codes.first[i] = k as u8;
                slow(symbol - 257, n)
            } else {
                codes.used[i] = used as u8;
                (d & 0xffff_0000) + ((len - 1) << 8) + k + 5
            };
        }
        i += 1;
    }
    codes
};

/// The symbol of the fixed code that starts the bits `v`, and its length. 7-bit codes come first, then the 8-bit ones, then the 9-bit ones.
const fn fixed_symbol(v: u32) -> (u32, u32) {
    let top = v.reverse_bits() >> 23;
    if top < 0b0011000 << 2 {
        (256 + (top >> 2), 7)
    } else if top < 0b11000000 << 1 {
        ((top >> 1) - 0b00110000, 8)
    } else if top < 0b11001000 << 1 {
        (280 + (top >> 1) - 0b11000000, 8)
    } else {
        (144 + top - 0b110010000, 9)
    }
}
