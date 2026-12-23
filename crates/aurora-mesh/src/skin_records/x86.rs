//! Eight records at a time with AVX2, four with AVX.
//!
//! No loop ends on a partial batch: the last batch starts eight (or four) records before the end and writes some again, with the same
//! bytes.
use super::{HALF, JointMap};
use crate::vertex::SkinVertex;
use std::arch::x86_64::*;

pub(super) struct Input {
    pub n: usize,
    pub count: usize,
    pub joints: *const [u8; 4],
    pub weights: *const [f32; 4],
    /// Null for the vertices in their order.
    pub sources: *const u16,
}

/// # Safety
/// The processor has AVX2.
#[target_feature(enable = "avx2")]
pub(super) unsafe fn orders_avx2(sources: &[u16]) -> (u16, bool) {
    super::orders(sources)
}

/// # Safety
/// The processor has AVX.
#[target_feature(enable = "avx")]
pub(super) unsafe fn orders_avx(sources: &[u16]) -> (u16, bool) {
    super::orders(sources)
}

/// # Safety
/// AVX2 and FMA. `s.joints` and `s.weights` have `s.n >= 1` elements; `s.sources` is null and `s.count` is `s.n`, or it has `s.count >= 1`
/// elements below `s.n`; room for `s.count` records behind `out`; `map.top` below 128.
#[target_feature(enable = "avx2,fma")]
pub(super) unsafe fn with_avx2(s: &Input, map: &JointMap, out: *mut SkinVertex) {
    // SAFETY: the caller's promises; each kernel gets enough tables for the joints it will meet.
    unsafe {
        if s.count < 8 {
            return fours_by_map::<true>(s, map, out);
        }
        match tables::<true>(s, map) {
            Some(0) => eights::<1, false>(s, map, out),
            Some(1) => eights::<2, false>(s, map, out),
            Some(2) => eights::<3, false>(s, map, out),
            Some(3) => eights::<4, false>(s, map, out),
            Some(4 | 5) => eights::<6, false>(s, map, out),
            Some(_) => eights::<8, false>(s, map, out),
            None => eights::<8, true>(s, map, out),
        }
    }
}

/// # Safety
/// As [`with_avx2`], with AVX only.
#[target_feature(enable = "avx")]
pub(super) unsafe fn with_avx(s: &Input, map: &JointMap, out: *mut SkinVertex) {
    // SAFETY: the caller's promises, as above.
    unsafe {
        if s.count < 8 {
            return fours_by_map::<false>(s, map, out);
        }
        match tables::<false>(s, map) {
            Some(0) => fours::<false, 1, false>(s, map, out),
            Some(1) => fours::<false, 2, false>(s, map, out),
            Some(2) => fours::<false, 3, false>(s, map, out),
            Some(3) => fours::<false, 4, false>(s, map, out),
            Some(4 | 5) => fours::<false, 6, false>(s, map, out),
            Some(_) => fours::<false, 8, false>(s, map, out),
            None => fours::<false, 8, true>(s, map, out),
        }
    }
}

/// The last table needed by the joints of the face: half of the vertices are in faces that need the first one only, whatever the skin's
/// size. `None` when a joint is past the end of the map.
///
/// # Safety
/// `s.n >= 1` joints. `NEW` as in [`fours_by_map`].
#[inline(always)]
unsafe fn tables<const NEW: bool>(s: &Input, map: &JointMap) -> Option<u8> {
    // SAFETY: loads of 32 or 16 bytes within the `4 * n` of the joints, the last one ending with them; one by one when there are fewer than
    // four.
    unsafe {
        let from = s.joints.cast::<u8>();
        let size = 4 * s.n;
        let mut top = _mm_setzero_si128();
        let mut at = 0;
        if NEW && size >= 64 {
            let (mut a, mut b) = (_mm256_setzero_si256(), _mm256_loadu_si256(from.add(size - 32).cast()));
            while at + 64 <= size {
                a = _mm256_max_epu8(a, _mm256_loadu_si256(from.add(at).cast()));
                b = _mm256_max_epu8(b, _mm256_loadu_si256(from.add(at + 32).cast()));
                at += 64;
            }
            if at + 32 <= size {
                a = _mm256_max_epu8(a, _mm256_loadu_si256(from.add(at).cast()));
            }
            let a = _mm256_max_epu8(a, b);
            top = _mm_max_epu8(_mm256_castsi256_si128(a), _mm256_extracti128_si256::<1>(a));
        } else if size >= 16 {
            while at + 16 <= size {
                top = _mm_max_epu8(top, _mm_loadu_si128(from.add(at).cast()));
                at += 16;
            }
            top = _mm_max_epu8(top, _mm_loadu_si128(from.add(size - 16).cast()));
        } else {
            for k in 0..s.n {
                top = _mm_max_epu8(top, _mm_cvtsi32_si128(s.joints.add(k).cast::<i32>().read_unaligned()));
            }
        }
        // the greatest byte is the least of the complements: of the sixteen, by pairs of bytes, then the least word
        let not = _mm_xor_si128(top, _mm_set1_epi8(-1));
        let least = _mm_minpos_epu16(_mm_min_epu8(not, _mm_srli_epi16::<8>(not)));
        let top = !(_mm_cvtsi128_si32(least) as u8);
        (top <= map.top).then_some(top >> 4)
    }
}

