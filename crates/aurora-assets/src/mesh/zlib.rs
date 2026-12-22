//! Zlib sections in the mesh repository (RFC 1950 and RFC 1951).
//!
//! The input already fits in a single slice. Reuse the Huffman tables
//! across blocks and read ahead while a full input word and output room
//! remain. At either boundary, account for every bit with the same codes.

use std::sync::LazyLock;

use super::{AssetError, MAX_DECOMPRESSED_SIZE};

#[cold]
fn invalid(why: &'static str) -> AssetError {
    AssetError::Decompress(why.into())
}

const SHORT: AssetError = AssetError::Truncated("zlib stream");
const LARGE: AssetError = AssetError::TooLarge("decompressed mesh section");
const PROBE: usize = 64;

pub(super) fn expand(input: &[u8], out: &mut Vec<u8>) -> Result<(), AssetError> {
    decode::<false>(input, out).map(|_| ())
}

/// Only a true result certifies a complete, checksummed stream.
pub(super) fn prefix(input: &[u8], out: &mut Vec<u8>) -> Result<bool, AssetError> {
    decode::<true>(input, out)
}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Bits<'_> {
    /// The 48-bit largest length/distance pair fits in one word.
    /// Padding is for lookup only. Check actual consumption before returning
    /// any output, including a partial probe.
    #[inline]
    fn word(&self) -> u64 {
        let start = self.pos / 8;
        let rest = &self.data[start..];
        let word = if let Some(bytes) = rest.first_chunk::<8>() {
            u64::from_le_bytes(*bytes)
        } else {
            let mut tail = [0; 8];
            tail[..rest.len()].copy_from_slice(rest);
            u64::from_le_bytes(tail)
        };
        word >> (self.pos & 7)
    }

    #[inline]
    fn advance(&mut self, n: usize) -> Result<(), AssetError> {
        self.seek(self.pos + n)
    }

    #[inline]
    fn seek(&mut self, pos: usize) -> Result<(), AssetError> {
        self.pos = pos;
        if pos > self.data.len() * 8 {
            return Err(SHORT);
        }
        Ok(())
    }

    fn take(&mut self, n: usize) -> Result<usize, AssetError> {
        let value = self.word() as usize & ((1 << n) - 1);
        self.advance(n)?;
        Ok(value)
    }

    fn bytes(&mut self, n: usize) -> Result<&[u8], AssetError> {
        let start = self.pos.div_ceil(8);
        let chunk = self.data.get(start..start + n).ok_or(SHORT)?;
        self.pos = (start + n) * 8;
        Ok(chunk)
    }
}

/// Short codes are one lookup. For longer codes keep the first canonical
/// code of each length and the corresponding offset into sorted symbols.
/// This bounds table construction even for a stream of tiny dynamic blocks.
struct Codes<const N: usize> {
    lookup: [u32; N],
    alphabet: Alphabet,
    first: [u16; 16],
    count: [u16; 16],
    offset: [u16; 16],
    symbols: [u16; 288],
}

impl<const N: usize> Codes<N> {
    fn empty(alphabet: Alphabet) -> Self {
        Self {
            lookup: [LONG; N],
            alphabet,
            first: [0; 16],
            count: [0; 16],
            offset: [0; 16],
            symbols: [0; 288],
        }
    }

    fn build(lengths: &[u8], alphabet: Alphabet) -> Result<Self, AssetError> {
        let mut table = Self::empty(alphabet);
        table.rebuild(lengths)?;
        Ok(table)
    }

