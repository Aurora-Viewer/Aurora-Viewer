//! The kernel for processors with SSSE3 and SSE4.1. AVX alone is no gain for it, as for the streams.
//!
//! It looks at 64 bytes at once: one bit per byte that is 0xFF. In that mask a record that starts at bit `q` is as long as the
//! first set bit among `q`, `q + 3`, `q + 6`, `q + 9` tells. Neighbouring vertices mostly have the same number of influences, so
//! groups of one length are checked with a single comparison, which the branch predictor turns into work that waits for nothing;
//! otherwise the four starts are followed one by one inside the mask.

use super::{HIGH, LOW, RIGID, SCALE, Stream};
use crate::unpack::EXCESS;
use std::arch::x86_64::*;
use std::mem::MaybeUninit;

/// Bytes a group may read from its start on: four full records, and what the load of the last one reads past them.
const WINDOW: usize = 64;
/// The longest four records.
const FOUR_RECORDS: usize = 48;
/// Bits 0, 3, 6 and 9: where the joints of a record stand.
const JOINTS: u64 = 0x249;
/// Set past the fourth joint, one bit before the 12 bytes of a full record end.
const FULL: u64 = 1 << 11;

/// How to spread a record.
#[repr(C, align(32))]
#[derive(Clone, Copy)]
struct Layout {
    /// The weights as four words, then the joints; 0 for what is absent.
    order: [u8; 16],
    /// The lower clamp, 0 for an absent weight.
    low: [f32; 4],
}

/// By length of record: 1, 4, 7, 10 or 12, the others never asked for.
static LAYOUTS: [Layout; 13] = {
    let mut all = [Layout {
        order: [0x80; 16],
        low: [0.0; 4],
    }; 13];
    let mut n = 0;
    while n <= 4 {
        let l = &mut all[if n == 4 { 12 } else { 3 * n + 1 }];
        let mut i = 0;
        while i < n {
            l.order[i * 2] = (i * 3 + 1) as u8;
            l.order[i * 2 + 1] = (i * 3 + 2) as u8;
            l.order[8 + i] = (i * 3) as u8;
            l.low[i] = LOW * SCALE;
            i += 1;
        }
        n += 1;
    }
    // A vertex without influences weighs like one of weight 0: a single weight divided by itself.
    all[1].low[0] = LOW * SCALE;
    all
};

/// The mask bits that `records` of `len` bytes are known by, and their values.
const fn pattern(len: usize, records: usize) -> (u64, u64) {
    let (mut care, mut want) = (0, 0);
    let mut r = 0;
    while r < records {
        let mut i = 0;
        while i < 4 && 3 * i < len {
            care |= 1 << (r * len + 3 * i);
            i += 1;
        }
        if len < 12 {
            want |= 1 << (r * len + len - 1);
        }
        r += 1;
    }
    (care, want)
}

/// Bytes of the stream whose mask is computed at once.
const CHUNK: usize = 4096;
const MASK_BYTES: usize = (CHUNK + WINDOW) / 8 + 8;

/// Vertices and bytes read. It stops where a record is cut by the end of the stream.
///
/// # Safety
/// SSSE3 and SSE4.1; `joints` and `weights` are valid for writing `count` entries, rounded up to a multiple of 4.
#[inline(always)]
pub unsafe fn unpack(stream: Stream<'_>, count: usize, joints: *mut [u8; 4], weights: *mut [f32; 4]) -> (usize, usize) {
    // SAFETY: the caller's.
    let (v, at) = unsafe { run(stream, count, joints, weights) };
    let rest = &stream.bytes()[at..];
    if v == count || rest.is_empty() || rest.len() >= WINDOW {
        return (v, at);
    }
    // The document ends too soon for a window: the end of the stream goes on from a copy. This is the last face of a section.
    let mut padded = [0; 2 * WINDOW];
    padded[..rest.len()].copy_from_slice(rest);
    // SAFETY: the caller's, `v` being a multiple of 4 as long as it is not `count`.
    let (more, used) = unsafe { run(Stream::new(&padded, rest.len()), count - v, joints.add(v), weights.add(v)) };
    (v + more, at + used)
}