/// Seven records at most, not worth a look at the joints first.
///
/// # Safety
/// As [`with_avx`], or [`with_avx2`] when `NEW`. Inlined in both entries, to be compiled for their processor.
#[inline(always)]
unsafe fn fours_by_map<const NEW: bool>(s: &Input, map: &JointMap, out: *mut SkinVertex) {
    // SAFETY: the caller's promises.
    unsafe {
        match map.top >> 5 {
            0 => fours::<NEW, 2, true>(s, map, out),
            1 => fours::<NEW, 4, true>(s, map, out),
            _ => fours::<NEW, 8, true>(s, map, out),
        }
    }
}

/// Weights on their way to unorm16: above 1 cut, the rest for the saturation of the pack that follows (negative, and NaN, which converts to
/// the lowest integer: `min` returns its second operand when one is NaN).
#[inline(always)]
unsafe fn weights<const NEW: bool>(w: __m256) -> __m256i {
    // SAFETY: only register instructions of the features the entries enable.
    unsafe {
        let w = _mm256_min_ps(_mm256_set1_ps(1.0), w);
        if NEW {
            // One rounding instead of two, and a true half: the same integer for every float, as the test of all of them shows. Where the
            // product alone would have rounded up to a half, the fused sum rounds up to the next integer.
            return _mm256_cvttps_epi32(_mm256_fmadd_ps(w, _mm256_set1_ps(65535.0), _mm256_set1_ps(0.5)));
        }
        _mm256_cvttps_epi32(_mm256_add_ps(_mm256_mul_ps(w, _mm256_set1_ps(65535.0)), _mm256_set1_ps(HALF)))
    }
}

/// Two vectors of weights one after the other.
#[inline(always)]
unsafe fn pair(a: *const [f32; 4], b: *const [f32; 4]) -> __m256 {
    // SAFETY: the caller has one element behind each pointer.
    unsafe { _mm256_insertf128_ps::<1>(_mm256_castps128_ps256(_mm_loadu_ps(a.cast())), _mm_loadu_ps(b.cast())) }
}

/// Joints through the map, below `16 * T`, those past its end brought back to it first when `CUT`. The shuffle gives 0 where bit 7 of the
/// index is set: table `i` counts for the joints of `16 * i` and more only, and the xor of all the tables that count is the entry of the
/// last one.
#[inline(always)]
unsafe fn look32<const T: usize, const CUT: bool>(mut j: __m256i, map: &JointMap) -> __m256i {
    // SAFETY: only register instructions of the features the entries enable, and loads of 16 bytes of the tables.
    unsafe {
        if CUT {
            j = _mm256_min_epu8(j, _mm256_set1_epi8(map.top as i8));
        }
        let mut v = _mm256_shuffle_epi8(_mm256_broadcastsi128_si256(_mm_load_si128(map.steps.0[0].as_ptr().cast())), j);
        for step in &map.steps.0[1..T] {
            j = _mm256_sub_epi8(j, _mm256_set1_epi8(16));
            v = _mm256_xor_si256(
                v,
                _mm256_shuffle_epi8(_mm256_broadcastsi128_si256(_mm_load_si128(step.as_ptr().cast())), j),
            );
        }
        v
    }
}