    fn rebuild(&mut self, lengths: &[u8]) -> Result<(), AssetError> {
        let alphabet = self.alphabet;
        let bases = packing(alphabet);
        // Fixed lengths and the validated dynamic header supply only 0..=15.
        // Count four streams independently, even when the widths repeat.
        let (groups, tail) = lengths.as_chunks::<4>();
        let mut counts = [[0u16; 16]; 4];
        for row in groups {
            for i in 0..4 {
                counts[i][row[i] as usize] += 1;
            }
        }
        for &width in tail {
            counts[0][width as usize] += 1;
        }
        for (i, total) in self.count.iter_mut().enumerate() {
            *total = counts[0][i] + counts[1][i] + counts[2][i] + counts[3][i];
        }
        // Each doubling below overwrites the next half. Only slot zero
        // needs a seed, except for a block with no distance codes at all.
        self.lookup[0] = LONG;
        let used = lengths.len() - self.count[0] as usize;
        if used == 0 && matches!(alphabet, Alphabet::Distances) {
            self.lookup.fill(LONG);
            return Ok(());
        }
        self.count[0] = 0;
        let mut code = 0u32;
        for len in 1..=15 {
            code = (code + u32::from(self.count[len - 1])) * 2;
            if code + u32::from(self.count[len]) > 1 << len {
                return Err(invalid("oversubscribed DEFLATE tree"));
            }
            self.first[len] = code as u16;
            self.offset[len] = self.offset[len - 1] + self.count[len - 1];
        }
        let single = used == 1 && self.count[1] == 1 && !matches!(alphabet, Alphabet::Lengths);
        if !single && code + u32::from(self.count[15]) != 1 << 15 {
            return Err(invalid("incomplete DEFLATE tree"));
        }
        // Sort even the unused symbols, after the last live bucket. No
        // per-symbol branch and no stale slots from the previous block.
        let mut next = self.offset;
        next[0] = used as u16;
        for (symbol, &len) in lengths.iter().enumerate() {
            let slot = &mut next[len as usize];
            self.symbols[*slot as usize] = symbol as u16;
            *slot += 1;
        }
        // Build in increasing bit widths. Each doubling duplicates all
        // shorter codes into the as-yet uncovered half of the table.
        for len in 1..=N.ilog2() as usize {
            let half = 1 << (len - 1);
            self.lookup.copy_within(..half, half);
            for j in 0..self.count[len] {
                let code = self.first[len] + j;
                let index = REVERSE[code as usize & (LITERAL_SLOTS - 1)] >> (16 - len);
                let symbol = self.symbols[(self.offset[len] + j) as usize];
                self.lookup[index as usize & (N - 1)] = bases[symbol as usize] + (len as u32) * BOTH_WIDTHS;
            }
        }
        Ok(())
    }

    #[inline]
    fn read(&self, word: u64) -> Result<u32, AssetError> {
        let entry = self.lookup[word as usize & (N - 1)];
        if entry != LONG { Ok(entry) } else { self.long(word) }
    }

    #[inline(never)]
    fn long(&self, word: u64) -> Result<u32, AssetError> {
        let bits = (word as u16).reverse_bits();
        for len in N.ilog2() as usize + 1..=15 {
            let i = (bits >> (16 - len)).wrapping_sub(self.first[len]);
            if i < self.count[len] {
                let symbol = self.symbols[(self.offset[len] + i) as usize];
                return Ok(packing(self.alphabet)[symbol as usize] + (len as u32) * BOTH_WIDTHS);
            }
        }
        Err(invalid("invalid DEFLATE code"))
    }
}

// The low byte counts the entire token, the next one its Huffman bits.
// The base value in the high half distinguishes literals from the end
// symbol (256), reserved codes (257) and lengths (256 + 3..=258).
const BOTH_WIDTHS: u32 = 0x0101;
// No valid length is 2. Use that gap to mark a longer code.
const LONG: u32 = 258 << 16;
const LITERAL_END: u32 = 256 << 16;
const FIRST_LENGTH: u32 = (256 + 3) << 16;
// A short length and its distance can share a single lookup.
const PAIR: u32 = 1 << 31;

