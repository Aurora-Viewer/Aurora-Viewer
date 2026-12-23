//! Adler-32 (RFC 1950): `a` is 1 plus the sum of the bytes, `b` the sum of the values of `a`, both modulo 65,521.
//!
//! Over a block of 32 bytes `b` grows by 32 times the `a` before it plus the bytes weighted 32, 31, ... 1, so whole blocks go through
//! sums in vectors; the modulo is only taken before a sum could overflow.

pub(super) const M: u32 = 65_521;
/// The most bytes whose sums stay under 2^32 when starting from reduced `a` and `b`: 255 n (n + 1) / 2 + (n + 1) (M - 1) < 2^32.
pub(super) const SAFE: usize = 5552;

/// The Adler-32 of `data`.
pub fn adler32(data: &[u8]) -> u32 {
    #[cfg(target_arch = "x86_64")]
    return sum(data, crate::cpu::path() == crate::cpu::Path::Avx2);
    #[cfg(not(target_arch = "x86_64"))]
    sum(data, false)
}

/// `wide`: AVX2 was detected.
pub(super) fn sum(data: &[u8], wide: bool) -> u32 {
    #[cfg(target_arch = "x86_64")]
    if wide {
        // SAFETY: `wide` is only true when AVX2 was detected (see `Cpu`).
        return unsafe { avx2(data) };
    }
    let _ = wide;
    portable(1, 0, data)
}

/// Columns of the plain version, and the most rows whose sums of sums fit in 16 bits: 255 r (r - 1) / 2 < 2^16.
const COLUMNS: usize = 32;
const ROWS: usize = 23;

/// From `a` and `b`, reduced. The bytes are added by columns, which any compiler turns into vectors, in 16 bits so that a vector holds
/// many: `sum` has the bytes of each column, `before` the sums of `sum` as it was before each row.
pub(super) fn portable(mut a: u32, mut b: u32, data: &[u8]) -> u32 {
    let (rows, rest) = data.as_chunks::<COLUMNS>();
    for part in rows.chunks(ROWS) {
        let (mut sum, mut before) = ([0u16; COLUMNS], [0u16; COLUMNS]);
        for row in part {
            for ((sum, before), &x) in sum.iter_mut().zip(&mut before).zip(row) {
                *before += *sum;
                *sum += x as u16;
            }
        }
        let (mut all, mut tri, mut older) = (0, 0, 0);
        for (i, (&sum, &before)) in sum.iter().zip(&before).enumerate() {
            all += sum as u32;
            tri += sum as u32 * (COLUMNS - i) as u32;
            older += before as u32;
        }
        const { assert!(COLUMNS * ROWS <= SAFE) };
        b = (b + (COLUMNS * part.len()) as u32 * a + COLUMNS as u32 * older + tri) % M;
        a = (a + all) % M;
    }
    for &x in rest {
        a += x as u32;
        b += a;
    }
    ((b % M) << 16) | (a % M)
}

/// 32 zeros, then 32 times 255: from byte `n`, a mask of the last `n` bytes of 32.
#[cfg(target_arch = "x86_64")]
pub(super) static KEEP: [u8; 64] = {
    let mut t = [0; 64];
    let mut i = 32;
    while i < 64 {
        t[i] = 255;
        i += 1;
    }
    t
};

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn avx2(data: &[u8]) -> u32 {
    use std::arch::x86_64::*;
    let (mut a, mut b) = (1u32, 0u32);
    let weights = _mm256_setr_epi8(
        32, 31, 30, 29, 28, 27, 26, 25, 24, 23, 22, 21, 20, 19, 18, 17, 16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2, 1,
    );
    let (zero, ones) = (_mm256_setzero_si256(), _mm256_set1_epi16(1));
    let (body, rest) = data.as_chunks::<32>();
    let Some(last) = data.last_chunk::<32>() else {
        return portable(1, 0, data);
    };
    // Lanes hold less than the scalar sums, so they do not overflow either.
    for part in body.chunks(SAFE / 32) {
        let n = part.len();
        // `sum`: bytes seen; `before`: sum over the blocks of `sum` as it was before each; `tri`: bytes weighted 32..1.
        let (mut sum, mut before, mut tri) = (zero, zero, zero);
        for x in part {
            // SAFETY: `x` is 32 bytes.
            let v = unsafe { _mm256_loadu_si256(x.as_ptr().cast()) };
            before = _mm256_add_epi32(before, sum);
            sum = _mm256_add_epi32(sum, _mm256_sad_epu8(v, zero));
            tri = _mm256_add_epi32(tri, _mm256_madd_epi16(_mm256_maddubs_epi16(v, weights), ones));
        }
        let (s, p, t) = (lanes(sum), lanes(before), lanes(tri));
        b = ((b as u64 + 32 * (n as u64 * a as u64 + p) + t) % M as u64) as u32;
        a = ((a as u64 + s) % M as u64) as u32;
    }
    // The bytes left are the end of the last 32, where their weights are right too; the ones before them, already counted, are cleared.
    // No loop to leave at a place that cannot be predicted.
    // SAFETY: 32 bytes at `last`; 32 in `KEEP` from `rest.len() < 32`.
    let v = unsafe {
        let keep = _mm256_loadu_si256(KEEP.as_ptr().add(rest.len()).cast());
        _mm256_and_si256(_mm256_loadu_si256(last.as_ptr().cast()), keep)
    };
    let tri = lanes(_mm256_madd_epi16(_mm256_maddubs_epi16(v, weights), ones)) as u32;
    b = (b + rest.len() as u32 * a + tri) % M;
    a = (a + lanes(_mm256_sad_epu8(v, zero)) as u32) % M;
    b << 16 | a
}

/// The sum of the eight 32-bit lanes.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
fn lanes(v: std::arch::x86_64::__m256i) -> u64 {
    use std::arch::x86_64::*;
    let x = _mm_add_epi32(_mm256_castsi256_si128(v), _mm256_extracti128_si256(v, 1));
    let x = _mm_add_epi32(x, _mm_shuffle_epi32(x, 0b01_00_11_10));
    let x = _mm_add_epi32(x, _mm_shuffle_epi32(x, 0b10_11_00_01));
    _mm_cvtsi128_si32(x) as u32 as u64
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The definition, byte by byte.
    fn plain(data: &[u8]) -> u32 {
        let (a, b) = data.iter().fold((1, 0), |(a, b), &x| {
            let a = (a + x as u32) % M;
            (a, (b + a) % M)
        });
        b << 16 | a
    }

    #[test]
    fn same_as_the_definition() {
        let mixed: Vec<u8> = (0..20_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
        for data in [vec![255; 20_000], mixed] {
            for n in (0..300).chain(5400..5700).chain([11_104, 19_999, 20_000]) {
                let data = &data[data.len() - n..];
                assert_eq!(sum(data, false), plain(data), "{n} bytes");
                #[cfg(target_arch = "x86_64")]
                if is_x86_feature_detected!("avx2") {
                    assert_eq!(sum(data, true), plain(data), "{n} bytes, AVX2");
                }
            }
        }
    }
}
