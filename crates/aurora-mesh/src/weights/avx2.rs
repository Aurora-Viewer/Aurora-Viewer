//! The kernel for AVX2, FMA, BMI1 and BMI2.
//!
//! Where a record starts depends on all those before it. Two ways to do without that wait, eight records at a time:
//! - neighbouring vertices mostly have the same number of influences: as long as they do, the branch predictor knows where the
//!   next records are ([`alike`]);
//! - elsewhere lengths change too often for it. There the length is worked out for every byte of the stream as if a record started
//!   there, 32 at a time, then that of two records in a row ([`lengths`]). Following the records is then one load for two of
//!   them, and what is done with eight records is the same whatever their lengths: no branch depends on the data.

use super::{HIGH, LOW, RIGID, SCALE, Stream, narrow};
use crate::hidden;
use crate::unpack::EXCESS;
use std::arch::x86_64::*;
use std::mem::MaybeUninit;

/// Eight full records.
const BATCH: usize = 96;
/// Bytes of the stream whose lengths are worked out at once: at first, as records may soon be alike again, then at most.
const FIRST_CHUNK: usize = 512;
const CHUNK: usize = 4096;
/// Batches alike after a first one before the loop that expects more of them.
const TIMES: usize = 2;
/// Bytes read past those of the last batch: the load of its last record, or the lengths of the records that would start in the block
/// after the last.
const AHEAD: usize = 9 + 2 * 32;
/// Faces of fewer vertices are too soon over for all this.
const FEW: usize = 64;

/// Vertices and bytes read. It stops where a record is cut by the end of the stream.
///
/// # Safety
/// AVX2, FMA, BMI1 and BMI2; `joints` and `weights` are valid for writing `count` entries, rounded up to a multiple of 8.
#[target_feature(enable = "avx2,fma,bmi1,bmi2")]
pub unsafe fn unpack(stream: Stream<'_>, count: usize, joints: *mut [u8; 4], weights: *mut [f32; 4]) -> (usize, usize) {
    if count < FEW {
        // SAFETY: the caller's.
        return unsafe { narrow::unpack(stream, count, joints, weights) };
    }
    let mut state = State {
        v: 0,
        at: 0,
        count,
        joints,
        weights,
    };
    let len = stream.len();
    // The kernels read past the stream what follows it in the document. Near the end of the document they go on from a copy.
    let src = stream.readable();
    let whole = src.len().saturating_sub(BATCH + AHEAD);
    // SAFETY: the caller's.
    let ended = unsafe { state.run(src.as_ptr(), len, whole) };
    let rest = &stream.bytes()[state.at..];
    // Once ended, a batch may be there in part: `v` is no longer a multiple of 8, and there may not be room for a whole one.
    if !ended && state.v < count && !rest.is_empty() {
        let mut padded = [0u8; 2 * (BATCH + AHEAD)];
        padded[..rest.len()].copy_from_slice(rest);
        let at = state.at;
        state.at = 0;
        // SAFETY: not ended, so it stopped at `whole` or after: `rest` has `BATCH + AHEAD` bytes at most, and `padded` as many after
        // them; `v` is a multiple of 8.
        unsafe { state.run(padded.as_ptr(), rest.len(), rest.len()) };
        state.at += at;
    }
    (state.v, state.at)
}

/// How far the stream is read, and what into.
struct State {
    v: usize,
    at: usize,
    count: usize,
    joints: *mut [u8; 4],
    weights: *mut [f32; 4],
}

#[repr(align(32))]
struct Table([MaybeUninit<i8>; CHUNK + 32]);

