//! What `tables` and `header` do with 16-byte vectors, and the checksum: SSE2 with the byte shuffle and the multiply-add of SSSE3.

use super::super::adler::{KEEP, M, SAFE, portable};
use super::LENS;
use super::header::Table;
use super::tables::{Counts, Shape, Tables};
use std::arch::x86_64::*;

/// `Tables::build` with these vectors.
#[target_feature(enable = "ssse3")]
pub(super) fn build(tables: &mut Tables, lens: &mut [u8; LENS], literals: usize, shape: Shape) -> Result<(), &'static str> {
    tables.build::<true>(lens, literals, shape)
}

/// Reverses the bits of eight numbers.
#[target_feature(enable = "ssse3")]
#[inline]
fn reverse(v: __m128i) -> __m128i {
    let low = _mm_setr_epi8(0, -128, 64, -64, 32, -96, 96, -32, 16, -112, 80, -48, 48, -80, 112, -16);
    let high = _mm_setr_epi8(0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15);
    let mask = _mm_set1_epi8(15);
    let a = _mm_shuffle_epi8(low, _mm_and_si128(v, mask));
    let b = _mm_shuffle_epi8(high, _mm_and_si128(_mm_srli_epi16(v, 4), mask));
    let v = _mm_or_si128(a, b);
    _mm_or_si128(_mm_slli_epi16(v, 8), _mm_srli_epi16(v, 8))
}

/// See `tables::count`.
#[target_feature(enable = "ssse3")]
#[inline]
pub(super) fn count(lens: &[u8; 288], dist_lens: &[u8; 32]) -> Counts {
    // SAFETY: SSE2; the loads are within the arrays.
    unsafe {
        let at = |i: usize| _mm_loadu_si128(lens.as_ptr().add(16 * i).cast());
        let far = |i: usize| _mm_loadu_si128(dist_lens.as_ptr().add(16 * i).cast());
        let mut max = _mm_max_epu8(far(0), far(1));
        for i in 0..18 {
            max = _mm_max_epu8(max, at(i));
        }
        let max = _mm_max_epu8(max, _mm_unpackhi_epi64(max, max));
        let max = (_mm_cvtsi128_si64(max) as u64).to_le_bytes().into_iter().max().unwrap_or(0);
        let mut counts = [[0u8; 8]; 16];
        for (n, counts) in counts.iter_mut().enumerate().take(max as usize + 1).skip(1) {
            let n = _mm_set1_epi8(n as i8);
            let zero = _mm_setzero_si128();
            // The sum of up to 64 bytes 0 or -1, changed of sign.
            let two = |a, b| _mm_add_epi8(_mm_cmpeq_epi8(a, n), _mm_cmpeq_epi8(b, n));
            let sum = |v| _mm_sad_epu8(_mm_sub_epi8(zero, v), zero);
            let four = |i| sum(_mm_add_epi8(two(at(i), at(i + 1)), two(at(i + 2), at(i + 3))));
            // Two sums of 8 bytes each: in 16-bit lanes 0 and 4. Four of them side by side, then their halves added.
            let (a, b, c, d) = (four(0), four(4), four(8), four(12));
            let (e, f) = (sum(two(at(16), at(17))), sum(two(far(0), far(1))));
            let ab = _mm_add_epi16(_mm_unpacklo_epi32(a, b), _mm_unpackhi_epi32(a, b));
            let cd = _mm_add_epi16(_mm_unpacklo_epi32(c, d), _mm_unpackhi_epi32(c, d));
            let ef = _mm_add_epi16(_mm_unpacklo_epi32(e, f), _mm_unpackhi_epi32(e, f));
            // 32-bit lanes: a b, c d, e f.
            let v = _mm_packs_epi32(_mm_unpacklo_epi64(ab, cd), ef);
            _mm_storel_epi64(counts.as_mut_ptr().cast(), _mm_packus_epi16(v, v));
        }
        counts
    }
}

