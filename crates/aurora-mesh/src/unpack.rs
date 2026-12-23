// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llmath/llvolume.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from October
// 2026 on (dates in the Git history). LGPL 2.1 code is distributed here under
// GPL-3.0-or-later.
// See NOTICE.md.

//! Quantised `u16` streams to `f32` vectors, and the index copy. Every kernel writes straight into the spare capacity of the
//! output, so nothing is filled with zeros first.
//!
//! The arithmetic to match is `(x as f32 / 65535.0) * range + min`, three roundings that must all stay. Only the division can be
//! replaced: `x / 65535 = x * 2^-16 * (1 + 2^-16 + 2^-32 + ...)`, so `x + x * (2^-16 + 2^-32)` is 65,536 times the quotient, rounded
//! once with a fused multiply-add. Without one, the product is rounded first, which keeps what the sum needs: `x` has 16 bits, so
//! the sum keeps the 8 first bits of the product at least, and the rest of it, never lost, breaks the ties the right way. Both equal the
//! scaled quotient for each of the 65,536 inputs (a test goes through them all). The kernels then take the scale out of `range`,
//! which is exact unless that makes it subnormal.
//!
//! Follows `LLVolume::unpackVolumeFacesInternal` (Second Life viewer, indra/llmath/llvolume.cpp, originally LGPL 2.1).

#[cfg(target_arch = "x86_64")]
use crate::cpu::{Path, path};
use crate::llsd::{Stream, reals};

#[cfg(target_arch = "x86_64")]
mod avx2;
#[cfg(target_arch = "x86_64")]
mod narrow;

/// The domain a stream of vectors was quantised over.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Domain<const N: usize> {
    pub min: [f32; N],
    pub range: [f32; N],
}

impl<const N: usize> Default for Domain<N> {
    fn default() -> Self {
        Self {
            min: [0.0; N],
            range: [0.0; N],
        }
    }
}

impl<const N: usize> Domain<N> {
    pub fn new(min: [f32; N], max: [f32; N]) -> Self {
        Self {
            min,
            range: std::array::from_fn(|i| max[i] - min[i]),
        }
    }
}

/// Normals are quantised over -1..1.
pub const NORMAL_DOMAIN: Domain<3> = Domain {
    min: [-1.0; 3],
    range: [2.0; 3],
};

/// Floats handled at once: 8 vectors of 3 or 12 of 2.
const BLOCK: usize = 24;
/// `65536 / 65535 - 1` cut after its second term; exactly an `f32`.
pub(crate) const EXCESS: f32 = 1.0 / 65536.0 + 1.0 / 65536.0 / 65536.0;

/// Empties `out` and gives it room for `count` elements. Growing in place would copy what it held, and take the slower way for
/// the usual case of a new vector.
#[inline(always)]
pub(crate) fn renew<T>(out: &mut Vec<T>, count: usize) {
    out.clear();
    if out.capacity() < count {
        *out = Vec::new();
        *out = Vec::with_capacity(count);
    }
}

/// Replaces `out` with `count` vectors. Words missing at the end of a short stream read as 0; those past `count` are ignored.
pub fn unpack<const N: usize>(stream: Stream<'_>, count: usize, domain: &Domain<N>, out: &mut Vec<[f32; N]>) {
    const { assert!(N > 0 && BLOCK.is_multiple_of(N) && N <= 4) };
    let floats = count * N;
    renew(out, count.max(BLOCK / N));
    #[cfg(target_arch = "x86_64")]
    if path() != Path::Portable && stream.len() >= floats * 2 && domain.range.iter().all(|&r| scales(r)) {
        let to = out.as_mut_ptr().cast();
        // SAFETY: the CPU has what the path is named after; the stream holds `floats` words; `out` has room for `floats` and for a block.
        unsafe {
            match path() {
                Path::Avx2 => avx2::unpack(stream, floats, &domain.range, &domain.min, to),
                _ => narrow::unpack_sse(stream, floats, &domain.range, &domain.min, to),
            }
            out.set_len(count);
        }
        return;
    }
    let words = stream.bytes().as_chunks::<2>().0;
    let words = &words[..floats.min(words.len())];
    // Lane `i` of a block is component `i % N`: one loop over a whole block, which the compiler makes vectors of.
    let ranges: [f32; BLOCK] = std::array::from_fn(|i| domain.range[i % N]);
    let mins: [f32; BLOCK] = std::array::from_fn(|i| domain.min[i % N]);
    let mut left = count;
    let mut blocks = words.chunks(BLOCK);
    while left > 0 {
        let mut x = [[0; 2]; BLOCK];
        if let Some(block) = blocks.next() {
            x[..block.len()].copy_from_slice(block);
        }
        let mut y = [0.0; BLOCK];
        for i in 0..BLOCK {
            y[i] = quotient(u16::from_le_bytes(x[i])) * ranges[i] + mins[i];
        }
        let vectors = &y.as_chunks::<N>().0[..left.min(BLOCK / N)];
        out.extend_from_slice(vectors);
        left -= vectors.len();
    }
}