/// [`unpack`], up to where no whole window is left either.
///
/// # Safety
/// As [`unpack`].
#[inline(always)]
unsafe fn run(stream: Stream<'_>, count: usize, joints: *mut [u8; 4], weights: *mut [f32; 4]) -> (usize, usize) {
    let len = stream.len();
    // A window may cover what follows the stream in the document: a group is kept only if it ends inside the stream.
    let src = stream.readable();
    let (mut v, mut at) = (0, 0);
    // The mask, one bit per byte from `base` on. It is made apart, ahead of the records: where one starts depends on all
    // those before it, but the mask does not.
    let mut mask = [MaybeUninit::<u8>::uninit(); MASK_BYTES];
    // Neighbours are alike: the length expected is that of the last record.
    let mut last_len = 12;
    while v < count && at < len {
        let base = at;
        let blocks = (len - base + WINDOW).next_multiple_of(16).min(CHUNK + WINDOW).min(src.len() - base) / 16;
        if blocks * 16 < WINDOW {
            break;
        }
        // SAFETY: `blocks * 16` bytes are in `src` from `base` on, and a block gives 2 bytes of the mask. The 8 bytes after them
        // are set for the reads that start at the end.
        let mask = unsafe {
            let (from, to) = (src.as_ptr().add(base), mask.as_mut_ptr().cast::<u8>());
            for i in 0..blocks {
                let bytes = _mm_loadu_si128(from.add(i * 16).cast());
                let ends = _mm_movemask_epi8(_mm_cmpeq_epi8(bytes, _mm_set1_epi8(-1)));
                to.add(i * 2).cast::<u16>().write_unaligned((ends as u16).to_le());
            }
            to.add(blocks * 2).cast::<u64>().write_unaligned(0);
            to.cast_const()
        };
        // SAFETY: each caller makes sure of it: `q <= blocks * 16`.
        let bits_at = |q: usize| unsafe { u64::from_le(mask.add(q / 8).cast::<u64>().read_unaligned()) >> (q % 8) };
        // The last group of the chunk starts a whole window before the end of the mask. Before `sure` it ends inside the
        // stream whatever its records are; from there on that has to be checked.
        let last = base + blocks * 16 - WINDOW;
        let sure = (last + 1).min((len + 1).saturating_sub(FOUR_RECORDS));
        let p = src.as_ptr();
        // One comparison and one kernel per turn, as long as the records keep the same length.
        macro_rules! alike {
            ($len:literal, $records:literal, $kernel:expr) => {{
                let (care, want) = const { pattern($len, $records) };
                let mut bits = bits_at(at - base);
                while bits & care == want && at < sure && v + $records <= count {
                    // SAFETY: `at <= last`, so 64 bytes of `src` are readable from `at`; so many entries are left from `v` on.
                    unsafe { $kernel(p.add(at), joints.add(v), weights.add(v)) };
                    v += $records;
                    at += $len * $records;
                    bits = bits_at(at - base);
                }
            }};
        }
        while at < sure && v + 4 <= count {
            match last_len {
                4 => alike!(4, 4, four_rigid),
                7 => alike!(7, 4, four_twos),
                10 => alike!(10, 4, alike::<10>),
                12 => alike!(12, 4, alike::<12>),
                _ => {}
            }
            if at >= sure || v + 4 > count {
                break;
            }
            // SAFETY: see above; any four records are within the window.
            let (ends, next) = unsafe { mixed(p.add(at), bits_at(at - base), joints.add(v), weights.add(v)) };
            last_len = next;
            v += 4;
            at += ends[3];
        }
        while at <= last && v < count {
            // SAFETY: as above, the entries past `count` being those of the rounding.
            let (ends, next) = unsafe { mixed(p.add(at), bits_at(at - base), joints.add(v), weights.add(v)) };
            let wanted = (count - v).min(4);
            let used = ends[wanted - 1];
            if at + used > len {
                return (v, at);
            }
            last_len = next;
            v += wanted;
            at += used;
        }
    }
    (v, at)
}