/// See `tables::Order::reversed`.
#[target_feature(enable = "ssse3")]
#[inline]
pub(super) fn reversed(first: &[u32; 17], start: &[u32; 17]) -> [u16; 296] {
    let mut codes = std::mem::MaybeUninit::<[u16; 296]>::uninit();
    let to = codes.as_mut_ptr().cast::<u16>();
    // SAFETY: there are 288 symbols at most, written by eights from the first rank of each length, the
    // last write starting before the end; every rank below the number of symbols is written, and the others are set first.
    unsafe {
        let count = start[16] as usize;
        to.add(count).write_bytes(0, 296 - count);
        for n in 1..16 {
            let (from, end) = (start[n] as usize, start[n + 1] as usize);
            if from == end {
                continue;
            }
            let step = _mm_set1_epi16((0x10000u32 >> n) as i16);
            let mut v = _mm_add_epi16(
                _mm_set1_epi16(first[n] as i16),
                _mm_mullo_epi16(step, _mm_setr_epi16(0, 1, 2, 3, 4, 5, 6, 7)),
            );
            let step = _mm_slli_epi16(step, 3);
            for rank in (from..end).step_by(8) {
                _mm_storeu_si128(to.add(rank).cast(), reverse(v));
                v = _mm_add_epi16(v, step);
            }
        }
        codes.assume_init()
    }
}

/// The entries of indices from 0 on, 64 for each of the `rows` of `Tables::seconds`, from bytes 0 (with the top bits of bytes 3) and 1.
#[target_feature(enable = "ssse3")]
#[inline]
pub(super) fn assemble(marked: &[u8], values: &[u8], rows: &[u64], entries: &mut [u32]) {
    let tables = marked.as_chunks::<64>().0.iter().zip(values.as_chunks::<64>().0);
    for ((row, (marked, values)), entries) in rows.iter().zip(tables).zip(entries.as_chunks_mut::<64>().0) {
        let row = _mm_set_epi64x(0, *row as i64);
        let zero = _mm_setzero_si128();
        for i in (0..64).step_by(16) {
            // SAFETY: 16 bytes from `i`, 48 at most, of arrays of 64.
            let (marked, values) = unsafe {
                (
                    _mm_loadu_si128(marked.as_ptr().add(i).cast()),
                    _mm_loadu_si128(values.as_ptr().add(i).cast()),
                )
            };
            // Under 0 or over 8 for what is not a literal: the shuffle gives 0.
            let second = _mm_shuffle_epi8(row, _mm_sub_epi8(marked, _mm_set1_epi8(6)));
            let n = _mm_and_si128(marked, _mm_set1_epi8(63));
            let used = _mm_add_epi8(n, second);
            let written = _mm_add_epi8(_mm_cmpeq_epi8(second, zero), _mm_set1_epi8(2));
            // Bits 16-23 of a match must be 0. How many bytes it writes is not read.
            let first = _mm_andnot_si128(_mm_cmpgt_epi8(zero, marked), n);
            let top = _mm_or_si128(_mm_sub_epi8(marked, n), written);
            let (a, b) = (_mm_unpacklo_epi8(used, values), _mm_unpackhi_epi8(used, values));
            let (c, d) = (_mm_unpacklo_epi8(first, top), _mm_unpackhi_epi8(first, top));
            // SAFETY: 16 entries from `i`, 48 at most, of an array of 64.
            unsafe {
                let to = entries.as_mut_ptr().add(i).cast::<__m128i>();
                _mm_storeu_si128(to, _mm_unpacklo_epi16(a, c));
                _mm_storeu_si128(to.add(1), _mm_unpackhi_epi16(a, c));
                _mm_storeu_si128(to.add(2), _mm_unpacklo_epi16(b, d));
                _mm_storeu_si128(to.add(3), _mm_unpackhi_epi16(b, d));
            }
        }
    }
}