impl State {
    /// Goes on up to the vertices asked, to the end of the stream (`len`), or to the first batch that starts at `whole` or after. True
    /// if the last batch was only taken in part: nothing follows. Otherwise `v` stays a multiple of 8.
    ///
    /// # Safety
    /// AVX2, FMA, BMI1 and BMI2; `whole + BATCH + AHEAD` bytes are readable at `src`; room as for [`unpack`]; `v` is a multiple of 8.
    #[target_feature(enable = "avx2,fma,bmi1,bmi2")]
    unsafe fn run(&mut self, src: *const u8, len: usize, whole: usize) -> bool {
        let k = Constants::new();
        let (mut one, mut two) = (
            const { Table([MaybeUninit::uninit(); _]) },
            const { Table([MaybeUninit::uninit(); _]) },
        );
        let (one, two) = (one.0.as_mut_ptr().cast::<i8>(), two.0.as_mut_ptr().cast::<i8>());
        let stop = len.min(whole);
        let mut chunk = FIRST_CHUNK;
        // SAFETY: each caller makes sure of it: `at < whole`.
        let alike = |state: &mut Self, len_of_all: usize| unsafe {
            match len_of_all {
                4 => state.alike::<4>(src, len, whole, &k),
                7 => state.alike::<7>(src, len, whole, &k),
                10 => state.alike::<10>(src, len, whole, &k),
                12 => state.alike::<12>(src, len, whole, &k),
                _ => {}
            }
        };
        if self.at < stop {
            alike(self, 12);
        }
        while self.v < self.count && self.at < stop {
            let base = self.at;
            // A batch may start before `starts`, and ask for the lengths of the records before `starts + BATCH`.
            let starts = (stop - base).min(chunk - BATCH);
            chunk = (chunk * 2).min(CHUNK);
            // SAFETY: `base < whole` and `starts <= whole - base`: the lengths read less than `AHEAD` bytes after `starts + BATCH`,
            // rounded up. These are `chunk` at most, a multiple of 32.
            unsafe { lengths(src.add(base), (starts + BATCH).div_ceil(32), one, two) };
            // SAFETY: `base < whole`.
            let p = unsafe { src.add(base) };
            let (mut v, mut q) = (self.v, 0);
            let (mut before, mut times) = (0, 0);
            while q < starts && v < self.count {
                // SAFETY: no record is longer than 12 bytes, so the eight start before `starts + BATCH`: their lengths are there, and
                // 16 bytes are readable from there on. There is room for 8 entries from `v` on, `v` being a multiple of 8.
                let (size, last) = unsafe {
                    let next = |table: *const i8, q: usize| q.wrapping_sub(*table.add(q) as isize as usize);
                    let (q1, q2) = (next(one, q), next(two, q));
                    let (q3, q4) = (next(one, q2), next(two, q2));
                    let (q5, q6) = (next(one, q4), next(two, q4));
                    let (q7, q8) = (next(one, q6), next(two, q6));
                    let records = [
                        pair(p.add(q), p.add(q4)),
                        pair(p.add(q1), p.add(q5)),
                        pair(p.add(q2), p.add(q6)),
                        pair(p.add(q3), p.add(q7)),
                    ];
                    eight::<0>(records, &k, self.joints.add(v), self.weights.add(v));
                    if v + 8 > self.count || base + q8 > len {
                        // The last of the stream, or of the vertices asked.
                        for end in [q1, q2, q3, q4, q5, q6, q7, q8] {
                            if v == self.count || base + end > len {
                                break;
                            }
                            v += 1;
                            q = end;
                        }
                        (self.v, self.at) = (v, base + q);
                        return true;
                    }
                    let sizes = (q8 - q, q8 - q7);
                    q = q8;
                    sizes
                };
                v += 8;
                // Batches of the same size, eight times the length of their last record: likely alike, and likely more after them.
                times = if size == before { times + 1 } else { 0 };
                before = size;
                if times >= TIMES && size == 8 * last {
                    (self.v, self.at) = (v, base + q);
                    if self.at >= stop {
                        return false;
                    }
                    alike(self, last);
                    // The lengths from there on may still be at hand.
                    (v, q) = (self.v, self.at - base);
                    times = 0;
                }
            }
            (self.v, self.at) = (v, base + q);
        }
        false
    }

