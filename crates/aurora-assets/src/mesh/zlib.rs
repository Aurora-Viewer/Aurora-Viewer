//! Zlib sections in the mesh repository (RFC 1950 and RFC 1951).
//!
//! A section is already contiguous. Look ahead at one little-endian word
//! per match or run of literals, without maintaining a refill buffer. Copy
//! backwards references directly from the output, including across blocks.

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
    fn build(lengths: &[u8], alphabet: Alphabet) -> Result<Self, AssetError> {
        let mut table = Self {
            lookup: [0; N],
            alphabet,
            first: [0; 16],
            count: [0; 16],
            offset: [0; 16],
            symbols: [0; 288],
        };
        for &len in lengths {
            table.count[len as usize] += 1;
        }
        let used = lengths.len() - table.count[0] as usize;
        if used == 0 && matches!(alphabet, Alphabet::Distances) {
            return Ok(table);
        }
        table.count[0] = 0;
        let mut code = 0u32;
        for len in 1..=15 {
            code = (code + u32::from(table.count[len - 1])) * 2;
            if code + u32::from(table.count[len]) > 1 << len {
                return Err(invalid("oversubscribed DEFLATE tree"));
            }
            table.first[len] = code as u16;
            table.offset[len] = table.offset[len - 1] + table.count[len - 1];
        }
        let single = used == 1 && table.count[1] == 1 && !matches!(alphabet, Alphabet::Lengths);
        if !single && code + u32::from(table.count[15]) != 1 << 15 {
            return Err(invalid("incomplete DEFLATE tree"));
        }
        let mut next = table.offset;
        for (symbol, &len) in lengths.iter().enumerate() {
            if len != 0 {
                let slot = &mut next[len as usize];
                table.symbols[*slot as usize] = symbol as u16;
                *slot += 1;
            }
        }
        // Build in increasing bit widths. Each doubling duplicates all
        // shorter codes into the as-yet uncovered half of the table.
        for len in 1..=N.ilog2() as usize {
            let half = 1 << (len - 1);
            table.lookup.copy_within(..half, half);
            for j in 0..table.count[len] {
                let code = table.first[len] + j;
                let index = code.reverse_bits() >> (16 - len);
                let symbol = table.symbols[(table.offset[len] + j) as usize];
                table.lookup[index as usize] = packed(symbol as usize, len, alphabet);
            }
        }
        Ok(table)
    }

    #[inline]
    fn read(&self, word: u64) -> Result<u32, AssetError> {
        let entry = self.lookup[word as usize & (N - 1)];
        if entry != 0 { Ok(entry) } else { self.long(word) }
    }

    #[inline(never)]
    fn long(&self, word: u64) -> Result<u32, AssetError> {
        let bits = (word as u16).reverse_bits();
        for len in N.ilog2() as usize + 1..=15 {
            let i = (bits >> (16 - len)).wrapping_sub(self.first[len]);
            if i < self.count[len] {
                return Ok(packed(self.symbols[(self.offset[len] + i) as usize] as usize, len, self.alphabet));
            }
        }
        Err(invalid("invalid DEFLATE code"))
    }
}

// Total width in bits 0..7, Huffman width in 8..15, value above.
// A literal's low byte equals its code width. Values >=256 mark a
// length, with 256 reserved for end of block.
#[inline]
fn packed(symbol: usize, n: usize, alphabet: Alphabet) -> u32 {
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
        Alphabet::Literals if (257..=285).contains(&symbol) => {
            let (len, extra) = LENGTH[symbol - 257];
            (256 + len, extra)
        }
        Alphabet::Literals if symbol > 285 => (257, 0),
        _ => (symbol, 0),
    };
    ((value << 16) | (n << 8) | (n + extra)) as u32
}

#[inline]
fn value(entry: u32, word: u64) -> usize {
    let n = (entry >> 8) & 255;
    let extra = (entry & 255) - n;
    ((entry >> 16) as usize) + (((word >> n) as usize) & ((1 << extra) - 1))
}

#[derive(Clone, Copy)]
enum Alphabet {
    Lengths,
    Literals,
    Distances,
}

const LITERAL_SLOTS: usize = 1024;