#[inline]
fn packing(alphabet: Alphabet) -> &'static [u32; 288] {
    const fn make(alphabet: Alphabet) -> [u32; 288] {
        let mut v = [0; 288];
        let mut i = 0;
        while i < 288 {
            v[i] = code_base(i, alphabet);
            i += 1;
        }
        v
    }
    static LIT: [u32; 288] = make(Alphabet::Literals);
    static DIST: [u32; 288] = make(Alphabet::Distances);
    static SIZES: [u32; 288] = make(Alphabet::Lengths);
    match alphabet {
        Alphabet::Lengths => &SIZES,
        Alphabet::Literals => &LIT,
        Alphabet::Distances => &DIST,
    }
}

const fn code_base(symbol: usize, alphabet: Alphabet) -> u32 {
    let (value, extra) = match alphabet {
        Alphabet::Distances if symbol < 30 => {
            let extra = (symbol / 2).saturating_sub(1);
            let d = if symbol < 4 {
                symbol + 1
            } else {
                1 + ((2 + (symbol & 1)) << extra)
            };
            (d, extra)
        }
        Alphabet::Distances => (0, 0),
        Alphabet::Literals if symbol >= 257 && symbol <= 285 => {
            let (len, extra) = LENGTH[symbol - 257];
            (256 + len, extra)
        }
        Alphabet::Literals if symbol > 285 => (257, 0),
        _ => (symbol, 0),
    };
    ((value << 16) | extra) as u32
}

#[inline]
fn value(entry: u32, word: u64) -> usize {
    (entry >> 16) as usize + extra(entry, word)
}

// The mask ends after the extra bits. Both 32-bit wrapping shifts
// select the low five bits of their count, sufficient for widths up to 28.
#[inline]
fn extra(entry: u32, word: u64) -> usize {
    let mask = 1u32.wrapping_shl(entry) - 1;
    ((word as u32 & mask).wrapping_shr(entry >> 8)) as usize
}

#[derive(Clone, Copy)]
enum Alphabet {
    Lengths,
    Literals,
    Distances,
}

const LITERAL_BITS: usize = 10;
const LITERAL_SLOTS: usize = 1 << LITERAL_BITS;
static REVERSE: [u16; LITERAL_SLOTS] = {
    let mut reversed = [0; LITERAL_SLOTS];
    let mut i = 0;
    while i < LITERAL_SLOTS {
        reversed[i] = (i as u16).reverse_bits();
        i += 1;
    }
    reversed
};

struct Trees {
    literals: Codes<LITERAL_SLOTS>,
    distances: Codes<256>,
}

impl Trees {
    fn empty() -> Self {
        Self {
            literals: Codes::empty(Alphabet::Literals),
            distances: Codes::empty(Alphabet::Distances),
        }
    }

    /// Mesh index lists often repeat just three or four bytes. When
    /// both Huffman codes fit the same ten bits, fold their widths and
    /// the distance base into one lookup. Extra distance bits follow.
    fn join(&mut self, window: usize) {
        let literals = &mut self.literals;
        let distances = &self.distances.lookup;
        for len in 1..LITERAL_BITS {
            let start = literals.offset[len];
            // Buckets are sorted. Stop at the first literal or end code.
            for j in (0..literals.count[len]).rev() {
                let symbol = literals.symbols[(start + j) as usize];
                if symbol < 257 {
                    break;
                }
                if symbol > 258 {
                    continue;
                }
                let code = literals.first[len] + j;
                let prefix = (code.reverse_bits() >> (16 - len)) as usize;
                let length = u32::from(symbol - 254);
                let width = len as u32;
                for (i, entry) in literals.lookup[prefix..].iter_mut().step_by(1 << len).enumerate() {
                    let d = distances[i & 255];
                    let codes = width + ((d >> 8) & 255);
                    let base = d >> 16;
                    // Every allowed window is a power of two and distance
                    // ranges end at those boundaries. A base within the
                    // window admits the entire range. Distance two has
                    // its own repeating copy. Leave other overlaps alone.
                    if d == LONG || base > window as u32 || (base < length && base != 2) || codes > LITERAL_BITS as u32 {
                        continue;
                    }
                    *entry = PAIR | (base << 16) | (length << 13) | (codes << 8) | (width + (d & 255));
                }
            }
        }
    }
}

