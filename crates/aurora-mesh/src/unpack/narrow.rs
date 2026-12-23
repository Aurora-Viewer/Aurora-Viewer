//! The kernels for processors with SSE4.1. AVX alone is no gain for them: where it comes without AVX2 (Sandy Bridge, Ivy Bridge), putting
//! two halves together costs what eight lanes save, and these were measured faster there.

use super::{BLOCK, EXCESS, Stream};
use std::arch::x86_64::*;

/// `floats` words of `stream` to `out`, their lanes taking `range` and `min` in turn.
///
/// # Safety
/// SSE4.1; `stream` holds `floats` words; `N` divides 24; `out` is valid for writing `max(floats, 24)` floats.
#[target_feature(enable = "sse4.1")]
pub unsafe fn unpack_sse<const N: usize>(stream: Stream<'_>, floats: usize, range: &[f32; N], min: &[f32; N], out: *mut f32) {
    // Lane `i` of a block is component `i % N`: the same vectors serve every block.
    let ranges: [f32; BLOCK] = std::array::from_fn(|i| range[i % N] * (1.0 / 65536.0));
    let mins: [f32; BLOCK] = std::array::from_fn(|i| min[i % N]);
    let mut padded = [0u8; BLOCK * 2];
    let mut src = stream.readable().as_ptr();
    if stream.readable().len() < BLOCK * 2 {
        padded[..floats * 2].copy_from_slice(&stream.bytes()[..floats * 2]);
        src = padded.as_ptr();
    }
    let last = floats.saturating_sub(BLOCK);
    let mut at = 0;
    // SAFETY: SSE4.1; 24 words are readable from `at` on, and as many floats writable.
    unsafe {
        let ranges: [__m128; 6] = std::array::from_fn(|i| _mm_loadu_ps(ranges.as_ptr().add(i * 4)));
        let mins: [__m128; 6] = std::array::from_fn(|i| _mm_loadu_ps(mins.as_ptr().add(i * 4)));
        let excess = _mm_set1_ps(EXCESS);
        loop {
            for lane in 0..6 {
                let i = at + lane * 4;
                let x = _mm_cvtepi32_ps(_mm_cvtepu16_epi32(_mm_loadl_epi64(src.add(i * 2).cast())));
                let q = _mm_add_ps(_mm_mul_ps(x, excess), x);
                _mm_storeu_ps(out.add(i), _mm_add_ps(_mm_mul_ps(q, ranges[lane]), mins[lane]));
            }
            if at == last {
                return;
            }
            // The last block overlaps the one before: `last` is a multiple of `N`, so its lanes are in phase.
            at = (at + BLOCK).min(last);
        }
    }
}

/// Copies the words and says which is the greatest.
///
/// # Safety
/// SSE4.1; at least 8 words; `out` is valid for writing as many.
#[target_feature(enable = "sse4.1")]
pub unsafe fn copy_max_sse(words: &[[u8; 2]], out: *mut u16) -> u16 {
    let n = words.len();
    let src = words.as_ptr();
    // SAFETY: `at + 8 <= n` for each `copy`; SSE4.1.
    unsafe {
        let copy = |at: usize| {
            let x = _mm_loadu_si128(src.add(at).cast());
            _mm_storeu_si128(out.add(at).cast(), x);
            x
        };
        let (mut a, mut b) = (copy(0), copy(n - 8));
        let mut at = 8;
        while at + 16 <= n {
            a = _mm_max_epu16(a, copy(at));
            b = _mm_max_epu16(b, copy(at + 8));
            at += 16;
        }
        if at + 8 <= n {
            a = _mm_max_epu16(a, copy(at));
        }
        // The least of the complements is the complement of the greatest.
        let least = _mm_minpos_epu16(_mm_xor_si128(_mm_max_epu16(a, b), _mm_set1_epi16(-1)));
        !(_mm_cvtsi128_si32(least) as u16)
    }
}

/// Sixteen reals side by side, a tag before each, to floats.
#[target_feature(enable = "ssse3")]
pub fn reals_sse(row: &[u8; 144]) -> [f32; 16] {
    let mut out = [0.0; 16];
    let swap = _mm_setr_epi8(7, 6, 5, 4, 3, 2, 1, 0, 15, 14, 13, 12, 11, 10, 9, 8);
    let two = |at: usize| {
        // SAFETY: `at` is 126 at most: the 17 bytes after the tag there are in the row.
        let x = unsafe {
            let first = _mm_castsi128_pd(_mm_loadl_epi64(row.as_ptr().add(at + 1).cast()));
            _mm_loadh_pd(first, row.as_ptr().add(at + 10).cast())
        };
        _mm_cvtpd_ps(_mm_castsi128_pd(_mm_shuffle_epi8(_mm_castpd_si128(x), swap)))
    };
    for i in 0..4 {
        let x = _mm_movelh_ps(two(i * 36), two(i * 36 + 18));
        // SAFETY: four floats of sixteen.
        unsafe { _mm_storeu_ps(out.as_mut_ptr().add(i * 4), x) };
    }
    out
}