/// [`look32`] for four records.
#[inline(always)]
unsafe fn look16<const T: usize, const CUT: bool>(mut j: __m128i, map: &JointMap) -> __m128i {
    // SAFETY: as above.
    unsafe {
        if CUT {
            j = _mm_min_epu8(j, _mm_set1_epi8(map.top as i8));
        }
        let mut v = _mm_shuffle_epi8(_mm_load_si128(map.steps.0[0].as_ptr().cast()), j);
        for step in &map.steps.0[1..T] {
            j = _mm_sub_epi8(j, _mm_set1_epi8(16));
            v = _mm_xor_si128(v, _mm_shuffle_epi8(_mm_load_si128(step.as_ptr().cast()), j));
        }
        v
    }
}

/// # Safety
/// As [`with_avx2`], with `s.count >= 8`; `T` and `CUT` as [`look32`] wants them.
#[inline(always)]
unsafe fn eights<const T: usize, const CUT: bool>(s: &Input, map: &JointMap, out: *mut SkinVertex) {
    // SAFETY: batches start at or before `count - 8`; eight consecutive vertices from `first` on exist when the eight sources are
    // consecutive, the last one being below `n`.
    unsafe {
        let ramp = _mm_setr_epi16(0, 1, 2, 3, 4, 5, 6, 7);
        let mut at = 0;
        loop {
            let mut first = at;
            let mut apart = false;
            if !s.sources.is_null() {
                let from = s.sources.add(at);
                first = from.read() as usize;
                let steps = _mm_sub_epi16(_mm_loadu_si128(from.cast()), ramp);
                // eight equal differences; a run that would wrap at 65536 has none of its eight sources in order below `n`
                apart = _mm_movemask_epi8(_mm_cmpeq_epi16(steps, _mm_set1_epi16(first as i16))) != 0xffff || first + 8 > s.n;
            }
            let (j, w);
            if apart {
                let v = |k: usize| s.sources.add(at + k).read() as usize;
                let v = [v(0), v(1), v(2), v(3), v(4), v(5), v(6), v(7)];
                let joints = |k: usize| s.joints.add(v[k]).cast::<i32>().read_unaligned();
                j = _mm256_setr_epi32(
                    joints(0),
                    joints(1),
                    joints(2),
                    joints(3),
                    joints(4),
                    joints(5),
                    joints(6),
                    joints(7),
                );
                w = [
                    pair(s.weights.add(v[0]), s.weights.add(v[1])),
                    pair(s.weights.add(v[2]), s.weights.add(v[3])),
                    pair(s.weights.add(v[4]), s.weights.add(v[5])),
                    pair(s.weights.add(v[6]), s.weights.add(v[7])),
                ];
            } else {
                let from = s.weights.add(first).cast::<f32>();
                j = _mm256_loadu_si256(s.joints.add(first).cast());
                w = [
                    _mm256_loadu_ps(from),
                    _mm256_loadu_ps(from.add(8)),
                    _mm256_loadu_ps(from.add(16)),
                    _mm256_loadu_ps(from.add(24)),
                ];
            }
            // records 0 2 1 3 and 4 6 5 7
            let a = _mm256_packus_epi32(weights::<true>(w[0]), weights::<true>(w[1]));
            let b = _mm256_packus_epi32(weights::<true>(w[2]), weights::<true>(w[3]));
            // the joints of records 0 to 7 at the 32-bit places 0 3 6, 9 12 15, 18 21 of the 24 that are written
            let j = _mm256_permutevar8x32_epi32(look32::<T, CUT>(j, map), _mm256_setr_epi32(0, 3, 6, 1, 4, 7, 2, 5));
            let x = _mm256_permutevar8x32_epi32(a, _mm256_setr_epi32(0, 0, 1, 0, 4, 5, 0, 2));
            let y = _mm256_permutevar8x32_epi32(_mm256_blend_epi32::<0b0000_0011>(a, b), _mm256_setr_epi32(3, 0, 6, 7, 0, 0, 1, 0));
            let z = _mm256_permutevar8x32_epi32(b, _mm256_setr_epi32(4, 5, 0, 2, 3, 0, 6, 7));
            let to = out.add(at).cast::<__m256i>();
            _mm_prefetch::<_MM_HINT_T0>(to.wrapping_byte_add(1152).cast());
            _mm_prefetch::<_MM_HINT_T0>(to.wrapping_byte_add(1216).cast());
            _mm256_storeu_si256(to, _mm256_blend_epi32::<0b0100_1001>(x, j));
            _mm256_storeu_si256(to.add(1), _mm256_blend_epi32::<0b1001_0010>(y, j));
            _mm256_storeu_si256(to.add(2), _mm256_blend_epi32::<0b0010_0100>(z, j));
            if at + 8 >= s.count {
                break;
            }
            at = (at + 8).min(s.count - 8);
        }
    }
}