// A fused entry holds its length in bits 13..15. This leaves bits
// 8..12 for both code widths and bits 16..30 for the distance base.
#[inline]
fn pair(entry: u32, word: u64) -> (usize, usize) {
    let length = (entry >> 13) & 7;
    let base = (entry >> 16) & 0x7fff;
    (length as usize, base as usize + extra(entry, word))
}

static FIXED: LazyLock<Trees> = LazyLock::new(|| {
    let mut lengths = [8; 288];
    lengths[144..256].fill(9);
    lengths[256..280].fill(7);
    Trees {
        literals: Codes::build(&lengths, Alphabet::Literals).expect("fixed literal codes"),
        distances: Codes::build(&[5; 32], Alphabet::Distances).expect("fixed distance codes"),
    }
});

fn dynamic(bits: &mut Bits<'_>, trees: &mut Trees) -> Result<(), AssetError> {
    let header = bits.word() as usize;
    bits.advance(14)?;
    let nl = 257 + (header & 31);
    let nd = 1 + ((header >> 5) & 31);
    let nc = 4 + ((header >> 10) & 15);
    if nl > 286 || nd > 30 {
        return Err(invalid("reserved DEFLATE symbol count"));
    }
    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
    let mut sizes = [0; 19];
    // Even an unaligned word has 57 bits, enough for all 19 widths.
    let mut sizes_word = bits.word();
    bits.advance(nc * 3)?;
    for &i in &ORDER[..nc] {
        sizes[i] = (sizes_word & 7) as u8;
        sizes_word >>= 3;
    }
    let codes = Codes::<128>::build(&sizes, Alphabet::Lengths)?;
    let mut lengths = [0; 286 + 30];
    let mut pos = 0;
    while pos < nl + nd {
        let mut word = bits.word();
        let mut used = 0;
        // A seven-bit code plus at most seven extra bits still
        // fits at offset 43 in the shortest unaligned word.
        while pos < nl + nd && used <= 43 {
            let entry = codes.lookup[word as usize & 127];
            if entry == LONG {
                return Err(invalid("invalid DEFLATE code"));
            }
            let symbol = (entry >> 16) as usize;
            let size_bits = (entry & 255) as usize;
            if symbol <= 15 {
                lengths[pos] = symbol as u8;
                pos += 1;
                used += size_bits;
                word >>= size_bits;
                continue;
            }
            let more = (word >> size_bits) as usize;
            let (size, count, extra) = match symbol {
                16 if pos > 0 => (lengths[pos - 1], 3 + (more & 3), 2),
                17 => (0, 3 + (more & 7), 3),
                18 => (0, 11 + (more & 127), 7),
                _ => return Err(invalid("missing previous DEFLATE length")),
            };
            used += size_bits + extra;
            word >>= size_bits + extra;
            if pos + count > nl + nd {
                return Err(invalid("too many DEFLATE lengths"));
            }
            // The unfilled suffix already contains zeros.
            if size != 0 {
                lengths[pos..pos + count].fill(size);
            }
            pos += count;
        }
        bits.advance(used)?;
    }
    if lengths[256] == 0 {
        return Err(invalid("missing DEFLATE end code"));
    }
    trees.literals.rebuild(&lengths[..nl])?;
    trees.distances.rebuild(&lengths[nl..pos])?;
    Ok(())
}

// RFC 1951 section 3.2.5. Index 28 has no extra bits.
const LENGTH: [(usize, usize); 29] = [
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 0),
    (11, 1),
    (13, 1),
    (15, 1),
    (17, 1),
    (19, 2),
    (23, 2),
    (27, 2),
    (31, 2),
    (35, 3),
    (43, 3),
    (51, 3),
    (59, 3),
    (67, 4),
    (83, 4),
    (99, 4),
    (115, 4),
    (131, 5),
    (163, 5),
    (195, 5),
    (227, 5),
    (258, 0),
];

