//! The parts of `canon` worth writing for AVX2, with the same results as their portable versions; and the search for the second literals of
//! `codes`, which only pays with it.

use super::canon::Canon;
use super::codes::{ALONE, IS_MATCH, PAIR};
use std::arch::x86_64::*;
use std::hint::select_unpredictable;

/// `canon::count`.
#[target_feature(enable = "avx2")]
pub(super) fn count(lens: &[u8; 288], dist_lens: &[u8; 32]) -> [[u16; 4]; 16] {
    // SAFETY: 32 bytes.
    let load = |x: &[u8; 32]| unsafe { _mm256_loadu_si256(x.as_ptr().cast()) };
    let v: [__m256i; 9] = std::array::from_fn(|i| load(&lens.as_chunks::<32>().0[i]));
    let d = load(dist_lens);
    let zero = _mm256_setzero_si256();
    let mut counts = [[0; 4]; 16];
    for (n, counts) in counts.iter_mut().enumerate().skip(1) {
        let n = _mm256_set1_epi8(n as i8);
        // Bytes at -1 where the length is `n`; their absolute difference with 0 taken from 0 counts them.
        let is = |i: usize| _mm256_cmpeq_epi8(v[i], n);
        let sum = |x| _mm256_sad_epu8(_mm256_sub_epi8(zero, x), zero);
        let part = |i: usize| sum(_mm256_add_epi8(_mm256_add_epi8(is(i), is(i + 1)), is(i + 2)));
        // The four sums side by side in 16 bits, then the four lanes together.
        let two = _mm256_or_si256(part(0), _mm256_slli_epi64(part(3), 16));
        let four = _mm256_or_si256(_mm256_slli_epi64(part(6), 32), _mm256_slli_epi64(sum(_mm256_cmpeq_epi8(d, n)), 48));
        let all = _mm256_or_si256(two, four);
        let all = _mm_add_epi64(_mm256_castsi256_si128(all), _mm256_extracti128_si256(all, 1));
        let all = _mm_cvtsi128_si64(_mm_add_epi64(all, _mm_unpackhi_epi64(all, all))) as u64;
        *counts = [all as u16, (all >> 16) as u16, (all >> 32) as u16, (all >> 48) as u16];
    }
    counts
}

/// `canon::complete` from a level of 8 cells at least.
#[target_feature(enable = "avx2")]
pub(super) fn complete(table: &mut [u32], from: u32, bits: u32, empty: u32) {
    let empty = _mm256_set1_epi32(empty as i32);
    for i in from..bits {
        let (low, high) = table.split_at_mut(1 << i);
        for (low, high) in low.as_chunks::<8>().0.iter().zip(high.as_chunks_mut::<8>().0) {
            // SAFETY: loads and stores of 32 bytes in arrays of that size.
            unsafe {
                let (l, h) = (_mm256_loadu_si256(low.as_ptr().cast()), _mm256_loadu_si256(high.as_ptr().cast()));
                let repeated = _mm256_cmpeq_epi32(h, empty);
                _mm256_storeu_si256(high.as_mut_ptr().cast(), _mm256_blendv_epi8(h, l, repeated));
            }
        }
    }
}

/// `canon::complete` from a level of 4 cells at least.
#[target_feature(enable = "avx2")]
pub(super) fn complete_u64(table: &mut [u64], from: u32, bits: u32, empty: u64) {
    let empty = _mm256_set1_epi64x(empty as i64);
    for i in from..bits {
        let (low, high) = table.split_at_mut(1 << i);
        for (low, high) in low.as_chunks::<4>().0.iter().zip(high.as_chunks_mut::<4>().0) {
            // SAFETY: loads and stores of 32 bytes in arrays of that size.
            unsafe {
                let (l, h) = (_mm256_loadu_si256(low.as_ptr().cast()), _mm256_loadu_si256(high.as_ptr().cast()));
                let repeated = _mm256_cmpeq_epi64(h, empty);
                _mm256_storeu_si256(high.as_mut_ptr().cast(), _mm256_blendv_epi8(h, l, repeated));
            }
        }
    }
}