    /// Batches as long as their records have `LEN` bytes each.
    ///
    /// # Safety
    /// As [`Self::run`].
    #[inline]
    #[target_feature(enable = "avx2,fma,bmi1,bmi2")]
    unsafe fn alike<const LEN: usize>(&mut self, src: *const u8, len: usize, whole: usize, k: &Constants) {
        let most = (len.min(whole + BATCH).saturating_sub(self.at) / (8 * LEN)).min((self.count - self.v) / 8);
        // SAFETY: the caller's: the `most` batches are in the stream, end before `whole + BATCH`, and have room.
        unsafe {
            let mut p = src.add(self.at);
            let (mut joints, mut weights) = (self.joints.add(self.v), self.weights.add(self.v));
            let mut done = 0;
            while done < most {
                let as_said = match LEN {
                    4 => eight_ones(p, joints, weights),
                    7 => eight_twos(p, k, joints, weights),
                    _ => {
                        let record = |i: usize| pair(p.add(i * LEN), p.add((i + 4) * LEN));
                        eight::<LEN>([record(0), record(1), record(2), record(3)], k, joints, weights)
                    }
                };
                if !as_said {
                    break;
                }
                done += 1;
                p = p.add(8 * LEN);
                joints = joints.add(8);
                weights = weights.add(8);
            }
            self.v += done * 8;
            self.at += done * 8 * LEN;
        }
    }
}

/// For each byte of `blocks` times 32, minus the length of a record that would start there, and minus that of two in a row.
///
/// # Safety
/// AVX2; `blocks * 32 + 9 + 32` readable bytes at `src`; `blocks * 32` writable ones at `one` and `two`, aligned to 32.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn lengths(src: *const u8, blocks: usize, one: *mut i8, two: *mut i8) {
    let three = _mm256_set1_epi8(3);
    let full = _mm256_set1_epi8(-3);
    // From minus the lengths, the place in 16 bytes of the record that follows, bit 7 set when it is not in these; then its place in
    // the 16 after them, bit 7 set when it is not there.
    let places = _mm256_broadcastsi128_si256(_mm_setr_epi8(0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15));
    let near = _mm256_add_epi8(places, _mm256_set1_epi8(0x70));
    let far = _mm256_sub_epi8(places, _mm256_set1_epi8(16));
    // SAFETY: the caller's.
    unsafe {
        let ends = |at: usize| _mm256_cmpeq_epi8(_mm256_loadu_si256(src.add(at).cast()), _mm256_set1_epi8(-1));
        let length = |at: usize| {
            // 255 minus the distance to the first 0xFF among the four joints; 244 without one.
            let x = _mm256_subs_epu8(_mm256_max_epu8(ends(at + 9), full), three);
            let x = _mm256_subs_epu8(_mm256_max_epu8(ends(at + 6), x), three);
            let x = _mm256_subs_epu8(_mm256_max_epu8(ends(at + 3), x), three);
            _mm256_max_epu8(ends(at), x)
        };
        let mut here = length(0);
        for block in 0..blocks {
            let at = block * 32;
            let next = length(at + 32);
            let after = _mm256_permute2x128_si256::<0x21>(here, next);
            let second = _mm256_or_si256(
                _mm256_shuffle_epi8(here, _mm256_sub_epi8(near, here)),
                _mm256_shuffle_epi8(after, _mm256_sub_epi8(far, here)),
            );
            _mm256_store_si256(one.add(at).cast(), here);
            _mm256_store_si256(two.add(at).cast(), _mm256_add_epi8(here, second));
            here = next;
        }
    }
}

struct Constants {
    excess: __m256,
    low: __m256,
    high: __m256,
}

impl Constants {
    #[inline]
    #[target_feature(enable = "avx2")]
    fn new() -> Self {
        Self {
            excess: _mm256_set1_ps(EXCESS),
            low: _mm256_set1_ps(LOW * SCALE),
            high: _mm256_set1_ps(HIGH * SCALE),
        }
    }
}

/// 65536 times the quotients of words, clamped.
#[inline]
#[target_feature(enable = "avx2,fma")]
fn quotients(x: __m256i, k: &Constants) -> __m256 {
    let x = _mm256_cvtepi32_ps(x);
    // 65536 * (x / 65535), rounded once like the quotient (see `unpack`).
    let x = _mm256_fmadd_ps(x, k.excess, x);
    _mm256_min_ps(_mm256_max_ps(x, k.low), k.high)
}

/// The integer forms of the shuffles that interleave: two of the units of these cores have them, only one those of floats.
macro_rules! interleave {
    ($name:ident, $op:ident) => {
        #[inline]
        #[target_feature(enable = "avx2")]
        fn $name(a: __m256, b: __m256) -> __m256 {
            _mm256_castsi256_ps($op(_mm256_castps_si256(a), _mm256_castps_si256(b)))
        }
    };
}
interleave!(low_32, _mm256_unpacklo_epi32);
interleave!(high_32, _mm256_unpackhi_epi32);
interleave!(low_64, _mm256_unpacklo_epi64);
interleave!(high_64, _mm256_unpackhi_epi64);