#[inline(never)]
fn repeat(out: &mut [u8], at: usize, distance: usize, mut len: usize) {
    let start = at - distance;
    if distance == 1 {
        let c = out[start];
        out[at..at + len].fill(c);
        return;
    }
    // A long overlapping match doubles its available source on each copy.
    let mut dst = at;
    while len > dst - start {
        out.copy_within(start..dst, dst);
        len -= dst - start;
        dst += dst - start;
    }
    out.copy_within(start..start + len, dst);
}

// A group emits at most two four-byte pairs before a normal match
// (up to 258 bytes). Short speculative copies occupy at most 16 bytes.
const GROUP: usize = 3;
const ROOM: usize = (GROUP - 1) * 4 + 258;

#[cold]
fn grow(out: &mut Vec<u8>, at: usize) -> bool {
    let size = (at + ROOM).max(4096).next_power_of_two();
    if size > MAX_DECOMPRESSED_SIZE {
        return false;
    }
    out.resize(size, 0);
    true
}

#[cfg(target_arch = "x86_64")]
// SAFETY: compressed checks for BMI2 before entering this function.
#[target_feature(enable = "bmi2")]
unsafe fn bulk_bmi2(bits: &mut Bits<'_>, out: &mut Vec<u8>, written: &mut usize, trees: &Trees, window: usize) -> Result<(), AssetError> {
    bulk(bits, out, written, trees, window)
}

fn compressed<const PARTIAL: bool>(
    bits: &mut Bits<'_>,
    out: &mut Vec<u8>,
    written: &mut usize,
    trees: &Trees,
    window: usize,
) -> Result<bool, AssetError> {
    if !PARTIAL && bits.pos / 8 + 16 <= bits.data.len() {
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("bmi2") {
            // SAFETY: Runtime detection enables variable shifts in the same decoder.
            unsafe {
                bulk_bmi2(bits, out, written, trees, window)?;
            }
        } else {
            bulk(bits, out, written, trees, window)?;
        }
        #[cfg(not(target_arch = "x86_64"))]
        bulk(bits, out, written, trees, window)?;
    }
    finish::<PARTIAL>(bits, out, written, trees, window)
}