/// # Safety
/// 16 readable bytes at `p`.
#[inline(always)]
unsafe fn load(p: *const u8) -> __m128i {
    // SAFETY: the caller's.
    unsafe { _mm_loadu_si128(p.cast()) }
}

/// Four vertices of one influence, four bytes each: the joint, a weight that no longer matters, the end.
///
/// # Safety
/// 16 readable bytes at `p`; 4 entries are writable at `joints` and `weights`.
#[inline(always)]
unsafe fn four_rigid(p: *const u8, joints: *mut [u8; 4], weights: *mut [f32; 4]) {
    // SAFETY: the caller's.
    unsafe {
        _mm_storeu_si128(joints.cast(), _mm_and_si128(load(p), _mm_set1_epi32(0xFF)));
        let rigid = _mm_setr_ps(RIGID[0], RIGID[1], RIGID[2], RIGID[3]);
        for i in 0..4 {
            _mm_storeu_ps(weights.add(i).cast(), rigid);
        }
    }
}

/// 65536 times the quotients of words by 65535, clamped. The product and the sum are rounded one after the other, but what the
/// product loses is far below what decides the rounding of the sum: the result is the quotient for each of the 65,536 words.
#[inline(always)]
unsafe fn quotients(x: __m128i, low: __m128) -> __m128 {
    // SAFETY: SSE.
    unsafe {
        let x = _mm_cvtepi32_ps(x);
        let x = _mm_add_ps(_mm_mul_ps(x, _mm_set1_ps(EXCESS)), x);
        _mm_min_ps(_mm_max_ps(x, low), _mm_set1_ps(HIGH * SCALE))
    }
}

/// Four records of two influences, 7 bytes each: two of them in 16 bytes.
///
/// # Safety
/// 30 readable bytes at `p`; 4 entries are writable at `joints` and `weights`.
#[inline(always)]
unsafe fn four_twos(p: *const u8, joints: *mut [u8; 4], weights: *mut [f32; 4]) {
    const X: i8 = -1;
    // SAFETY: the caller's.
    unsafe {
        let (a, b) = (load(p), load(p.add(14)));
        let order = _mm_setr_epi8(0, 3, X, X, 7, 10, X, X, X, X, X, X, X, X, X, X);
        _mm_storeu_si128(
            joints.cast(),
            _mm_unpacklo_epi64(_mm_shuffle_epi8(a, order), _mm_shuffle_epi8(b, order)),
        );
        let order = _mm_setr_epi8(1, 2, X, X, 4, 5, X, X, 8, 9, X, X, 11, 12, X, X);
        let (a, b) = (_mm_shuffle_epi8(a, order), _mm_shuffle_epi8(b, order));
        let zero = _mm_setzero_ps();
        for (i, x) in [a, b].into_iter().enumerate() {
            let x = quotients(x, _mm_set1_ps(LOW * SCALE));
            let x = _mm_div_ps(x, _mm_add_ps(x, _mm_shuffle_ps::<0b10_11_00_01>(x, x)));
            _mm_storeu_ps(weights.add(i * 2).cast(), _mm_movelh_ps(x, zero));
            _mm_storeu_ps(weights.add(i * 2 + 1).cast(), _mm_shuffle_ps::<0b11_10_11_10>(x, zero));
        }
    }
}

/// Four records of `LEN` bytes.
///
/// # Safety
/// `3 * LEN + 16` readable bytes at `p`; 4 entries are writable at `joints` and `weights`.
#[inline(always)]
unsafe fn alike<const LEN: usize>(p: *const u8, joints: *mut [u8; 4], weights: *mut [f32; 4]) {
    // SAFETY: the caller's; the layout's fields have 16 bytes.
    unsafe {
        let layout = &LAYOUTS[LEN];
        let order = load(layout.order.as_ptr());
        let record = |i: usize| _mm_shuffle_epi8(load(p.add(i * LEN)), order);
        finish([record(0), record(1), record(2), record(3)], [layout; 4], joints, weights);
    }
}

