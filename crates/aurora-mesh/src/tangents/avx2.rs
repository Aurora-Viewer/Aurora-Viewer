//! The AVX2 implementation of [`Lanes`].
use super::avx::{Avx, follow, turn4};
use super::lanes::{Lanes, NIBBLE, NIBBLES, SIDE};
use core::arch::x86_64::*;

#[derive(Clone, Copy)]
pub struct Avx2;

/// asin(s) = s + s*z*P(z), z = s*s in 0..=1/4: minimax P of degree 7, relative error of the arc sine 2^-39.8.
#[allow(clippy::excessive_precision)]
const ASIN: [f64; 8] = [
    0.16666666626723351313,
    0.075000050421890749109,
    0.044640687672698353388,
    0.030426843201152255745,
    0.021862997548067592195,
    0.02065908822211467402,
    0.0019483361089645308182,
    0.032941869120972330682,
];
/// Above every error of [`half_acos`], in units of the last place of its f64 result.
const DOUBT: i64 = 1 << 15;

/// `[u16; 8]`: the first `n` lanes set.
static FIRST: [[u16; 8]; 9] = {
    let mut t = [[0; 8]; 9];
    let mut n = 0;
    while n < 9 {
        let mut i = 0;
        while i < n {
            t[n][i] = 0xffff;
            i += 1;
        }
        n += 1;
    }
    t
};
#[repr(align(32))]
struct Turns([[u16; 16]; 4]);
/// What a hit adds in round `r`: 1 in the high byte, the index of the matching lane in the low byte.
static TURNS: Turns = {
    let mut t = [[0; 16]; 4];
    let mut r = 0;
    while r < 4 {
        let mut i = 0;
        while i < 8 {
            t[r][i] = 256 + ((i + r) % 8) as u16;
            t[r][i + 8] = 256 + ((i + r + 4) % 8) as u16;
            i += 1;
        }
        r += 1;
    }
    Turns(t)
};

/// The arc cosine of four lanes rounded to f32, and the mask of the lanes whose rounding is not certain.
#[inline(always)]
unsafe fn half_acos(x: __m128) -> (__m128, i32) {
    // SAFETY: the processor has the features, as the caller has checked.
    unsafe {
        let sign = _mm256_set1_pd(-0.0);
        let half = _mm256_set1_pd(0.5);
        let right = _mm256_set1_pd(core::f64::consts::FRAC_PI_2);
        let x = _mm256_cvtps_pd(x);
        let ax = _mm256_andnot_pd(sign, x);
        let far = _mm256_cmp_pd::<_CMP_GT_OQ>(ax, half);
        // |x| <= 1/2: asin(|x|) = w, whose square is exact. Beyond, pi/2 - 2 asin(sqrt((1 - |x|)/2)), 1 - |x| being exact. The square is
        // the lesser of the two on each side of 1/2, and its root is |x| again on the first.
        let z = _mm256_min_pd(_mm256_mul_pd(ax, ax), _mm256_fnmadd_pd(half, ax, half));
        let s = _mm256_sqrt_pd(z);
        macro_rules! c {
            ($i:expr) => {
                _mm256_set1_pd(ASIN[$i])
            };
        }
        let z2 = _mm256_mul_pd(z, z);
        let low = _mm256_fmadd_pd(_mm256_fmadd_pd(c!(3), z, c!(2)), z2, _mm256_fmadd_pd(c!(1), z, c!(0)));
        let high = _mm256_fmadd_pd(_mm256_fmadd_pd(c!(7), z, c!(6)), z2, _mm256_fmadd_pd(c!(5), z, c!(4)));
        let p = _mm256_fmadd_pd(high, _mm256_mul_pd(z2, z2), low);
        let y = _mm256_fmadd_pd(_mm256_mul_pd(s, z), p, s);
        let times = _mm256_permutevar_pd(_mm256_setr_pd(1.0, -2.0, 1.0, -2.0), _mm256_castpd_si256(far));
        let w = _mm256_fmadd_pd(y, times, _mm256_and_pd(far, right));
        let r = _mm256_sub_pd(right, _mm256_xor_pd(w, _mm256_and_pd(sign, x)));
        // Rounding to f32 drops 29 bits: it is certain unless they are within the error, 2^15 units at most, of the middle.
        let bits = _mm256_and_si256(
            _mm256_add_epi64(_mm256_castpd_si256(r), _mm256_set1_epi64x((1 << 28) + DOUBT)),
            _mm256_set1_epi64x((1 << 29) - 1),
        );
        let doubt = _mm256_cmpgt_epi64(_mm256_set1_epi64x(2 * DOUBT + 1), bits);
        (_mm256_cvtpd_ps(r), _mm256_movemask_pd(_mm256_castsi256_pd(doubt)))
    }
}
#[cold]
#[inline(never)]
unsafe fn sure_acos(x: __m256, r: __m256, doubt: i32) -> __m256 {
    let (mut xs, mut rs) = ([0f32; 8], [0f32; 8]);
    // SAFETY: the arrays hold 8 lanes; AVX is there, the caller has it.
    unsafe {
        _mm256_storeu_ps(xs.as_mut_ptr(), x);
        _mm256_storeu_ps(rs.as_mut_ptr(), r);
        for i in 0..8 {
            if doubt >> i & 1 != 0 {
                rs[i] = f64::from(xs[i]).acos() as f32;
            }
        }
        _mm256_loadu_ps(rs.as_ptr())
    }
}