#[inline(always)]
fn bulk(bits: &mut Bits<'_>, out: &mut Vec<u8>, written: &mut usize, trees: &Trees, window: usize) -> Result<(), AssetError> {
    let data = bits.data;
    let mut next = bits.pos / 8 + 7;
    let mut word = bits.word();
    let mut left = 56 - (bits.pos & 7) as u8;
    let mut at = *written;
    let mut entry = trees.literals.lookup[word as usize & (LITERAL_SLOTS - 1)];
    let Some(last) = data.len().checked_sub(8) else {
        return Ok(());
    };
    // On entry next * 8 - left is the absolute bit position. The
    // refill overlaps the high byte. Every path back to the top
    // leaves at least LITERAL_BITS for the pending lookup.
    'group: loop {
        if next > last {
            break;
        }
        if at + ROOM > out.len() && !grow(out, at) {
            break;
        }
        // SAFETY: next <= data.len() - 8. The byte array has alignment one.
        let block = unsafe { *data.as_ptr().add(next).cast::<[u8; 8]>() };
        // The last byte overlaps. Count only whole new bytes, leaving
        // 56..63 bits. The low ten bits already gave us the next entry.
        word |= u64::from_le_bytes(block) << left;
        next += ((63 - left) >> 3) as usize;
        left |= 56;

        // A fused pair needs at most 10 code bits and 13 extra bits.
        // Leave ten more for the next lookup, even on the last iteration.
        for slot in 0..GROUP {
            // Wrapping shifts use the low six bits. The largest token
            // width in a single entry is 28. No flag reaches those bits.
            let after = word.wrapping_shr(entry);
            let remaining = left.wrapping_sub(entry as u8);
            let following = trees.literals.lookup[after as usize & (LITERAL_SLOTS - 1)];
            if entry < LITERAL_END {
                // SAFETY: ROOM was checked at group entry. Each previous slot
                // wrote at most four bytes and there are at most two of them.
                unsafe {
                    *out.get_unchecked_mut(at) = (entry >> 16) as u8;
                }
                at += 1;
            } else if entry >= PAIR {
                let (len, distance) = pair(entry, word);
                debug_assert!((3..=4).contains(&len));
                debug_assert!(distance <= window && (distance == 2 || distance >= len));
                if distance > at {
                    return Err(invalid("DEFLATE match outside history"));
                }
                // SAFETY: join only packs positive distances within the window.
                // The history check keeps the source in the vector. The group
                // has room for four initialized bytes here, so both ranges
                // are in the same vector. A length-three match can overlap
                // on the spare byte. ptr::copy permits that overlap. Only
                // the first len bytes count as history. At distance two,
                // read just the preceding two bytes and repeat them.
                unsafe {
                    let p = out.as_mut_ptr().add(at);
                    let src = p.sub(distance);
                    if distance == 2 {
                        let half = u32::from(std::ptr::read_unaligned(src.cast::<u16>()));
                        std::ptr::write_unaligned(p.cast::<u32>(), half * 0x10001);
                    } else {
                        std::ptr::copy(src, p, 4);
                    }
                }
                at += len;
            } else {
                break;
            }
            word = after;
            left = remaining;
            entry = following;
            if slot + 1 == GROUP || left < 33 {
                continue 'group;
            }
        }
        // A length (15+5 bits) and a distance code (15 bits) determine
        // the full width. Refill before inspecting either if necessary.
        if left < 35 {
            continue;
        }
        if entry < FIRST_LENGTH {
            if entry != LONG {
                break;
            }
            entry = trees.literals.long(word)?;
            if entry < LITERAL_END {
                out[at] = (entry >> 16) as u8;
                at += 1;
                word = word.wrapping_shr(entry);
                left -= entry as u8;
                entry = trees.literals.lookup[word as usize & (LITERAL_SLOTS - 1)];
                continue;
            }
            if entry < FIRST_LENGTH {
                break;
            }
        }
        let other = word.wrapping_shr(entry);
        let dist = trees.distances.read(other)?;
        let width = (entry as u8) + (dist as u8);
        if left < width + 10 {
            if left < 56 {
                continue;
            }
            break;
        }
        let len = value(entry, word) - 256;
        let distance = value(dist, other);
        left -= width;
        word = other.wrapping_shr(dist);
        if distance.wrapping_sub(1) >= at.min(window) {
            return Err(invalid("DEFLATE match outside history"));
        }
        // Copy 16 bytes, including any unused bytes after the match.
        // Both ranges are initialized and copy_within allows overlap.
        if (len <= 16) & (distance >= len) {
            out.copy_within(at - distance..at - distance + 16, at);
        } else {
            repeat(out, at, distance, len);
        }
        at += len;
        entry = trees.literals.lookup[word as usize & (LITERAL_SLOTS - 1)];
    }
    bits.seek(next * 8 - left as usize)?;
    *written = at;
    Ok(())
}

