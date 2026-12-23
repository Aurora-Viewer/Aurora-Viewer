//! Canonical codes: what the tables of the single chain and those of the lanes are both built from.
//!
//! The header gives the length of each symbol's code; the codes follow from the lengths, in ascending order of length then symbol. Neither
//! builder sorts the symbols: each one's code is worked out in place, and a table gets one cell per symbol, the first one that the code
//! leads to. Every other cell repeats one of these ([`complete`]).

/// Smallest length and extra bits of the length symbols 257 to 285.
pub(super) const LENGTHS: [(u16, u8); 29] = {
    let mut t = [(0, 0); 29];
    let (mut i, mut base) = (0, 3);
    while i < 28 {
        let extra = if i < 8 { 0 } else { i as u8 / 4 - 1 };
        t[i] = (base, extra);
        base += 1 << extra;
        i += 1;
    }
    t[28] = (258, 0);
    t
};

/// Extra bits of a distance symbol.
pub(super) const fn dist_extra(symbol: u32) -> u32 {
    if symbol < 4 { 0 } else { symbol / 2 - 1 }
}

/// The two codes of a block.
pub(super) struct Canon {
    pub lens: [u8; 288],
    /// Number of symbols of each length, 0 for the length 0.
    pub counts: [u32; 16],
    pub max: u32,
    /// First code of each length, left-aligned on 16 bits, and the end of the last one.
    pub first: [u32; 17],
    /// Codes of each symbol, left-aligned on 16 bits.
    pub codes: [[u16; PART]; 3],
    pub dist_lens: [u8; 32],
    pub dist_counts: [u32; 16],
    pub dist_max: u32,
    pub dist_first: [u32; 17],
    pub dist_codes: [u16; 32],
}

impl Canon {
    /// The codes of the lengths read from a block's header: `all` holds `literals` lengths, then those of the distances, then zeros.
    #[inline(always)]
    pub fn new<const WIDE: bool>(all: &[u8; 512], literals: usize) -> Result<Self, &'static str> {
        let mut c = Canon {
            lens: [0; 288],
            counts: [0; 16],
            max: 0,
            first: [0; 17],
            codes: [[0; PART]; 3],
            dist_lens: [0; 32],
            dist_counts: [0; 16],
            dist_max: 0,
            dist_first: [0; 17],
            dist_codes: [0; 32],
        };
        c.lens.copy_from_slice(&all[..288]);
        c.lens[literals.min(288)..].fill(0);
        c.dist_lens.copy_from_slice(&all[literals..literals + 32]);
        if c.lens[256] == 0 {
            return Err("no end-of-block code");
        }
        let each = count::<WIDE>(&c.lens, &c.dist_lens);
        let parts: [[u32; 16]; 3] = std::array::from_fn(|part| std::array::from_fn(|n| each[n][part] as u32));
        c.counts = std::array::from_fn(|n| parts[0][n] + parts[1][n] + parts[2][n]);
        c.dist_counts = std::array::from_fn(|n| each[n][3] as u32);
        c.max = assign(&c.counts, &mut c.first)?;
        c.dist_max = assign(&c.dist_counts, &mut c.dist_first)?;
        let (lens, _) = c.lens.as_chunks::<PART>();
        c.codes = codes([&lens[0], &lens[1], &lens[2]], &parts, &c.first);
        [c.dist_codes] = codes([&c.dist_lens], &[c.dist_counts], &c.dist_first);
        Ok(c)
    }
}

/// Number of symbols of each length (first index; 0 stays 0) in each part of the literals and lengths, then among the distances.
#[inline(always)]
fn count<const WIDE: bool>(lens: &[u8; 288], dist_lens: &[u8; 32]) -> [[u16; 4]; 16] {
    #[cfg(target_arch = "x86_64")]
    if WIDE {
        // SAFETY: `WIDE` is only true when AVX2 was detected.
        return unsafe { super::avx2::count(lens, dist_lens) };
    }
    let mut counts = [[0; 4]; 16];
    // One pass by vectors per length: counters in memory would wait for their own last write, symbol after symbol.
    for (n, counts) in counts.iter_mut().enumerate().skip(1) {
        for (c, part) in counts.iter_mut().zip(lens.as_chunks::<PART>().0) {
            *c = part.iter().map(|&l| (l == n as u8) as u8).sum::<u8>() as u16;
        }
        counts[3] = dist_lens.iter().map(|&l| (l == n as u8) as u8).sum::<u8>() as u16;
    }
    counts
}

/// Why a set of code lengths is refused.
const OVER: &str = "over-subscribed code lengths";
const INCOMPLETE: &str = "incomplete code lengths";