/// From the first entry of each code in `ones`: the others, and the cells of the plain lengths.
#[target_feature(enable = "ssse3")]
#[inline]
pub(super) fn cells(t: &mut Table) {
    // SAFETY: loads and stores within the two arrays, of 256 entries each.
    unsafe {
        let ones = t.ones.as_mut_ptr().cast::<__m128i>();
        let zero = _mm_setzero_si128();
        // An entry that no code of its bits has is that of one bit less.
        let or = |v: __m128i, below: __m128i| _mm_or_si128(v, _mm_and_si128(_mm_cmpeq_epi8(v, zero), below));
        let mut v = _mm_loadu_si128(ones);
        v = or(
            v,
            _mm_shuffle_epi8(v, _mm_setr_epi8(-1, 0, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1)),
        );
        v = or(
            v,
            _mm_shuffle_epi8(v, _mm_setr_epi8(-1, -1, 0, 1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1, -1)),
        );
        v = or(
            v,
            _mm_shuffle_epi8(v, _mm_setr_epi8(-1, -1, -1, -1, 0, 1, 2, 3, -1, -1, -1, -1, -1, -1, -1, -1)),
        );
        v = or(v, _mm_slli_si128(v, 8));
        _mm_storeu_si128(ones, v);
        for half in [1, 2, 4] {
            for i in 0..half {
                let below = _mm_loadu_si128(ones.add(i));
                _mm_storeu_si128(ones.add(half + i), or(_mm_loadu_si128(ones.add(half + i)), below));
            }
        }
        for i in 0..8 {
            _mm_storeu_si128(ones.add(8 + i), _mm_loadu_si128(ones.add(i)));
        }

        // The second one of a pair: a plain length of 4 bits at most.
        let (seven, fifteen) = (_mm_set1_epi8(7), _mm_set1_epi8(15));
        let plain = _mm_cmpeq_epi8(_mm_and_si128(v, _mm_set1_epi8(-128)), zero);
        let short = _mm_cmpgt_epi8(_mm_set1_epi8(5), _mm_and_si128(v, seven));
        let seconds = _mm_and_si128(v, _mm_and_si128(plain, short));
        // 2^(8 - n).
        let powers = _mm_setr_epi8(0, -128, 64, 32, 16, 8, 4, 2, 0, 0, 0, 0, 0, 0, 0, 0);
        let mut index = _mm_setr_epi8(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15);
        for h in 0..16 {
            let one = _mm_loadu_si128(ones.add(h));
            let n = _mm_and_si128(one, seven);
            let first = _mm_and_si128(_mm_srli_epi16(one, 3), fifteen);
            // The index without the first code.
            let power = _mm_shuffle_epi8(powers, n);
            let low = _mm_mullo_epi16(_mm_unpacklo_epi8(index, zero), _mm_unpacklo_epi8(power, zero));
            let high = _mm_mullo_epi16(_mm_unpackhi_epi8(index, zero), _mm_unpackhi_epi8(power, zero));
            let rest = _mm_packus_epi16(_mm_srli_epi16(low, 8), _mm_srli_epi16(high, 8));
            let two = _mm_shuffle_epi8(seconds, _mm_and_si128(rest, fifteen));
            // Both, if there is a second one and its bits are known.
            let n2 = _mm_and_si128(two, seven);
            let both = _mm_andnot_si128(_mm_cmpeq_epi8(two, zero), _mm_cmpgt_epi8(_mm_set1_epi8(9), _mm_add_epi8(n, n2)));
            let used = _mm_add_epi8(n, _mm_and_si128(both, n2));
            let second = _mm_and_si128(_mm_srli_epi16(two, 3), fifteen);
            let second = _mm_or_si128(_mm_and_si128(both, second), _mm_andnot_si128(both, first));
            // 16 or 32 more.
            let times = _mm_sub_epi8(_mm_set1_epi8(16), _mm_and_si128(both, _mm_set1_epi8(-16)));
            let first = _mm_or_si128(first, times);
            let (a, b) = (_mm_unpacklo_epi8(used, used), _mm_unpackhi_epi8(used, used));
            let (c, d) = (_mm_unpacklo_epi8(first, second), _mm_unpackhi_epi8(first, second));
            let cells = t.cells.as_mut_ptr().add(16 * h).cast::<__m128i>();
            _mm_storeu_si128(cells, _mm_unpacklo_epi16(a, c));
            _mm_storeu_si128(cells.add(1), _mm_unpackhi_epi16(a, c));
            _mm_storeu_si128(cells.add(2), _mm_unpacklo_epi16(b, d));
            _mm_storeu_si128(cells.add(3), _mm_unpackhi_epi16(b, d));
            index = _mm_add_epi8(index, _mm_set1_epi8(16));
        }
    }
}