// Handle probes, end codes and the input or output boundary one
// token at a time. Bits::advance rejects any padding used for lookup.
fn finish<const PARTIAL: bool>(
    bits: &mut Bits<'_>,
    out: &mut Vec<u8>,
    written: &mut usize,
    trees: &Trees,
    window: usize,
) -> Result<bool, AssetError> {
    let limit = if PARTIAL { PROBE } else { MAX_DECOMPRESSED_SIZE };
    let mut at = *written;
    loop {
        let word = bits.word();
        let code = trees.literals.read(word)?;
        let symbol = code >> 16;
        if symbol < 256 {
            bits.advance((code & 255) as usize)?;
            if at == limit {
                return Err(LARGE);
            }
            if at == out.len() {
                out.push(symbol as u8);
            } else {
                out[at] = symbol as u8;
            }
            at += 1;
        } else if symbol == 256 {
            bits.advance((code & 255) as usize)?;
            *written = at;
            return Ok(true);
        } else if symbol == 257 {
            return Err(invalid("reserved DEFLATE length"));
        } else {
            let (n, distance, width) = if code >= PAIR {
                let (n, distance) = pair(code, word);
                (n, distance, (code & 255) as usize)
            } else {
                let after = word.wrapping_shr(code);
                let dist = trees.distances.read(after)?;
                (value(code, word) - 256, value(dist, after), ((code & 255) + (dist & 255)) as usize)
            };
            bits.advance(width)?;
            if distance == 0 || distance > at || distance > window {
                return Err(invalid("DEFLATE match outside history"));
            }
            if at + n > MAX_DECOMPRESSED_SIZE {
                return Err(LARGE);
            }
            let len = n.min(limit - at);
            if at + len > out.len() {
                out.resize(at + len, 0);
            }
            repeat(out, at, distance, len);
            at += len;
        }
        if PARTIAL && at == PROBE {
            return Ok(false);
        }
    }
}

fn decode<const PARTIAL: bool>(input: &[u8], out: &mut Vec<u8>) -> Result<bool, AssetError> {
    // A previous decode may have left initialized scratch space. Offsets
    // are always checked against written, independently of out.len().
    if PARTIAL {
        out.clear();
    } else {
        out.truncate(MAX_DECOMPRESSED_SIZE);
    }
    let &[cmf, flg] = input.first_chunk().ok_or(SHORT)?;
    if cmf & 15 != 8 || cmf >> 4 > 7 || !u16::from_be_bytes([cmf, flg]).is_multiple_of(31) || flg & 32 != 0 {
        return Err(invalid("invalid or dictionary-dependent zlib header"));
    }
    let window = 256 << (cmf >> 4);
    // Leave room for one lookahead when counting consumed bits.
    if input.len() > usize::MAX / 8 - 8 {
        return Err(AssetError::TooLarge("compressed mesh section"));
    }
    let mut bits = Bits { data: input, pos: 16 };
    // Keep initialized space between blocks. Only the written prefix
    // is ever visible to a backward reference or the asset reader.
    let mut written = 0;
    let mut checksum = 1u32;
    let mut checked = 0;
    let mut trees = Trees::empty();
    loop {
        let header = bits.take(3)?;
        let complete = match header >> 1 {
            0 => {
                let sizes = bits.bytes(4)?;
                let len = u16::from_le_bytes([sizes[0], sizes[1]]);
                if len != !u16::from_le_bytes([sizes[2], sizes[3]]) {
                    return Err(invalid("invalid DEFLATE stored length"));
                }
                let len = len as usize;
                let end = written + len;
                if end > MAX_DECOMPRESSED_SIZE {
                    return Err(LARGE);
                }
                let take = if PARTIAL { end.min(PROBE) } else { end };
                let data = bits.bytes(take - written)?;
                out.truncate(written);
                out.extend_from_slice(data);
                written = take;
                !PARTIAL || end < PROBE
            }
            1 => compressed::<PARTIAL>(&mut bits, out, &mut written, &FIXED, window)?,
            2 => {
                dynamic(&mut bits, &mut trees)?;
                // A face-count probe only needs a handful of tokens.
                if !PARTIAL {
                    trees.join(window);
                }
                compressed::<PARTIAL>(&mut bits, out, &mut written, &trees, window)?
            }
            _ => return Err(invalid("reserved DEFLATE block")),
        };
        if !complete {
            return Ok(false);
        }
        // Check recent blocks while their bytes are still hot. Small
        // blocks share a batch, and the final one flushes the tail.
        if written - checked >= 32 * 1024 || header & 1 != 0 {
            checksum = extend_adler(checksum, &out[checked..written]);
            checked = written;
        }
        if header & 1 != 0 {
            break;
        }
    }
    out.truncate(written);
    if bits.bytes(4)? != checksum.to_be_bytes() {
        return Err(invalid("zlib checksum mismatch"));
    }
    Ok(true)
}

