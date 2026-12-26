//! The tables of a block, and how they are built.
//!
//! The entry of the next bits of the input (10 to 12 of them) is one 32-bit word, `entries[i]`:
//!
//! | bits | literals | length of a match | whole match | the rest |
//! |---|---|---|---|---|
//! | 0-7: bits to skip | code, or two codes | code and extra bits | everything | 0 |
//! | 8-15 | the (first) literal | the symbol, less 257 | | 0 |
//! | 16-23 | bits of its code | 0 | 1 | 0 |
//! | 24-31 | bytes written | 128 | 128 | 192 |
//!
//! The rest is what the loop leaves to `steps::symbol`: codes longer than the index, the end of the block, invalid codes. A whole match is
//! a length of at most `INLINE` and its distance, all within the index but the distance's extra bits: `more[i]` has the place of these
//! bits (0-7), the length (8-15) and what they are added to (16-31).
//!
//! **Two literals.** After a literal's code, the bits left of the index are rarely enough to know the next symbol, but often enough to
//! know that it is a literal and how long its code is: canonical codes of one length are neighbours, the literals first. The step then
//! uses the bits of both, and reads the second one with another look at the table that nothing waits for.
//!
//! **Building.** The symbols are sorted by code length, so the codes come out in order and are reversed eight at a time. The table grows by
//! doubling: at length `n` the lower half is copied to the upper one, then the codes of `n` bits write their only entry. What they
//! write over does not matter, since the code is complete: nothing is cleared, nothing tested.

use super::super::canon::{LENGTHS, dist_extra};
use super::LENS;
#[cfg(target_arch = "x86_64")]
use super::ssse3;

/// Largest index.
const MAX_BITS: u32 = 12;
const N: usize = 1 << MAX_BITS;
/// Bits of the second literal's index.
pub(super) const SECOND: u32 = 10;
/// The longest whole match.
const INLINE: usize = 16;
/// Tables of one step apart by a few lines more than their size: loads whose addresses share their low 12 bits get in each other's way.
const APART: usize = 72;

pub(super) const MATCH: u32 = 1 << 31;
/// With `MATCH`: nothing the loop knows.
pub(super) const OTHER: u32 = 1 << 30;
pub(super) const WHOLE: u32 = 1 << 16;
const REST: u32 = MATCH | OTHER;

/// The entries of the symbols from 256, without the code's length.
static FROM_256: [u32; 32] = {
    let mut t = [REST; 32];
    let mut i = 0;
    while i < 29 {
        t[i + 1] = MATCH | (i as u32) << 8 | LENGTHS[i].1 as u32;
        i += 1;
    }
    t
};

/// The entry of a literal whose code has `n` bits, alone.
#[inline(always)]
const fn literal(symbol: u16, n: u32) -> u32 {
    1 << 24 | n << 16 | (symbol as u32) << 8 | n
}

/// The entry of a symbol whose code has `n` bits.
#[inline(always)]
fn entry(symbol: u16, n: u32) -> u32 {
    if symbol < 256 {
        return literal(symbol, n);
    }
    let e = FROM_256[symbol as usize & 31];
    if e == REST { e } else { e + n }
}

/// The shape of a block's tables. Each has a loop of its own in `steps`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Shape {
    /// 10 bits, literals one by one, no whole match: for what does not repay more.
    Small,
    /// 11 bits, two literals, whole matches.
    Large,
    /// The same with 12 bits, for the fixed code, whose tables are made once.
    Fixed,
}

impl Shape {
    pub const fn bits(self) -> u32 {
        match self {
            Shape::Small => 10,
            Shape::Large => 11,
            Shape::Fixed => 12,
        }
    }
}