/// Adler-32, 32 bytes a turn. See `adler`.
#[target_feature(enable = "ssse3")]
pub(super) fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    let weights = _mm_setr_epi8(16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1);
    let (zero, ones) = (_mm_setzero_si128(), _mm_set1_epi16(1));
    let (body, rest) = data.as_chunks::<32>();
    let Some(last) = data.last_chunk::<32>() else {
        return portable(1, 0, data);
    };
    let sum = |v: __m128i| {
        let v = _mm_add_epi32(v, _mm_shuffle_epi32(v, 0b01_00_11_10));
        _mm_cvtsi128_si32(_mm_add_epi32(v, _mm_shuffle_epi32(v, 0b10_11_00_01))) as u32
    };
    for part in body.chunks(SAFE / 32) {
        let n = part.len() as u32;
        // `bytes`: sum of the bytes seen; `before`: sum over the blocks of `bytes` before each; `first`: the first halves' bytes, which
        // weigh 16 more; `tri`: bytes weighted 16..1.
        let (mut bytes, mut before, mut first, mut tri) = (zero, zero, zero, zero);
        for x in part {
            // SAFETY: `x` is 32 bytes.
            let (u, v) = unsafe { (_mm_loadu_si128(x.as_ptr().cast()), _mm_loadu_si128(x.as_ptr().add(16).cast())) };
            before = _mm_add_epi32(before, bytes);
            let s = _mm_sad_epu8(u, zero);
            first = _mm_add_epi32(first, s);
            bytes = _mm_add_epi32(bytes, _mm_add_epi32(s, _mm_sad_epu8(v, zero)));
            let w = _mm_add_epi16(_mm_maddubs_epi16(u, weights), _mm_maddubs_epi16(v, weights));
            // At most 2 * 255 * 31 = 15,810 in 16 bits.
            tri = _mm_add_epi32(tri, _mm_madd_epi16(w, ones));
        }
        b = (b + 32 * n * a + 32 * sum(before) + 16 * sum(first) + sum(tri)) % M;
        a = (a + sum(bytes)) % M;
    }
    // The bytes left are the end of the last 32, where their weights are right too; the ones before them, already counted, are cleared.
    // No loop to leave at a place that cannot be predicted.
    // SAFETY: 32 bytes at `last`; 32 in `KEEP` from `rest.len() < 32`.
    let (u, v) = unsafe {
        let (last, keep) = (last.as_ptr().cast::<__m128i>(), KEEP.as_ptr().add(rest.len()).cast::<__m128i>());
        (
            _mm_and_si128(_mm_loadu_si128(last), _mm_loadu_si128(keep)),
            _mm_and_si128(_mm_loadu_si128(last.add(1)), _mm_loadu_si128(keep.add(1))),
        )
    };
    let w = _mm_add_epi16(_mm_maddubs_epi16(u, weights), _mm_maddubs_epi16(v, weights));
    let first = sum(_mm_sad_epu8(u, zero));
    b = (b + rest.len() as u32 * a + 16 * first + sum(_mm_madd_epi16(w, ones))) % M;
    a = (a + first + sum(_mm_sad_epu8(v, zero))) % M;
    b << 16 | a
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_checksum_as_the_plain_one() {
        if !is_x86_feature_detected!("ssse3") {
            return;
        }
        let mixed: Vec<u8> = (0..20_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        for data in [vec![255; 20_000], mixed] {
            for n in (0..300).chain(5400..5700).chain([11_104, 19_999, 20_000]) {
                let data = &data[data.len() - n..];
                // SAFETY: just detected.
                assert_eq!(unsafe { adler32(data) }, portable(1, 0, data), "{n} bytes");
            }
        }
    }
}
