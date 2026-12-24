//! The kernels for AVX2 and FMA.

use super::{BLOCK, EXCESS, Stream, Turns};
use std::arch::x86_64::*;

/// `floats` words of `stream` to `out`, their lanes taking `range` and `min` in turn.
///
/// # Safety
/// AVX2 and FMA; `stream` holds `floats` words; `N` divides 24; `out` is valid for writing `max(floats, 24)` floats.
#[target_feature(enable = "avx2,fma")]
pub unsafe fn unpack<const N: usize>(stream: Stream<'_>, floats: usize, range: &[f32; N], min: &[f32; N], out: *mut f32) {
    // Lane `i` of a block is component `(phase + i) % N`: the same three vectors serve every block.
    let turns = |v: &[f32; N], phase: usize| {
        let first: [f32; 8] = std::array::from_fn(|i| if i < N { v[i] } else { 0.0 });
        // SAFETY: a load of eight floats.
        let first = unsafe { _mm256_loadu_ps(first.as_ptr()) };
        [0, 8, 16].map(|lane| {
            // SAFETY: a load of eight integers; `phase < 8`.
            let turn = unsafe { _mm256_loadu_si256(Turns::<N>::ALL.0.as_ptr().add(phase + lane).cast()) };
            _mm256_permutevar8x32_ps(first, turn)
        })
    };
    let unscale = _mm256_set1_ps(1.0 / 65536.0);
    let scaled = |phase: usize| (turns(range, phase).map(|r| _mm256_mul_ps(r, unscale)), turns(min, phase));
    let excess = _mm256_set1_ps(EXCESS);
    // Words to 32 bits. The load that repeats and this shuffle have more units than the extension from memory.
    let spread = _mm256_setr_epi8(
        0, 1, -1, -1, 2, 3, -1, -1, 4, 5, -1, -1, 6, 7, -1, -1, 8, 9, -1, -1, 10, 11, -1, -1, 12, 13, -1, -1, 14, 15, -1, -1,
    );
    // SAFETY: each caller makes sure of it: 16 readable bytes at `src`.
    let eight = |src: *const u8, range: __m256, min: __m256| unsafe {
        let x = _mm256_shuffle_epi8(_mm256_broadcastsi128_si256(_mm_loadu_si128(src.cast())), spread);
        let x = _mm256_cvtepi32_ps(x);
        let q = _mm256_fmadd_ps(x, excess, x);
        _mm256_add_ps(_mm256_mul_ps(q, range), min)
    };
    let src = stream.readable().as_ptr();
    if floats >= BLOCK {
        let (ranges, mins) = scaled(0);
        // SAFETY: each caller makes sure of it: `at + 24 <= floats`, the size of the stream in words and of the output in floats; `at` is a
        // multiple of `N`.
        let block = |at: usize| unsafe {
            for lane in 0..3 {
                let i = at + lane * 8;
                _mm256_storeu_ps(out.add(i), eight(src.add(i * 2), ranges[lane], mins[lane]));
            }
        };
        let last = floats - BLOCK;
        // SAFETY: see above.
        block(0);
        if last > BLOCK * 2 {
            // Half of the stores would cross a cache line, which costs several: the first block, already there, is overlapped so that
            // they do not. An output that is not aligned for floats is not possible.
            let mut at = (out.addr().wrapping_neg() % 32) / 4;
            let (ranges, mins) = scaled(at);
            while at < last {
                // SAFETY: `at + 24 <= floats`; the output is aligned there.
                unsafe {
                    for lane in 0..3 {
                        let i = at + lane * 8;
                        _mm256_store_ps(out.add(i), eight(src.add(i * 2), ranges[lane], mins[lane]));
                    }
                }
                at += BLOCK;
            }
        } else {
            let mut at = BLOCK;
            while at < last {
                block(at);
                at += BLOCK;
            }
        }
        // It overlaps the one before: `last` is a multiple of `N`, so its lanes are in phase.
        block(last);
        return;
    }
    let mut padded = [0u8; BLOCK * 2];
    let src = if stream.readable().len() >= BLOCK * 2 {
        src
    } else {
        padded[..floats * 2].copy_from_slice(&stream.bytes()[..floats * 2]);
        padded.as_ptr()
    };
    let (ranges, mins) = scaled(0);
    for lane in 0..floats.div_ceil(8) {
        // SAFETY: 48 bytes are readable at `src` and 24 floats writable at `out`; `lane < 3`.
        unsafe { _mm256_storeu_ps(out.add(lane * 8), eight(src.add(lane * 16), ranges[lane], mins[lane])) };
    }
}

/// Copies the words and says which is the greatest.
///
/// # Safety
/// AVX2; at least 8 words; `out` is valid for writing as many.
#[target_feature(enable = "avx2")]
pub unsafe fn copy_max(words: &[[u8; 2]], out: *mut u16) -> u16 {
    let n = words.len();
    let src = words.as_ptr();
    let mut max = _mm_setzero_si128();
    if n >= 16 {
        // SAFETY: each caller makes sure of it: `at + 16 <= n`.
        let copy = |at: usize| unsafe {
            let x = _mm256_loadu_si256(src.add(at).cast());
            _mm256_storeu_si256(out.add(at).cast(), x);
            x
        };
        let (mut a, mut b) = (copy(0), copy(n - 16));
        // From here on the stores do not cross a cache line, and overlap the first.
        let mut at = match (out.addr().wrapping_neg() % 32) / 2 {
            0 => 16,
            n => n,
        };
        while at + 32 <= n {
            a = _mm256_max_epu16(a, copy(at));
            b = _mm256_max_epu16(b, copy(at + 16));
            at += 32;
        }
        if at + 16 <= n {
            a = _mm256_max_epu16(a, copy(at));
        }
        let wide = _mm256_max_epu16(a, b);
        max = _mm_max_epu16(_mm256_castsi256_si128(wide), _mm256_extracti128_si256(wide, 1));
    } else {
        for at in [0, n - 8] {
            // SAFETY: `at + 8 <= n`.
            let x = unsafe {
                let x = _mm_loadu_si128(src.add(at).cast());
                _mm_storeu_si128(out.add(at).cast(), x);
                x
            };
            max = _mm_max_epu16(max, x);
        }
    }
    // The least of the complements is the complement of the greatest.
    let least = _mm_minpos_epu16(_mm_xor_si128(max, _mm_set1_epi16(-1)));
    !(_mm_cvtsi128_si32(least) as u16)
}