/// First codes of each length, checked: the lengths must describe a complete code. A single code of one bit, or none, is accepted too
/// (its other values are invalid if they are met). Returns the longest length.
#[inline(always)]
fn assign(counts: &[u32; 16], first: &mut [u32; 17]) -> Result<u32, &'static str> {
    let (mut code, mut max) = (0u32, 0);
    for n in 1..16 {
        first[n] = code;
        code += counts[n] << (16 - n);
        if counts[n] > 0 {
            max = n as u32;
        }
    }
    first[16] = code;
    match code {
        65536 => Ok(max),
        c if c > 65536 => Err(OVER),
        _ if max <= 1 => Ok(max),
        _ => Err(INCOMPLETE),
    }
}

/// Symbols of a part of the literal and length alphabet.
const PART: usize = 96;

/// Codes of each symbol, left-aligned on 16 bits. The next code of a length is known once the last symbol of that length is done: that
/// chain is cut in three, a part of the alphabet each, going on side by side.
#[inline(always)]
fn codes<const PARTS: usize, const N: usize>(lens: [&[u8; N]; PARTS], counts: &[[u32; 16]; PARTS], first: &[u32; 17]) -> [[u16; N]; PARTS] {
    let mut next = [[0u16; 16]; PARTS];
    let mut code: [u32; 16] = std::array::from_fn(|n| first[n]);
    for (next, counts) in next.iter_mut().zip(counts) {
        for n in 0..16 {
            next[n] = code[n] as u16;
            code[n] += counts[n] << (16 - n);
        }
    }
    let mut codes = [[0u16; N]; PARTS];
    for i in 0..N {
        for part in 0..PARTS {
            let n = lens[part][i] as usize & 15;
            let code = next[part][n];
            codes[part][i] = code;
            next[part][n] = code.wrapping_add(((1u32 << 16) >> n) as u16);
        }
    }
    codes
}

/// Index of a symbol's first cell: its code, first bit lowest, cut to the index if it is longer. An absent symbol gets `size`: a cell
/// after the table takes what must not be written.
#[inline(always)]
pub(super) fn place(code: u16, n: u8, size: usize) -> u16 {
    let at = code.reverse_bits() & (size - 1) as u16;
    if n == 0 { size as u16 } else { at }
}

/// What a table's cells are made of.
pub(super) trait Cell: Copy + PartialEq {
    /// `complete` for 8 cells and more.
    ///
    /// # Safety
    /// AVX2 is there.
    #[cfg(target_arch = "x86_64")]
    unsafe fn complete_wide(table: &mut [Self], from: u32, bits: u32, empty: Self);
}
#[cfg(target_arch = "x86_64")]
macro_rules! cell {
    ($t:ty, $complete:path) => {
        impl Cell for $t {
            #[inline(always)]
            unsafe fn complete_wide(table: &mut [Self], from: u32, bits: u32, empty: Self) {
                // SAFETY: the caller's promise.
                unsafe { $complete(table, from, bits, empty) }
            }
        }
    };
}
#[cfg(target_arch = "x86_64")]
cell!(u32, super::avx2::complete);
#[cfg(target_arch = "x86_64")]
cell!(u64, super::avx2::complete_u64);
#[cfg(not(target_arch = "x86_64"))]
impl Cell for u32 {}
#[cfg(not(target_arch = "x86_64"))]
impl Cell for u64 {}

/// One level of `complete`.
#[inline(always)]
pub(super) fn double<T: Copy + PartialEq>(table: &mut [T], level: u32, empty: T) {
    let (low, high) = table.split_at_mut(1 << level);
    for (h, &l) in high[..low.len()].iter_mut().zip(low.iter()) {
        *h = if *h == empty { l } else { *h };
    }
}

/// Completes a table of `1 << bits` cells where only the first cell of each code is written, the others being `empty`; the cells below
/// `1 << from` are all written (`from` is the shortest code's length, or 0). The first cell of a code of `n` bits is under `2^n`, and the
/// code leads to all the cells with the same `n` low bits. So the table doubles: in `[2^i, 2^(i + 1))`, an empty cell belongs to the code
/// of the cell `2^i` before, and a code that starts there has written its own.
#[inline(always)]
pub(super) fn complete<const WIDE: bool, T: Cell>(table: &mut [T], from: u32, bits: u32, empty: T) {
    let end = if WIDE { bits.min(3) } else { bits };
    for level in from..end {
        double(table, level, empty);
    }
    #[cfg(target_arch = "x86_64")]
    if WIDE {
        // SAFETY: `WIDE` is only true when AVX2 was detected.
        unsafe { T::complete_wide(table, from.max(3), bits, empty) };
    }
}