/// Four records of any lengths: where each ends, and the length of the last.
///
/// # Safety
/// 64 readable bytes at `p`, `bits` the mask of the first 48; 4 entries are writable at `joints` and `weights`.
#[inline(always)]
unsafe fn mixed(p: *const u8, bits: u64, joints: *mut [u8; 4], weights: *mut [f32; 4]) -> ([usize; 4], usize) {
    // Each shift leaves the last byte of the record at bit 0, so the next one starts at bit 1 and the shift is its length.
    let mut bits = bits << 1;
    let mut at = 0;
    let mut one = || {
        let len = ((bits & (JOINTS << 1)) | FULL << 1).trailing_zeros() as usize;
        // SAFETY: bit 12 is set, so `len <= 12`; the record starts at 36 at most; the layout's fields have 16 bytes.
        let (record, layout) = unsafe {
            let layout = LAYOUTS.get_unchecked(len);
            (_mm_shuffle_epi8(load(p.add(at)), load(layout.order.as_ptr())), layout)
        };
        bits >>= len;
        at += len;
        (record, layout, at, len)
    };
    let (a, b, c, d) = (one(), one(), one(), one());
    // SAFETY: the caller's.
    unsafe { finish([a.0, b.0, c.0, d.0], [a.1, b.1, c.1, d.1], joints, weights) };
    ([a.2, b.2, c.2, d.2], d.3)
}

/// Four records put in order by their layouts: the joints as they are, the weights to floats, clamped, divided by their sum.
///
/// # Safety
/// 4 entries are writable at `joints` and `weights`.
#[inline(always)]
unsafe fn finish(r: [__m128i; 4], layouts: [&Layout; 4], joints: *mut [u8; 4], weights: *mut [f32; 4]) {
    // SAFETY: the caller's; the clamps have 4 floats.
    unsafe {
        let [a, b, c, d] = r;
        let j = _mm_unpacklo_epi64(_mm_unpackhi_epi32(a, b), _mm_unpackhi_epi32(c, d));
        _mm_storeu_si128(joints.cast(), j);
        let words = |x: __m128i| _mm_unpacklo_epi16(x, _mm_setzero_si128());
        let low = |i: usize| layouts[i].low.as_ptr();
        let x = [
            quotients(words(a), _mm_load_ps(low(0))),
            quotients(words(b), _mm_load_ps(low(1))),
            quotients(words(c), _mm_load_ps(low(2))),
            quotients(words(d), _mm_load_ps(low(3))),
        ];
        let (ab, cd) = (_mm_unpacklo_ps(x[0], x[1]), _mm_unpacklo_ps(x[2], x[3]));
        let (ef, gh) = (_mm_unpackhi_ps(x[0], x[1]), _mm_unpackhi_ps(x[2], x[3]));
        let sum = _mm_add_ps(_mm_movelh_ps(ab, cd), _mm_movehl_ps(cd, ab));
        let sum = _mm_add_ps(_mm_add_ps(sum, _mm_movelh_ps(ef, gh)), _mm_movehl_ps(gh, ef));
        _mm_storeu_ps(weights.cast(), _mm_div_ps(x[0], _mm_shuffle_ps::<0b00_00_00_00>(sum, sum)));
        _mm_storeu_ps(weights.add(1).cast(), _mm_div_ps(x[1], _mm_shuffle_ps::<0b01_01_01_01>(sum, sum)));
        _mm_storeu_ps(weights.add(2).cast(), _mm_div_ps(x[2], _mm_shuffle_ps::<0b10_10_10_10>(sum, sum)));
        _mm_storeu_ps(weights.add(3).cast(), _mm_div_ps(x[3], _mm_shuffle_ps::<0b11_11_11_11>(sum, sum)));
    }
}

/// [`unpack`] for a processor without AVX2.
///
/// # Safety
/// As there.
#[target_feature(enable = "ssse3,sse4.1")]
pub unsafe fn unpack_sse(stream: Stream<'_>, count: usize, joints: *mut [u8; 4], weights: *mut [f32; 4]) -> (usize, usize) {
    // SAFETY: the caller's.
    unsafe { unpack(stream, count, joints, weights) }
}