#[repr(C, align(64))]
pub(super) struct Tables {
    pub entries: [u32; N + APART / 4],
    pub more: [u32; N + APART / 4],
    /// By the next 8 bits: bits 0-7 those of the code and the extra ones, 8-15 those of the code, 16-31 the smallest distance. 0: a
    /// longer code or an invalid one.
    pub distances: [u32; 256 + 8],
    /// `LENGTHS`: extra bits, then the base from bit 8.
    pub lengths: [u32; 32],
    /// `(1 << i) - 1`.
    pub masks: [u32; 32],
    /// Bytes 0 and 1 of the entries while `ssse3` builds the pairs.
    #[cfg(target_arch = "x86_64")]
    pub(super) bytes: [[u8; N + 64]; 2],
    pub codes: Codes,
    pub shape: Shape,
}

/// The two codes of a block in canonical order: enough to decode it symbol by symbol.
pub(super) struct Codes {
    pub main: Order<{ 288 + 5 * 64 }>,
    pub dist: Order<64>,
}

/// A code in canonical order: symbols by code length, then value.
pub(super) struct Order<const M: usize> {
    /// First code of each length, left-aligned on 16 bits, and the end of the last one.
    pub first: [u32; 17],
    /// Rank of the first symbol of each length, and the number of symbols.
    pub start: [u32; 17],
    /// The absent symbols go after the others.
    symbols: [u16; M],
}

/// Symbols of each length from 1 to 15 in five parts of the literals and lengths (four of 64, one of 32), then among the distances.
pub(super) type Counts = [[u8; 8]; 16];

/// The distance symbols' cells without the code's length: `n * 0x101` is to be added.
static DISTANCES: [u32; 32] = {
    let mut t = [0; 32];
    let mut s = 0;
    while s < 30 {
        let extra = dist_extra(s);
        let head = if s < 4 { s } else { 2 | s & 1 };
        t[s as usize] = ((head << extra) + 1) << 16 | extra;
        s += 1;
    }
    t
};

const REVERSED: [u8; 64] = {
    let mut t = [0; 64];
    let mut i = 0;
    while i < 64 {
        t[i] = (i as u8).reverse_bits() >> 2;
        i += 1;
    }
    t
};

/// One counter for each length and part: they do not wait for each other.
fn count(lens: &[u8; 288], dist_lens: &[u8; 32]) -> Counts {
    let mut counts = [[0; 8]; 16];
    for i in 0..64 {
        for part in 0..4 {
            counts[lens[64 * part + i] as usize & 15][part] += 1;
        }
    }
    for i in 0..32 {
        counts[lens[256 + i] as usize & 15][4] += 1;
        counts[dist_lens[i] as usize & 15][5] += 1;
    }
    counts
}

impl<const M: usize> Order<M> {
    const EMPTY: Self = Order {
        first: [0; 17],
        start: [0; 17],
        symbols: [0; M],
    };

    /// The symbol whose code starts the bits `v`, and the code's length.
    fn find(&self, v: u64) -> Option<(u32, u32)> {
        let code = (v as u16).reverse_bits() as u32;
        let n = (1..16).find(|&n| code < self.first[n + 1])?;
        let rank = self.start[n] + ((code - self.first[n]) >> (16 - n));
        Some((*self.symbols.get(rank as usize)? as u32, n as u32))
    }

    /// First codes and ranks from the number of symbols of each length. The lengths must describe a complete code; a single code of one
    /// bit, or none, is accepted too. Returns whether it is complete.
    #[inline(always)]
    fn assign(&mut self, counts: [u32; 16]) -> Result<bool, &'static str> {
        let (mut code, mut rank) = (0, 0);
        for n in 1..16 {
            (self.first[n], self.start[n]) = (code, rank);
            code += counts[n] << (16 - n);
            rank += counts[n];
        }
        (self.first[16], self.start[16]) = (code, rank);
        match code {
            65536 => Ok(true),
            c if c > 65536 => Err("over-subscribed code lengths"),
            // One code of one bit, or none.
            0 => Ok(false),
            32768 if counts[1] == 1 => Ok(false),
            _ => Err("incomplete code lengths"),
        }
    }

    /// Ranks of the codes of `n` bits.
    #[inline(always)]
    fn ranks(&self, n: u32) -> std::ops::Range<usize> {
        self.start[n as usize] as usize..self.start[n as usize + 1] as usize
    }

    /// The code of each rank, first bit lowest.
    #[inline(always)]
    fn reversed<const SSSE3: bool>(&self) -> [u16; 296] {
        #[cfg(target_arch = "x86_64")]
        if SSSE3 {
            // SAFETY: `SSSE3` is only true when it was detected.
            return unsafe { ssse3::reversed(&self.first, &self.start) };
        }
        let mut codes = [0; 296];
        for n in 1..16 {
            for (i, code) in codes[self.ranks(n)].iter_mut().enumerate() {
                *code = ((self.first[n as usize] + ((i as u32) << (16 - n))) as u16).reverse_bits();
            }
        }
        codes
    }
}