/// Whether `range / 65536` is exact, and its products with the scaled quotient round like the old ones.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
fn scales(range: f32) -> bool {
    range == 0.0 || (range.abs() >= 1e-20 && range.is_finite())
}

/// The component of a vector of `N` that each float of the output is, from any phase below 8 on.
#[cfg(target_arch = "x86_64")]
struct Turns<const N: usize>([i32; BLOCK + 8]);
#[cfg(target_arch = "x86_64")]
impl<const N: usize> Turns<N> {
    const ALL: Self = {
        let mut all = [0; BLOCK + 8];
        let mut i = 0;
        while i < all.len() {
            all[i] = (i % N) as i32;
            i += 1;
        }
        Self(all)
    };
}

/// `x / 65535`, rounded once.
#[inline(always)]
pub(crate) fn quotient(x: u16) -> f32 {
    let x = f32::from(x);
    // The fused operation is a call where the target may lack the instruction.
    if cfg!(any(target_arch = "aarch64", target_feature = "fma")) {
        x.mul_add(EXCESS, x) * (1.0 / 65536.0)
    } else {
        x / 65535.0
    }
}

/// Replaces `out` with the first `count` little-endian words of `bytes` (as many as there are) and returns the greatest.
pub fn copy_indices(bytes: &[u8], count: usize, out: &mut Vec<u16>) -> u16 {
    let words = bytes.as_chunks::<2>().0;
    let words = &words[..count.min(words.len())];
    renew(out, words.len());
    #[cfg(target_arch = "x86_64")]
    if words.len() >= 8 && path() != Path::Portable {
        // SAFETY: the CPU has what the path is named after, `out` has room for `words`, which are at least 8.
        unsafe {
            let max = match path() {
                Path::Avx2 => avx2::copy_max(words, out.as_mut_ptr()),
                _ => narrow::copy_max_sse(words, out.as_mut_ptr()),
            };
            out.set_len(words.len());
            return max;
        }
    }
    let mut max = 0;
    out.extend(words.iter().map(|w| {
        let x = u16::from_le_bytes(*w);
        max = max.max(x);
        x
    }));
    max
}

/// The sixteen numbers of a matrix: reals side by side, a tag before each.
#[inline]
pub fn matrix(row: &[u8; 144]) -> [f32; 16] {
    #[cfg(target_arch = "x86_64")]
    if path() != Path::Portable {
        // SAFETY: every other path has SSSE3.
        return unsafe { narrow::reals_sse(row) };
    }
    reals(row)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fused_quotient_is_the_quotient() {
        for x in 0..=u16::MAX {
            let f = f32::from(x);
            assert_eq!((f.mul_add(EXCESS, f) / 65536.0).to_bits(), (f / 65535.0).to_bits(), "{x}");
            // Without the fused operation: the product rounded, then the sum.
            assert_eq!(((f * EXCESS + f) / 65536.0).to_bits(), (f / 65535.0).to_bits(), "{x}");
            assert_eq!(quotient(x).to_bits(), (f / 65535.0).to_bits(), "{x}");
        }
    }
}