/// Finds the second literals: from the entries' `used`, marked, where only the first one of each code is written, to the final `used` and
/// `first`. `nodes` is for the work.
#[target_feature(enable = "avx2")]
#[inline]
pub(super) fn pairs(canon: &Canon, bits: u32, used: &mut [u8], first: &mut [u8], nodes: &mut [u8]) {
    let next = next_lengths(&canon.first, &canon.lens, canon.codes.as_flattened(), bits);
    complete_used(used, nodes, bits);
    pair(used, first, nodes, &next);
}

/// `node` of an entry that is not a literal.
const NO_NODE: u8 = 64;
/// Nodes that have four bits or more: they do not follow the bits after.
const DEEP: u8 = 16;

/// The nodes of 32 entries by the length of their literal's code, 5 standing for more.
static FIRST_NODES: [[u8; 32]; 6] = {
    let mut t = [[1; 32]; 6];
    let mut i = 0;
    while i < 32 {
        let mut n = 1;
        while n < 5 {
            // The bits `n..5` of the index, at most four.
            let mut bit = n;
            while bit < 5 && bit < n + 4 {
                t[n][i] = t[n][i] << 1 | (i >> bit & 1) as u8;
                bit += 1;
            }
            n += 1;
        }
        i += 1;
    }
    t
};

/// Completes `used` like `complete`, and works out for each literal's entry what its index tells about the next code: `nodes[i]` is a 1
/// followed by the first bits of that code, at most four, first bit on top.
#[target_feature(enable = "avx2")]
#[inline]
fn complete_used(used: &mut [u8], nodes: &mut [u8], bits: u32) {
    // The first 32 entries one by one: small loads after small stores, nothing waits.
    let (first, first_nodes) = (&mut used[..32], &mut nodes[..32]);
    for i in 1..32usize {
        let below = first[i - (1 << i.ilog2())];
        first[i] = select_unpredictable(first[i] == 0, below, first[i]);
    }
    for (i, (node, &n)) in first_nodes.iter_mut().zip(first.iter()).enumerate() {
        *node = select_unpredictable(n < IS_MATCH, FIRST_NODES[n.min(5) as usize][i], NO_NODE);
    }
    for i in 5..bits {
        level(used, nodes, i);
    }
}

/// Level `i` of `complete_used`, 32 entries at a time. The next bit of the index is 0 in the low half and 1 in the high one: one more bit
/// of the next code, after the entries' own codes.
#[target_feature(enable = "avx2")]
fn level(used: &mut [u8], nodes: &mut [u8], i: u32) {
    let (low, high) = used.split_at_mut(1 << i);
    let (low_nodes, high_nodes) = nodes.split_at_mut(1 << i);
    let (low, low_nodes) = (low.as_chunks::<32>().0, low_nodes.as_chunks_mut::<32>().0);
    let (high, high_nodes) = (high.as_chunks_mut::<32>().0, high_nodes.as_chunks_mut::<32>().0);
    let (zero, one) = (_mm256_setzero_si256(), _mm256_set1_epi8(1));
    let (literals, not_deep) = (_mm256_set1_epi8(31), _mm256_set1_epi8(DEEP as i8 - 1));
    let others = _mm256_set1_epi8(NO_NODE as i8 - 1);
    for (((low, high), low_node), high_node) in low.iter().zip(high).zip(low_nodes).zip(high_nodes) {
        // SAFETY: loads and stores of 32 bytes in arrays of that size.
        unsafe {
            let h = _mm256_loadu_si256(high.as_ptr().cast());
            let node = _mm256_loadu_si256(low_node.as_ptr().cast());
            let repeated = _mm256_cmpeq_epi8(h, zero);
            let grows = _mm256_andnot_si256(_mm256_cmpgt_epi8(node, not_deep), repeated);
            let node = _mm256_add_epi8(node, _mm256_and_si256(node, grows));
            _mm256_storeu_si256(low_node.as_mut_ptr().cast(), node);
            // The entries' own first nodes: 0 for a repeated one, 1 for a literal, `NO_NODE` for the others.
            let own = _mm256_add_epi8(_mm256_min_epu8(h, one), _mm256_and_si256(_mm256_cmpgt_epi8(h, literals), others));
            let node = _mm256_and_si256(_mm256_or_si256(node, _mm256_and_si256(grows, one)), repeated);
            _mm256_storeu_si256(high_node.as_mut_ptr().cast(), _mm256_or_si256(node, own));
            let low = _mm256_loadu_si256(low.as_ptr().cast());
            _mm256_storeu_si256(high.as_mut_ptr().cast(), _mm256_or_si256(h, _mm256_and_si256(low, repeated)));
        }
    }
}