/// A shuffle kept as it is written: the compiler would merge it with those that follow into more of them.
#[inline]
#[target_feature(enable = "avx2")]
fn pick(x: __m256i, bytes: __m256i) -> __m256i {
    _mm256_shuffle_epi8(x, hidden::wide(bytes))
}

/// Two loads of 16 bytes side by side.
///
/// # Safety
/// They are readable.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn pair(a: *const u8, b: *const u8) -> __m256i {
    // SAFETY: the caller's.
    unsafe { _mm256_inserti128_si256::<1>(_mm256_castsi128_si256(_mm_loadu_si128(a.cast())), _mm_loadu_si128(b.cast())) }
}

/// The lanes of `l[i]` are vertices `i` and `i + 4`. Sixteen bytes a time and in the order of the memory: a store that crosses
/// a cache line, as half of those of 32 bytes would, costs several, and so does going back and forth between two lines.
///
/// # Safety
/// 8 entries are writable at `out`.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn store_lanes(l: [__m256; 4], out: *mut [f32; 4]) {
    // SAFETY: the caller's.
    unsafe {
        for (i, l) in l.into_iter().enumerate() {
            _mm_storeu_ps(out.add(i).cast(), _mm256_castps256_ps128(l));
        }
        for (i, l) in l.into_iter().enumerate() {
            _mm_storeu_ps(out.add(4 + i).cast(), _mm256_extractf128_ps::<1>(l));
        }
    }
}

/// Which bytes are 0xFF, one bit each.
#[inline]
#[target_feature(enable = "avx2")]
fn mask(ends: __m256i) -> u32 {
    _mm256_movemask_epi8(ends) as u32
}

/// Eight records of one influence, 4 bytes each: the joint, a weight that no longer matters, the end. False if they are not that.
///
/// # Safety
/// AVX2; 32 readable bytes at `p`; 8 entries are writable at `joints` and `weights`.
#[inline]
#[target_feature(enable = "avx2")]
unsafe fn eight_ones(p: *const u8, joints: *mut [u8; 4], weights: *mut [f32; 4]) -> bool {
    let rigid = _mm_setr_ps(RIGID[0], RIGID[1], RIGID[2], RIGID[3]);
    let rigid = _mm256_set_m128(rigid, rigid);
    // SAFETY: the caller's.
    unsafe {
        let records = _mm256_loadu_si256(p.cast());
        _mm256_storeu_si256(joints.cast(), _mm256_and_si256(records, _mm256_set1_epi32(0xFF)));
        store_lanes([rigid; 4], weights);
        mask(_mm256_cmpeq_epi8(records, _mm256_set1_epi8(-1))) & 0x9999_9999 == 0x8888_8888
    }
}

/// Eight records of two influences, 7 bytes each: two of them in 16 bytes. False if they are not that.
///
/// # Safety
/// AVX2 and FMA; 58 readable bytes at `p`; 8 entries are writable at `joints` and `weights`.
#[inline]
#[target_feature(enable = "avx2,fma")]
unsafe fn eight_twos(p: *const u8, k: &Constants, joints: *mut [u8; 4], weights: *mut [f32; 4]) -> bool {
    const X: i8 = -1;
    let pick_weights = _mm256_broadcastsi128_si256(_mm_setr_epi8(1, 2, X, X, 4, 5, X, X, 8, 9, X, X, 11, 12, X, X));
    // The joints and the end.
    let pick_joints = _mm256_broadcastsi128_si256(_mm_setr_epi8(0, 3, 6, X, 7, 10, 13, X, X, X, X, X, X, X, X, X));
    // SAFETY: the caller's.
    unsafe {
        // Vertices 0, 1, 4, 5, and 2, 3, 6, 7.
        let (a, b) = (pair(p, p.add(28)), pair(p.add(14), p.add(42)));
        let j = _mm256_unpacklo_epi64(pick(a, pick_joints), pick(b, pick_joints));
        let ends = _mm256_cmpeq_epi8(j, _mm256_set1_epi8(-1));
        _mm256_storeu_si256(joints.cast(), _mm256_andnot_si256(ends, j));
        let shares = |x: __m256i| {
            let x = quotients(pick(x, pick_weights), k);
            _mm256_div_ps(x, _mm256_add_ps(x, _mm256_shuffle_ps::<0b10_11_00_01>(x, x)))
        };
        let (a, b) = (shares(a), shares(b));
        let zero = _mm256_setzero_ps();
        store_lanes([low_64(a, zero), high_64(a, zero), low_64(b, zero), high_64(b, zero)], weights);
        mask(ends) == 0x4444_4444
    }
}