impl Codes {
    pub const EMPTY: Self = Codes {
        main: Order::EMPTY,
        dist: Order::EMPTY,
    };

    /// The codes of the lengths read from a block's header: `lens` holds `literals` lengths, at most 288, then those of the distances,
    /// then zeros. Returns the counts, and whether each code is complete.
    #[inline(always)]
    pub fn read<const SSSE3: bool>(&mut self, lens: &mut [u8; LENS], literals: usize) -> Result<(Counts, bool, bool), &'static str> {
        let mut dist_lens = [0u8; 32];
        dist_lens.copy_from_slice(&lens[literals..literals + 32]);
        lens[literals..literals + 32].fill(0);
        let lens = lens.first_chunk::<288>().expect("`LENS` is more");
        if lens[256] == 0 {
            return Err("no end-of-block code");
        }
        #[cfg(target_arch = "x86_64")]
        let each = if SSSE3 {
            // SAFETY: `SSSE3` is only true when it was detected.
            unsafe { ssse3::count(lens, &dist_lens) }
        } else {
            count(lens, &dist_lens)
        };
        #[cfg(not(target_arch = "x86_64"))]
        let each = count(lens, &dist_lens);
        let complete = self
            .main
            .assign(std::array::from_fn(|n| each[n][..5].iter().map(|&c| c as u32).sum()))?;
        let dist_complete = self.dist.assign(std::array::from_fn(|n| each[n][5] as u32))?;
        self.sort(lens, &dist_lens, &each);
        Ok((each, complete, dist_complete))
    }

    /// Finding the place of a symbol waits for the one before of the same length: that chain is cut in four, a part of the alphabet each,
    /// side by side.
    #[inline(always)]
    fn sort(&mut self, lens: &[u8; 288], dist_lens: &[u8; 32], each: &Counts) {
        let mut next = [[0u16; 16]; 5];
        for n in 1..16 {
            let mut rank = self.main.start[n] as u16;
            for (next, &count) in next.iter_mut().zip(&each[n]) {
                next[n] = rank;
                rank += count as u16;
            }
        }
        // The absent ones: out of the way.
        (0..5).for_each(|part| next[part][0] = 288 + 64 * part as u16);
        let symbols = &mut self.main.symbols;
        let mut put = |part: usize, i: usize| {
            let symbol = 64 * part + i;
            let next = &mut next[part][lens[symbol] as usize & 15];
            // SAFETY: a rank below 288, or one of the places of the 64 symbols of a part after them: `next` starts at the ranks and moves
            // once for each symbol that `each` counted.
            unsafe { *symbols.get_unchecked_mut(*next as usize) = symbol as u16 };
            *next += 1;
        };
        for i in 0..64 {
            put(0, i);
            put(1, i);
            put(2, i);
            put(3, i);
        }
        (0..32).for_each(|i| put(4, i));

        let mut next: [u32; 16] = std::array::from_fn(|n| self.dist.start[n]);
        next[0] = 32;
        for (symbol, &n) in dist_lens.iter().enumerate() {
            let next = &mut next[n as usize & 15];
            self.dist.symbols[*next as usize & 63] = symbol as u16;
            *next += 1;
        }
    }

    /// The literal or length symbol whose code starts the bits `v`, and the code's length.
    pub fn symbol(&self, v: u64) -> Option<(u32, u32)> {
        self.main.find(v)
    }

    /// The distance symbol's cell, extra bits then smallest distance from bit 16 (0: there is no such distance), and its code's length.
    pub fn distance(&self, v: u64) -> Option<(u32, u32)> {
        let (symbol, n) = self.dist.find(v)?;
        Some((DISTANCES[symbol as usize & 31], n))
    }
}