#[cfg(target_arch = "x86_64")]
// SAFETY: extend_adler checks for AVX2 before entering this function.
#[target_feature(enable = "avx2")]
// 172 rows of 32 bytes stay inside the 5552-byte Adler-32 reduction
// bound. One vector holds byte sums, another the contribution of
// preceding rows and a third the positions within the current row.
unsafe fn adler_wide(init: u32, bytes: &[u8]) -> u32 {
    use std::arch::x86_64::*;
    let (mut a, mut b) = (init & 65535, init >> 16);
    let scale = _mm256_set_epi8(
        1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31, 32,
    );
    let zero = _mm256_setzero_si256();
    let ones = _mm256_set1_epi16(1);
    for chunk in bytes.chunks(5504) {
        let (rows, tail) = chunk.as_chunks::<32>();
        let mut sums = zero;
        let mut weighted = zero;
        let mut prev = zero;
        for row in rows {
            // SAFETY: Each row contains exactly 32 readable bytes.
            let input = unsafe { _mm256_loadu_si256(row.as_ptr().cast()) };
            prev = _mm256_add_epi32(prev, sums);
            sums = _mm256_add_epi32(sums, _mm256_sad_epu8(input, zero));
            // The largest adjacent weighted pair is 255*(32+31),
            // below the signed 16-bit saturation threshold.
            weighted = _mm256_add_epi32(weighted, _mm256_madd_epi16(_mm256_maddubs_epi16(input, scale), ones));
        }
        // SAFETY: A 256-bit register is exactly eight u32 lanes and
        // every lane bit pattern is a valid u32.
        let sum = |v: __m256i| unsafe { std::mem::transmute::<__m256i, [u32; 8]>(v) }.into_iter().sum::<u32>();
        b += a * (rows.len() * 32) as u32 + sum(_mm256_add_epi32(_mm256_slli_epi32::<5>(prev), weighted));
        a += sum(sums);
        for &byte in tail {
            a += u32::from(byte);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

#[cfg(test)]
fn adler(bytes: &[u8]) -> u32 {
    extend_adler(1, bytes)
}

fn extend_adler(init: u32, bytes: &[u8]) -> u32 {
    #[cfg(target_arch = "x86_64")]
    if bytes.len() >= 256 && is_x86_feature_detected!("avx2") {
        // SAFETY: The current CPU supports the vector instructions above.
        return unsafe { adler_wide(init, bytes) };
    }
    adler_portable(init, bytes)
}

fn adler_portable(init: u32, bytes: &[u8]) -> u32 {
    // With at most 256 rows each column fits in u16.
    let (mut a, mut b) = (init & 65535, init >> 16);
    for chunk in bytes.chunks(2048) {
        let (rows, tail) = chunk.as_chunks::<8>();
        if !rows.is_empty() {
            let mut sums = [0u16; 8];
            let mut prior = [0u32; 8];
            for row in rows {
                for i in 0..8 {
                    prior[i] += u32::from(sums[i]);
                    sums[i] += u16::from(row[i]);
                }
            }
            // Each byte contributes to 8-i positions in its own row
            // and all eight positions of every row after it.
            b += a * (8 * rows.len()) as u32;
            for i in 0..8 {
                b += 8 * prior[i] + (8 - i as u32) * u32::from(sums[i]);
                a += u32::from(sums[i]);
            }
        }
        for &byte in tail {
            a += u32::from(byte);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

#[cfg(test)]
mod tests;