/// Eight records, `i` and `i + 4` in the lanes of `records[i]`, of any lengths or, unless `LEN` is 0, of that one, 10 or 12: false if they
/// are not. Their weights are turned into columns: the sums then need no shuffle.
///
/// # Safety
/// AVX2 and FMA; 8 entries are writable at `joints` and `weights`.
#[inline]
#[target_feature(enable = "avx2,fma")]
unsafe fn eight<const LEN: usize>(records: [__m256i; 4], k: &Constants, joints: *mut [u8; 4], weights: *mut [f32; 4]) -> bool {
    const X: i8 = -1;
    // The weights, then the joints.
    let order = _mm256_broadcastsi128_si256(_mm_setr_epi8(1, 2, 4, 5, 7, 8, 10, 11, 0, 3, 6, 9, X, X, X, X));
    let zero = _mm256_setzero_si256();
    let [a, b, c, d] = records.map(|r| pick(r, order));
    let j = _mm256_unpacklo_epi64(_mm256_unpackhi_epi32(a, b), _mm256_unpackhi_epi32(c, d));
    let ends = _mm256_cmpeq_epi8(j, _mm256_set1_epi8(-1));
    let (ab, cd) = (_mm256_unpacklo_epi16(a, b), _mm256_unpacklo_epi16(c, d));
    let (w01, w23) = (_mm256_unpacklo_epi32(ab, cd), _mm256_unpackhi_epi32(ab, cd));
    let w0 = quotients(_mm256_unpacklo_epi16(w01, zero), k);
    let mut w1 = quotients(_mm256_unpackhi_epi16(w01, zero), k);
    let mut w2 = quotients(_mm256_unpacklo_epi16(w23, zero), k);
    let mut w3 = if LEN == 10 {
        _mm256_setzero_ps()
    } else {
        quotients(_mm256_unpackhi_epi16(w23, zero), k)
    };
    let (j, as_said) = match LEN {
        10 => (_mm256_andnot_si256(ends, j), mask(ends) == 0x8888_8888),
        12 => (j, mask(ends) == 0),
        _ => {
            // All bits from the first 0xFF on, in each group of four joints: the influences that are absent.
            let absent = _mm256_or_si256(ends, _mm256_sub_epi32(zero, ends));
            let j = _mm256_andnot_si256(absent, j);
            // The same as positive numbers, greater the sooner the end. A vertex without influences weighs like one with a single:
            // whatever that is, divided by itself.
            let absent = _mm256_srli_epi32::<1>(absent);
            let past = |least: i32| _mm256_castsi256_ps(_mm256_cmpgt_epi32(absent, _mm256_set1_epi32(least)));
            w1 = _mm256_andnot_ps(past(0x7FFF_8000), w1);
            w2 = _mm256_andnot_ps(past(0x7F80_0000), w2);
            w3 = _mm256_andnot_ps(past(0), w3);
            (j, true)
        }
    };
    let mut sum = _mm256_add_ps(_mm256_add_ps(w0, w1), w2);
    if LEN != 10 {
        sum = _mm256_add_ps(sum, w3);
    }
    let [w0, w1, w2] = [w0, w1, w2].map(|w| _mm256_div_ps(w, sum));
    if LEN != 10 {
        w3 = _mm256_div_ps(w3, sum);
    }
    let (a, b, c, d) = (low_32(w0, w1), low_32(w2, w3), high_32(w0, w1), high_32(w2, w3));
    // SAFETY: the caller's.
    unsafe {
        _mm256_storeu_si256(joints.cast(), j);
        store_lanes([low_64(a, b), high_64(a, b), low_64(c, d), high_64(c, d)], weights);
    }
    as_said
}