impl Tables {
    pub fn empty() -> Box<Self> {
        Box::new(Tables {
            entries: [0; N + APART / 4],
            more: [0; N + APART / 4],
            distances: [0; 256 + 8],
            lengths: std::array::from_fn(|i| LENGTHS.get(i).map_or(0, |&(base, extra)| (base as u32) << 8 | extra as u32)),
            masks: std::array::from_fn(|i| (1 << i) - 1),
            #[cfg(target_arch = "x86_64")]
            bytes: [[0; N + 64]; 2],
            codes: Codes::EMPTY,
            shape: Shape::Small,
        })
    }

    /// The tables of the fixed blocks (RFC 1951).
    pub fn fixed() -> Box<Self> {
        let mut lens = [0; LENS];
        lens[..144].fill(8);
        lens[144..256].fill(9);
        lens[256..280].fill(7);
        lens[280..288].fill(8);
        lens[288..320].fill(5);
        let mut t = Self::empty();
        let built = t.build::<false>(&mut lens, 288, Shape::Fixed);
        debug_assert!(built.is_ok());
        t
    }

    /// The tables of the code lengths read from a block's header: see `Codes::read`. `SSSE3`: it was detected.
    #[inline(always)]
    pub fn build<const SSSE3: bool>(&mut self, lens: &mut [u8; LENS], literals: usize, shape: Shape) -> Result<(), &'static str> {
        self.shape = shape;
        let (each, complete, dist_complete) = self.codes.read::<SSSE3>(lens, literals)?;
        let codes = self.codes.dist.reversed::<SSSE3>();
        self.distances(&codes, dist_complete);
        let codes = self.codes.main.reversed::<SSSE3>();
        if shape == Shape::Small {
            Self::fill(&self.codes.main, shape.bits(), &codes, &each, complete, Words(&mut self.entries));
            return Ok(());
        }
        let rows = self.seconds(&each);
        #[cfg(target_arch = "x86_64")]
        if SSSE3 {
            let ([marked, values], size) = (&mut self.bytes, 1 << shape.bits());
            Self::fill(&self.codes.main, shape.bits(), &codes, &each, complete, Bytes { marked, values });
            // SAFETY: `SSSE3` is only true when it was detected.
            unsafe { ssse3::assemble(&marked[..size], &values[..size], &rows, &mut self.entries) };
            self.wholes(&codes, &each);
            return Ok(());
        }
        Self::fill(&self.codes.main, shape.bits(), &codes, &each, complete, Words(&mut self.entries));
        self.add_seconds(&rows);
        self.wholes(&codes, &each);
        Ok(())
    }

    /// The table of the distances.
    #[inline(always)]
    fn distances(&mut self, codes: &[u16; 296], complete: bool) {
        let (t, dist) = (&mut self.distances, &self.codes.dist);
        let cell = |rank: usize, n: u32| match DISTANCES[dist.symbols[rank & 63] as usize & 31] {
            0 => 0,
            cell => cell + n * 0x101,
        };
        // The codes of up to 3 bits one entry after the other, then one bit more at a time.
        if !complete {
            t[..8].fill(0);
        }
        for n in 1..=3 {
            for rank in dist.ranks(n) {
                (codes[rank] as usize & 7..8).step_by(1 << n).for_each(|i| t[i] = cell(rank, n));
            }
        }
        for n in 4..=8 {
            let half = 1 << (n - 1);
            double(t, half);
            for rank in dist.ranks(n) {
                t[codes[rank] as usize & 255] = cell(rank, n);
            }
        }
        for code in &codes[dist.start[9] as usize..dist.start[16] as usize] {
            t[*code as usize & 255] = 0;
        }
    }

    /// Gives every index below `1 << bits` its entry, by `to`.
    #[inline(always)]
    fn fill(main: &Order<{ 288 + 5 * 64 }>, bits: u32, codes: &[u16; 296], each: &Counts, complete: bool, mut to: impl Entries) {
        // A complete code of 288 symbols at most has one of 8 bits or less.
        let mut level = (1..9).find(|&n| main.start[n as usize + 1] > 0).unwrap_or(8).max(5);
        if !complete {
            // Only an end-of-block code: the other value of its bit means nothing.
            (0..32).for_each(|i| to.put(i, REST));
        }
        for n in 1..=level {
            for rank in main.ranks(n) {
                for i in (codes[rank] as usize & ((1 << level) - 1)..1 << level).step_by(1 << n) {
                    to.put(i, entry(main.symbols[rank], n));
                }
            }
        }
        while level < bits {
            to.double(1 << level);
            level += 1;
            // The literals come first.
            let ranks = main.ranks(level);
            let middle = ranks.end - each[level as usize][4] as usize;
            let part = |from: usize, to: usize| codes[from..to].iter().zip(&main.symbols[from..to]);
            for (&code, &symbol) in part(ranks.start, middle) {
                to.put(code as usize, literal(symbol, level));
            }
            for (&code, &symbol) in part(middle, ranks.end) {
                to.put(code as usize, entry(symbol, level));
            }
        }
        for &code in &codes[main.start[bits as usize + 1] as usize..main.start[16] as usize] {
            to.put(code as usize & ((1 << bits) - 1), REST);
        }
    }

    /// Bits of the second code. Codes of one length are neighbours, and the literals come first among them, so the first bits of a code
    /// often tell that it is a literal and its length. The table gives 64 entries at once: byte `n - 6` of row `h` is for the indices whose
    /// first code has `n` bits and which are `64 h` and more; 0 when the bits left do not tell.
    #[inline(always)]
    fn seconds(&self, each: &Counts) -> [u64; 64] {
        // By the first `most` bits of the code, first bit lowest: what is known after a code of 6 bits.
        let most = self.shape.bits() as usize - 6;
        let main = &self.codes.main;
        let mut told = [0u8; 64];
        for n in 1..=SECOND as usize {
            let first = main.first[n] as usize;
            let literals = (main.start[n + 1] - main.start[n]) as usize - each[n][4] as usize;
            let end = first + (literals << (16 - n));
            for prefix in first.div_ceil(1 << (16 - most))..end >> (16 - most) {
                told[(REVERSED[prefix & 63] >> (6 - most)) as usize & 63] = n as u8;
            }
        }
        // One bit less at a time: what both values of the bit tell.
        let mut less = [[0u8; 64]; 7];
        less[most] = told;
        for q in (0..most).rev() {
            for v in 0..1 << q {
                let (a, b) = (less[q + 1][v], less[q + 1][v + (1 << q)]);
                less[q][v] = if a == b { a } else { 0 };
            }
        }
        let mut rows = [0u64; 64];
        rows[0] = less[0][0] as u64;
        for (q, told) in less[..=most].iter().enumerate().skip(1) {
            for h in (0..1usize << q).rev() {
                rows[h] = told[h] as u64 | rows[h >> 1] << 8;
            }
        }
        rows
    }

    /// The second literals, in `entries` where the literals are single.
    #[inline(always)]
    fn add_seconds(&mut self, rows: &[u64; 64]) {
        for (row, entries) in rows.iter().zip(self.entries[..1 << self.shape.bits()].as_chunks_mut::<64>().0) {
            // By the bits of the first code; 0 is what is not a literal. One more byte is written.
            let mut add = [0u32; 16];
            for (i, add) in add[6..14].iter_mut().enumerate() {
                let n = (row >> (8 * i)) as u32 & 255;
                *add = if n > 0 { 1 << 24 | n } else { 0 };
            }
            for e in entries {
                *e += add[(*e >> 16) as usize & 15];
            }
        }
    }

    /// The whole matches, over the entries of their lengths.
    #[inline(always)]
    fn wholes(&mut self, codes: &[u16; 296], each: &Counts) {
        let bits = self.shape.bits() as usize;
        let mask = (1 << bits) - 1;
        let Codes { main, dist } = &self.codes;
        let shortest = (1..16).find(|&n| dist.start[n + 1] > 0).unwrap_or(16);
        for n in 1..(bits + 1).saturating_sub(shortest) {
            let to = main.start[n + 1] as usize;
            for rank in to - each[n][4] as usize..to {
                let Some(&(base, extra)) = (main.symbols[rank] as usize).checked_sub(257).and_then(|s| LENGTHS.get(s)) else {
                    continue;
                };
                let (base, extra, known) = (base as usize, extra as usize, bits - n);
                if base > INLINE || extra + shortest > known {
                    continue;
                }
                let code = codes[rank] as usize & mask;
                let left = (known - extra) as u32;
                let skip = (n + extra) as u32;
                for j in 0..1usize << known {
                    let len = (base + (j & ((1 << extra) - 1))) as u32;
                    // The distance by the bits left of the index: known if its code is within them (0 becomes too long).
                    let d = self.distances[(j >> extra) & 255];
                    let whole = ((d >> 8 & 255).wrapping_sub(1) < left) & (len <= INLINE as u32);
                    let i = (code | j << n) & mask;
                    let entry = (MATCH | WHOLE) + skip + (d & 255);
                    self.entries[i] = std::hint::select_unpredictable(whole, entry, self.entries[i]);
                    // Read for the whole ones only.
                    self.more[i] = skip + (d >> 8 & 255) + (len << 8) + (d & 0xffff_0000);
                }
            }
        }
    }
}