/// Length of the next code for each node, 0 when the bits do not tell it or when it may not be a literal. It is `bits` at most: the
/// second look at the table is within it. And when `q` bits tell, the codes that start with them are 256 literals at most, of one length:
/// `q + 8` bits at most.
#[target_feature(enable = "avx2")]
#[inline]
fn next_lengths(first: &[u32; 17], lens: &[u8; 288], codes: &[u16], bits: u32) -> [u8; 32] {
    /// The values of four bits that a code of this length covers, from its own first four.
    const COVERED: [u16; 16] = [0, 0xff, 0xf, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1];
    let mut t = [0u8; 32];
    let four = &mut t[16..];
    // The four first bits of the codes of `n` bits, when these are all the codes that start so.
    for n in 1..=bits as usize {
        let (from, to) = (first[n].div_ceil(4096) as u8, (first[n + 1] / 4096) as u8);
        for (q, t) in four.iter_mut().enumerate() {
            *t |= if (q as u8 >= from) & ((q as u8) < to) { n as u8 } else { 0 };
        }
    }
    let mut others = 0u16;
    for (&n, &code) in lens[256..].iter().zip(&codes[256..]) {
        others |= COVERED[n as usize & 15] << (code >> 12);
    }
    for (q, t) in four.iter_mut().enumerate() {
        *t = if others >> q & 1 == 1 { 0 } else { *t };
    }
    for node in (1..16).rev() {
        let (a, b) = (t[2 * node], t[2 * node + 1]);
        t[node] = if a == b { a } else { 0 };
    }
    t
}

/// Last pass on the entries: `used` without its marks and with the bits of the second literal, and `first`.
#[target_feature(enable = "avx2")]
fn pair(used: &mut [u8], first: &mut [u8], nodes: &[u8], next: &[u8; 32]) {
    // SAFETY: two halves of 16 bytes.
    let (shallow, deep) = unsafe {
        let t = _mm256_loadu_si256(next.as_ptr().cast());
        (_mm256_permute4x64_epi64(t, 0x44), _mm256_permute4x64_epi64(t, 0xee))
    };
    let (alone, mark, low) = (_mm256_set1_epi8(ALONE as i8), _mm256_set1_epi8(PAIR as i8), _mm256_set1_epi8(31));
    for ((used, first), node) in used
        .as_chunks_mut::<32>()
        .0
        .iter_mut()
        .zip(first.as_chunks_mut::<32>().0)
        .zip(nodes.as_chunks::<32>().0)
    {
        // SAFETY: loads and stores of 32 bytes in arrays of that size.
        unsafe {
            let node = _mm256_loadu_si256(node.as_ptr().cast());
            let marks = _mm256_loadu_si256(used.as_ptr().cast());
            let slow = _mm256_cmpgt_epi8(marks, alone);
            let n = _mm256_andnot_si256(slow, _mm256_and_si256(marks, low));
            // Bit 4 of the node chooses the half; `NO_NODE` reads index 0, which holds 0.
            let (a, b) = (_mm256_shuffle_epi8(shallow, node), _mm256_shuffle_epi8(deep, node));
            let second = _mm256_blendv_epi8(a, b, _mm256_slli_epi16(node, 3));
            let none = _mm256_cmpeq_epi8(second, _mm256_setzero_si256());
            _mm256_storeu_si256(used.as_mut_ptr().cast(), _mm256_add_epi8(n, second));
            let two = _mm256_andnot_si256(none, _mm256_or_si256(n, mark));
            _mm256_storeu_si256(
                first.as_mut_ptr().cast(),
                _mm256_or_si256(two, _mm256_and_si256(none, _mm256_blendv_epi8(alone, marks, slow))),
            );
        }
    }
}