/// The operations that need no more than AVX: those of [`Avx`].
macro_rules! as_avx {
    ($($name:ident($($a:ident: $t:ty),*) $(-> $r:ty)?;)+) => { $(
        #[inline(always)]
        unsafe fn $name($($a: $t),*) $(-> $r)? {
            // SAFETY: the same promise, by a processor that has more.
            unsafe { Avx::$name($($a),*) }
        }
    )+ };
}

macro_rules! ops {
    ($($name:ident($($a:ident),+) = $e:expr;)+) => { $(
        #[inline(always)]
        unsafe fn $name($($a: __m256),+) -> __m256 {
            // SAFETY: see the impl; no pointer here.
            unsafe { $e }
        }
    )+ };
}

// SAFETY of the blocks below: AVX2, FMA, BMI1 and POPCNT are there, and the pointers are valid for what the trait says is read or written:
// both are the caller's duty.
impl Lanes for Avx2 {
    type F = __m256;
    as_avx! {
        splat(v: f32) -> __m256;
        bits(v: u32) -> __m256;
        load(p: *const f32) -> __m256;
        store(p: *mut f32, a: __m256);
        signs(a: __m256) -> u32;
        add_term(at: *mut [f32; 4], term: *const [f32; 4]) -> u32;
        load3(p: *const f32) -> [__m256; 3];
        load2(p: *const f32) -> [__m256; 2];
        load4(p: *const u8, stride: usize) -> [__m256; 4];
        records(base: *const [f32; 8], at: *const u16, step: usize) -> [__m256; 8];
        store4(p: *mut [f32; 4], a: [__m256; 4]);
        add(a: __m256, b: __m256) -> __m256;
        sub(a: __m256, b: __m256) -> __m256;
        mul(a: __m256, b: __m256) -> __m256;
        div(a: __m256, b: __m256) -> __m256;
        sqrt(a: __m256) -> __m256;
        min(a: __m256, b: __m256) -> __m256;
        max(a: __m256, b: __m256) -> __m256;
        floor(a: __m256) -> __m256;
        and(a: __m256, b: __m256) -> __m256;
        or(a: __m256, b: __m256) -> __m256;
        xor(a: __m256, b: __m256) -> __m256;
        andnot(a: __m256, b: __m256) -> __m256;
        lt(a: __m256, b: __m256) -> __m256;
        le(a: __m256, b: __m256) -> __m256;
        eq(a: __m256, b: __m256) -> __m256;
        pick(m: __m256, a: __m256, b: __m256) -> __m256;
        near_root(a: __m256) -> __m256;
        to_float(a: __m256) -> __m256;
        to_int(a: __m256) -> __m256;
    }
    ops! {
        near_mul_add(a, b, c) = _mm256_fmadd_ps(a, b, c);
        near_less(a, b, c) = _mm256_fnmadd_ps(a, b, c);
        near_minus(a, b, c) = _mm256_fmsub_ps(a, b, c);
        near_inverse(a) = _mm256_div_ps(_mm256_set1_ps(1.0), a);
        add_int(a, b) = _mm256_castsi256_ps(_mm256_add_epi32(_mm256_castps_si256(a), _mm256_castps_si256(b)));
        mul_int(a, b) = _mm256_castsi256_ps(_mm256_mullo_epi32(_mm256_castps_si256(a), _mm256_castps_si256(b)));
    }
    #[inline(always)]
    unsafe fn acos(a: __m256) -> __m256 {
        // SAFETY: see the impl.
        unsafe {
            let (lo, doubt_lo) = half_acos(_mm256_castps256_ps128(a));
            let (hi, doubt_hi) = half_acos(_mm256_extractf128_ps::<1>(a));
            let r = _mm256_insertf128_ps::<1>(_mm256_castps128_ps256(lo), hi);
            let doubt = doubt_lo | doubt_hi << 4;
            if doubt != 0 { sure_acos(a, r, doubt) } else { r }
        }
    }
    #[inline(always)]
    unsafe fn over_127(k: __m256) -> __m256 {
        // One correction of k * (1/127) gives the rounded quotient (a test compares the 256 values).
        // SAFETY: see the impl.
        unsafe {
            let r = _mm256_set1_ps(1.0 / 127.0);
            let q = _mm256_mul_ps(k, r);
            _mm256_fmadd_ps(_mm256_fnmadd_ps(q, _mm256_set1_ps(127.0), k), r, q)
        }
    }
    #[inline(always)]
    unsafe fn shr<const N: i32>(a: __m256) -> __m256 {
        // SAFETY: see the impl.
        unsafe { _mm256_castsi256_ps(_mm256_srli_epi32::<N>(_mm256_castps_si256(a))) }
    }
    #[inline(always)]
    unsafe fn shl<const N: i32>(a: __m256) -> __m256 {
        // SAFETY: see the impl.
        unsafe { _mm256_castsi256_ps(_mm256_slli_epi32::<N>(_mm256_castps_si256(a))) }
    }
    #[inline(always)]
    unsafe fn sar<const N: i32>(a: __m256) -> __m256 {
        // SAFETY: see the impl.
        unsafe { _mm256_castsi256_ps(_mm256_srai_epi32::<N>(_mm256_castps_si256(a))) }
    }
    #[inline(always)]
    unsafe fn store_codes(p: *mut i8, step: __m256, hand: __m256, null: __m256) {
        // SAFETY: see the impl.
        unsafe {
            let code = _mm256_add_epi32(_mm256_cvtps_epi32(step), _mm256_set1_epi32(1));
            let code = _mm256_sign_epi32(code, _mm256_or_si256(_mm256_castps_si256(hand), _mm256_set1_epi32(1)));
            let code = _mm256_andnot_si256(_mm256_castps_si256(null), code);
            let code = _mm_packs_epi32(_mm256_castsi256_si128(code), _mm256_extracti128_si256::<1>(code));
            _mm_storel_epi64(p.cast(), _mm_packs_epi16(code, code));
        }
    }
    #[inline(always)]
    unsafe fn equal32(list: &[u16; 32], x: u16) -> u32 {
        // SAFETY: the processor has the features, as the caller has checked; the list is 64 bytes.
        unsafe {
            let (p, x) = (list.as_ptr().cast::<__m256i>(), _mm256_set1_epi16(x as i16));
            let e = _mm256_packs_epi16(
                _mm256_cmpeq_epi16(_mm256_loadu_si256(p), x),
                _mm256_cmpeq_epi16(_mm256_loadu_si256(p.add(1)), x),
            );
            // The quarters come out in the order 0 2 1 3.
            _mm256_movemask_epi8(_mm256_permute4x64_epi64::<0b11_01_10_00>(e)) as u32
        }
    }
    #[inline(always)]
    unsafe fn normals(p: *const u8, stride: usize) -> [__m256; 3] {
        // SAFETY: see the impl.
        unsafe {
            let w = _mm256_max_epi8(_mm256_castps_si256(Self::load_words(p, stride)), _mm256_set1_epi8(-127));
            // (no closure around instructions the target does not have: they would not be inlined)
            macro_rules! top {
                ($w:expr) => {
                    _mm256_cvtepi32_ps(_mm256_srai_epi32::<24>($w))
                };
            }
            [
                top!(_mm256_slli_epi32::<24>(w)),
                top!(_mm256_slli_epi32::<16>(w)),
                top!(_mm256_slli_epi32::<8>(w)),
            ]
        }
    }
    #[inline(always)]
    unsafe fn sides(s: [__m256; 3], k: __m256, t: [__m256; 3], mark: __m256) -> __m256 {
        // SAFETY: see the impl.
        unsafe {
            // Each number in the low byte of its lane, the next one zero.
            let bias = _mm256_set1_ps(NIBBLE);
            macro_rules! low {
                ($x:expr) => {
                    _mm256_castps_si256($x)
                };
            }
            let s = [
                low!(_mm256_fmadd_ps(s[0], k, bias)),
                low!(_mm256_fmadd_ps(s[1], k, bias)),
                low!(_mm256_fmadd_ps(s[2], k, bias)),
            ];
            let t = [
                low!(_mm256_add_ps(t[0], bias)),
                low!(_mm256_add_ps(t[1], bias)),
                low!(_mm256_add_ps(t[2], bias)),
            ];
            // Four of them, one per byte, then two in the bytes 0 and 2.
            let a = _mm256_or_si256(s[0], _mm256_slli_epi32::<8>(s[1]));
            let b = _mm256_or_si256(s[2], _mm256_slli_epi32::<8>(t[0]));
            let four = _mm256_blend_epi16::<0b1010_1010>(a, _mm256_slli_epi32::<16>(b));
            let two = _mm256_blend_epi16::<0b1010_1010>(t[1], _mm256_slli_epi32::<16>(t[2]));
            let table = _mm256_broadcastsi128_si256(_mm_loadu_si128(NIBBLES.as_ptr().cast()));
            let one = _mm256_set1_epi16(1);
            // Two bits per number, side by side.
            let four = _mm256_maddubs_epi16(_mm256_shuffle_epi8(table, four), _mm256_set1_epi32(0x4010_0401));
            let two = _mm256_maddubs_epi16(_mm256_shuffle_epi8(table, two), _mm256_set1_epi32(0x0004_0001));
            let four = _mm256_slli_epi32::<{ SIDE as i32 }>(_mm256_madd_epi16(four, one));
            let two = _mm256_slli_epi32::<{ SIDE as i32 + 8 }>(_mm256_madd_epi16(two, one));
            _mm256_or_ps(_mm256_castsi256_ps(_mm256_or_si256(four, two)), mark)
        }
    }
    #[inline(always)]
    unsafe fn load_words(p: *const u8, stride: usize) -> __m256 {
        // SAFETY: see the impl.
        unsafe {
            macro_rules! two {
                ($i:expr) => {
                    _mm_unpacklo_epi32(
                        _mm_loadu_si32(p.add($i * stride)),
                        _mm_loadu_si32(p.add(($i + 1) * stride)),
                    )
                };
            }
            let (low, high) = (_mm_unpacklo_epi64(two!(0), two!(2)), _mm_unpacklo_epi64(two!(4), two!(6)));
            _mm256_castsi256_ps(_mm256_inserti128_si256::<1>(_mm256_castsi128_si256(low), high))
        }
    }
    #[inline(always)]
    unsafe fn store_records(p: *mut [f32; 8], a: [__m256; 8]) {
        // SAFETY: see the impl.
        unsafe {
            let l = turn4(a[0], a[1], a[2], a[3]);
            let h = turn4(a[4], a[5], a[6], a[7]);
            for i in 0..4 {
                _mm256_store_ps(p.add(i).cast(), _mm256_permute2f128_ps::<0x20>(l[i], h[i]));
                _mm256_store_ps(p.add(i + 4).cast(), _mm256_permute2f128_ps::<0x31>(l[i], h[i]));
            }
        }
    }
    #[inline(always)]
    unsafe fn ring(slots: *const [u32; 8], n: usize, v: usize) -> (bool, u64) {
        // SAFETY: the processor has the features, as the caller has checked; the slots are one aligned array, `n` is at most 8, the length
        // of `FIRST` less one.
        unsafe {
            debug_assert!((1..=8).contains(&n));
            let split = _mm256_setr_epi8(
                0, 1, 4, 5, 8, 9, 12, 13, 2, 3, 6, 7, 10, 11, 14, 15, 0, 1, 4, 5, 8, 9, 12, 13, 2, 3, 6, 7, 10, 11, 14, 15,
            );
            let s = _mm256_permute4x64_epi64::<0b11_01_10_00>(_mm256_shuffle_epi8(_mm256_load_si256(slots.cast()), split));
            let used = _mm_loadu_si128(FIRST.as_ptr().add(n).cast());
            // An unused lane has v itself as its previous point: nobody's next point.
            let prev = _mm_blendv_epi8(_mm_set1_epi16(v as i16), _mm256_extracti128_si256::<1>(s), used);
            let next = _mm256_permute2x128_si256::<0>(s, s);
            // The low half meets the lanes 0 to 3 further on, the high half 4 to 7.
            let mut turning = _mm256_inserti128_si256::<1>(_mm256_castsi128_si256(prev), _mm_shuffle_epi32::<0x4e>(prev));
            macro_rules! round {
                ($r:expr) => {
                    _mm256_and_si256(
                        _mm256_cmpeq_epi16(next, turning),
                        _mm256_load_si256(TURNS.0.as_ptr().add($r).cast()),
                    )
                };
            }
            let mut hits = round!(0);
            for r in 1..4 {
                turning = _mm256_alignr_epi8::<2>(turning, turning);
                hits = _mm256_add_epi16(hits, round!(r));
            }
            let hits = _mm_and_si128(
                _mm_add_epi16(_mm256_castsi256_si128(hits), _mm256_extracti128_si256::<1>(hits)),
                used,
            );
            follow(hits, n)
        }
    }
    #[inline(always)]
    unsafe fn scan(ix: &[u16]) -> (u16, bool) {
        // SAFETY: the processor has the features, as the caller has checked; sixteen indices are read only where they are left in the
        // slice.
        unsafe {
            let one = _mm256_set1_epi16(1);
            let mut top = _mm256_setzero_si256();
            let mut i = 0;
            // limit: one more than the greatest index so far, in every lane.
            let mut limit = _mm256_setzero_si256();
            while i + 16 <= ix.len() {
                let x = _mm256_loadu_si256(ix.as_ptr().add(i).cast());
                let up = _mm256_adds_epu16(x, one);
                // The greatest of the lanes before each one, by doubling, inside each half then across.
                let a = _mm256_max_epu16(up, _mm256_slli_si256::<2>(up));
                let a = _mm256_max_epu16(a, _mm256_slli_si256::<4>(a));
                let a = _mm256_max_epu16(a, _mm256_slli_si256::<8>(a));
                let carry = _mm256_shuffle_epi8(_mm256_permute2x128_si256::<0x08>(a, a), _mm256_set1_epi16(0x0f0e));
                let a = _mm256_max_epu16(_mm256_max_epu16(a, carry), limit);
                let before = _mm256_alignr_epi8::<14>(a, _mm256_permute2x128_si256::<0x02>(a, limit));
                top = _mm256_max_epu16(top, x);
                i += 16;
                if _mm256_testc_si256(_mm256_cmpeq_epi16(_mm256_max_epu16(x, before), before), _mm256_set1_epi16(-1)) == 0 {
                    // Not in order: only the greatest index is left to find.
                    while i + 16 <= ix.len() {
                        top = _mm256_max_epu16(top, _mm256_loadu_si256(ix.as_ptr().add(i).cast()));
                        i += 16;
                    }
                    return (greatest(top, &ix[i..]), false);
                }
                limit = _mm256_permute4x64_epi64::<0b11_11_11_11>(_mm256_shuffle_epi8(a, _mm256_set1_epi16(0x0f0e)));
            }
            let mut last = _mm256_extract_epi16::<0>(limit) as u16;
            let mut fits = true;
            for &x in &ix[i..] {
                fits &= x <= last;
                last = last.max(x.saturating_add(1));
            }
            (greatest(top, &ix[i..]), fits)
        }
    }
}

#[inline(always)]
unsafe fn greatest(top: __m256i, rest: &[u16]) -> u16 {
    // SAFETY: the processor has the features, as the caller has checked.
    unsafe {
        let m = _mm_max_epu16(_mm256_castsi256_si128(top), _mm256_extracti128_si256::<1>(top));
        // The least of the complements.
        let m = !(_mm_extract_epi16::<0>(_mm_minpos_epu16(_mm_xor_si128(m, _mm_set1_epi16(-1)))) as u16);
        rest.iter().fold(m, |m, &x| m.max(x))
    }
}