/// Copies the first `half` entries, a multiple of 32 bytes, over the `half` next ones. By vectors: `memcpy` costs more to call than most of
/// these copies.
#[inline(always)]
fn double<T: Number>(table: &mut [T], half: usize) {
    let bytes = half * size_of::<T>();
    assert!(2 * half <= table.len());
    debug_assert!(bytes.is_multiple_of(32));
    let low = table.as_mut_ptr().cast::<[u8; 16]>();
    for i in (0..bytes / 32).map(|i| 2 * i) {
        // SAFETY: both halves are in `table`, just checked, and the vectors `i` and `i + 1` are in the lower one. The entries are plain
        // numbers, without a byte that is not initialised.
        unsafe {
            let (from, to) = (low.add(i), low.add(i).byte_add(bytes));
            let (a, b) = (from.read(), from.add(1).read());
            to.write(a);
            to.add(1).write(b);
        }
    }
}

/// What `double` copies as bytes.
trait Number {}
impl Number for u8 {}
impl Number for u32 {}

/// Where `Tables::fill` puts the entries.
trait Entries {
    fn put(&mut self, i: usize, entry: u32);
    /// The entries from `half` on are those below it.
    fn double(&mut self, half: usize);
}

/// The entries themselves, with single literals.
struct Words<'a>(&'a mut [u32; N + APART / 4]);

impl Entries for Words<'_> {
    #[inline(always)]
    fn put(&mut self, i: usize, entry: u32) {
        self.0[i & (N - 1)] = entry;
    }
    #[inline(always)]
    fn double(&mut self, half: usize) {
        double(self.0, half)
    }
}

/// Bytes 0 with the two top bits of bytes 3, and bytes 1: what `ssse3::assemble` makes the pairs from.
#[cfg(target_arch = "x86_64")]
struct Bytes<'a> {
    marked: &'a mut [u8; N + 64],
    values: &'a mut [u8; N + 64],
}

#[cfg(target_arch = "x86_64")]
impl Entries for Bytes<'_> {
    #[inline(always)]
    fn put(&mut self, i: usize, entry: u32) {
        self.values[i & (N - 1)] = (entry >> 8) as u8;
        self.marked[i & (N - 1)] = entry as u8 | (entry >> 24) as u8 & 0xc0;
    }
    #[inline(always)]
    fn double(&mut self, half: usize) {
        double(self.marked, half);
        double(self.values, half);
    }
}