struct Trees {
    literals: Codes<LITERAL_SLOTS>,
    distances: Codes<256>,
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

fn dynamic(bits: &mut Bits<'_>) -> Result<Trees, AssetError> {
    let nl = 257 + bits.take(5)?;
    let nd = 1 + bits.take(5)?;
    let nc = 4 + bits.take(4)?;
    if nl > 286 || nd > 30 {
        return Err(invalid("reserved DEFLATE symbol count"));
    }
    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
    let mut sizes = [0; 19];
    for &i in &ORDER[..nc] {
        sizes[i] = bits.take(3)? as u8;
    }
    let codes = Codes::<128>::build(&sizes, Alphabet::Lengths)?;
    let mut lengths = [0; 286 + 30];
    let mut pos = 0;
    while pos < nl + nd {
        let entry = codes.read(bits.word())?;
        let symbol = (entry >> 16) as usize;
        bits.advance((entry & 255) as usize)?;
        let (size, count) = match symbol {
            0..=15 => (symbol as u8, 1),
            16 if pos > 0 => (lengths[pos - 1], 3 + bits.take(2)?),
            17 => (0, 3 + bits.take(3)?),
            18 => (0, 11 + bits.take(7)?),
            _ => return Err(invalid("missing previous DEFLATE length")),
        };
        if pos + count > nl + nd {
            return Err(invalid("too many DEFLATE lengths"));
        }
        lengths[pos..pos + count].fill(size);
        pos += count;
    }
    if lengths[256] == 0 {
        return Err(invalid("missing DEFLATE end code"));
    }
    Ok(Trees {
        literals: Codes::build(&lengths[..nl], Alphabet::Literals)?,
        distances: Codes::build(&lengths[nl..pos], Alphabet::Distances)?,
    })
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

#[inline]
fn repeat(out: &mut [u8], at: usize, distance: usize, mut len: usize) {
    let start = at - distance;
    // Three is the shortest and most common match. For other short
    // disjoint copies use one word. Bytes beyond the match stay outside
    // history and will be overwritten or truncated before parsing.
    if len == 3 && distance >= 3 {
        out.copy_within(start..start + 3, at);
        return;
    }
    if distance >= 8 && len <= 8 && out.len() - at >= 8 {
        out.copy_within(start..start + 8, at);
        return;
    }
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

fn compressed<const PARTIAL: bool>(
    bits: &mut Bits<'_>,
    out: &mut Vec<u8>,
    written: &mut usize,
    trees: &Trees,
    window: usize,
) -> Result<bool, AssetError> {
    let limit = if PARTIAL { PROBE } else { MAX_DECOMPRESSED_SIZE };
    let mut dst = *written;
    let mut next = bits.pos / 8 + 8;
    let mut buf = bits.word();
    let mut left = 64 - (bits.pos & 7);
    loop {
        if dst + 258 > out.len() && out.len() < limit {
            let size = (dst + 258).max(4096).next_power_of_two().min(limit);
            out.resize(size, 0);
        }
        // Keep 56..63 valid bits after refill. Overlap the last byte
        // rather than serializing the next load on the next symbol.
        if left < 56 {
            if next + 8 <= bits.data.len() {
                let input = u64::from_le_bytes(*bits.data[next..].first_chunk::<8>().unwrap());
                buf |= input << left;
                next += (63 - left) / 8;
                left |= 56;
            } else {
                bits.seek(next * 8 - left)?;
                buf = bits.word();
                // Count all eight bytes here. At an unaligned tail we
                // still need up to 55 bits before the next refill. The
                // seek at the next refill or block end rejects padding.
                next = bits.pos / 8 + 8;
                left = 64 - (bits.pos & 7);
            }
        }
        let mut code = trees.literals.read(buf)?;
        if code < 256 << 16 {
            // One code up to 15 bits, followed by up to four direct
            // lookups (ten bits each), all from this one window.
            for _ in 0..5 {
                let n = (code & 255) as usize;
                if dst >= limit {
                    return Err(LARGE);
                }
                out[dst] = (code >> 16) as u8;
                buf >>= n;
                left -= n;
                dst += 1;
                if PARTIAL && dst == PROBE {
                    break;
                }
                code = trees.literals.lookup[buf as usize & (LITERAL_SLOTS - 1)];
                if code.wrapping_sub(1) >= 256 << 16 {
                    break;
                }
            }
        } else {
            if code >> 16 <= 257 {
                if code >> 16 == 257 {
                    return Err(invalid("reserved DEFLATE length"));
                }
                bits.pos = next * 8 - left;
                bits.advance((code & 255) as usize)?;
                *written = dst;
                return Ok(true);
            }
            let len = value(code, buf) - 256;
            let width = (code & 255) as usize;
            let other = buf >> width;
            let dist = trees.distances.read(other)?;
            let distance = value(dist, other);
            let width = width + (dist & 255) as usize;
            left -= width;
            buf >>= width;
            if distance == 0 || distance > dst || distance > window {
                return Err(invalid("DEFLATE match outside history"));
            }
            if dst + len > MAX_DECOMPRESSED_SIZE {
                return Err(LARGE);
            }
            repeat(out, dst, distance, len.min(limit - dst));
            dst += len;
        }
        if PARTIAL && dst >= PROBE {
            bits.seek(next * 8 - left)?;
            return Ok(false);
        }
    }
}

fn decode<const PARTIAL: bool>(input: &[u8], out: &mut Vec<u8>) -> Result<bool, AssetError> {
    out.clear();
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
                let trees = dynamic(&mut bits)?;
                compressed::<PARTIAL>(&mut bits, out, &mut written, &trees, window)?
            }
            _ => return Err(invalid("reserved DEFLATE block")),
        };
        if !complete {
            return Ok(false);
        }
        if header & 1 != 0 {
            break;
        }
    }
    out.truncate(written);
    if bits.bytes(4)? != adler(out).to_be_bytes() {
        return Err(invalid("zlib checksum mismatch"));
    }
    Ok(true)
}

// Sum eight independent columns before weighting them for Adler-32.
// At most 256 rows keep each column within u16 and the full sum within u32.
fn adler(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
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