/// # Safety
/// As [`with_avx`]; `T` and `CUT` as [`look32`] wants them.
#[inline(always)]
unsafe fn fours<const NEW: bool, const T: usize, const CUT: bool>(s: &Input, map: &JointMap, out: *mut SkinVertex) {
    // SAFETY: batches start at or before `count - 4`, or the only one repeats its last record; consecutive vertices as in `eights`.
    unsafe {
        let mut at = 0;
        loop {
            let (j, w);
            let few = s.count < 4;
            let v = |k: usize| {
                let k = if few { k.min(s.count - 1) } else { at + k };
                if s.sources.is_null() { k } else { s.sources.add(k).read() as usize }
            };
            let v = [v(0), v(1), v(2), v(3)];
            if !few && v[1] == v[0] + 1 && v[2] == v[0] + 2 && v[3] == v[0] + 3 {
                let from = s.weights.add(v[0]).cast::<f32>();
                j = _mm_loadu_si128(s.joints.add(v[0]).cast());
                w = [_mm256_loadu_ps(from), _mm256_loadu_ps(from.add(8))];
            } else {
                let joints = |k: usize| s.joints.add(v[k]).cast::<i32>().read_unaligned();
                j = _mm_setr_epi32(joints(0), joints(1), joints(2), joints(3));
                w = [
                    pair(s.weights.add(v[0]), s.weights.add(v[1])),
                    pair(s.weights.add(v[2]), s.weights.add(v[3])),
                ];
            }
            let (a, b) = (weights::<NEW>(w[0]), weights::<NEW>(w[1]));
            let a = _mm_packus_epi32(_mm256_castsi256_si128(a), _mm256_extractf128_si256::<1>(a));
            let b = _mm_packus_epi32(_mm256_castsi256_si128(b), _mm256_extractf128_si256::<1>(b));
            // j0 w0 w0 j1, w1 w1 j2 w2, w2 j3 w3 w3
            let j = _mm_shuffle_epi32::<0b01_10_11_00>(look16::<T, CUT>(j, map));
            let x = _mm_blend_epi16::<0b11_00_00_11>(_mm_shuffle_epi32::<0b00_01_00_00>(a), j);
            let y = _mm_castps_si128(_mm_shuffle_ps::<0b00_00_11_10>(_mm_castsi128_ps(a), _mm_castsi128_ps(b)));
            let y = _mm_blend_epi16::<0b00_11_00_00>(y, j);
            let z = _mm_blend_epi16::<0b00_00_11_00>(_mm_shuffle_epi32::<0b11_10_00_01>(b), j);
            let to = out.add(at).cast::<__m128i>();
            if few {
                match s.count {
                    1 => {
                        _mm_storel_epi64(to, x);
                        to.cast::<i32>().add(2).write_unaligned(_mm_extract_epi32::<2>(x));
                    }
                    2 => {
                        _mm_storeu_si128(to, x);
                        _mm_storel_epi64(to.add(1), y);
                    }
                    _ => {
                        _mm_storeu_si128(to, x);
                        _mm_storeu_si128(to.add(1), y);
                        to.add(2).cast::<i32>().write_unaligned(_mm_cvtsi128_si32(z));
                    }
                }
                break;
            }
            _mm_prefetch::<_MM_HINT_T0>(to.wrapping_byte_add(1152).cast());
            _mm_storeu_si128(to, x);
            _mm_storeu_si128(to.add(1), y);
            _mm_storeu_si128(to.add(2), z);
            if at + 4 >= s.count {
                break;
            }
            at = (at + 4).min(s.count - 4);
        }
    }
}
