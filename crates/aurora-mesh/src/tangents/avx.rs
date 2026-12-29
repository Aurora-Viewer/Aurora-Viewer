//! The implementation of [`Lanes`] for the processors with AVX but neither AVX2 nor FMA nor BMI (Sandy Bridge, Ivy Bridge, the first
//! AMD ones): eight float lanes at once, whole numbers in two halves.
use super::lanes::{Lanes, NIBBLES, SIDE};
use core::arch::x86_64::*;

#[derive(Clone, Copy)]
pub struct Avx;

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
const DOUBT: i32 = 1 << 15;

#[repr(align(16))]
struct Words([[u16; 8]; 9]);
/// The first `n` lanes set.
static FIRST: Words = {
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
    Words(t)
};
/// What a hit adds in round `r`: 1 in the high byte, the index of the matching lane in the low byte.
static TURNS: Words = {
    let mut t = [[0; 8]; 9];
    let mut r = 0;
    while r < 8 {
        let mut i = 0;
        while i < 8 {
            t[r][i] = 256 + ((i + r) % 8) as u16;
            i += 1;
        }
        r += 1;
    }
    Words(t)
};

/// The arc cosine of four lanes, in f64.
#[inline(always)]
unsafe fn half_acos(x: __m128) -> __m256d {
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
        let z = _mm256_min_pd(_mm256_mul_pd(ax, ax), _mm256_sub_pd(half, _mm256_mul_pd(half, ax)));
        let s = _mm256_sqrt_pd(z);
        macro_rules! fold {
            ($a:expr, $x:expr, $b:expr) => {
                _mm256_add_pd(_mm256_mul_pd($a, $x), $b)
            };
        }
        macro_rules! c {
            ($i:expr) => {
                _mm256_set1_pd(ASIN[$i])
            };
        }
        let z2 = _mm256_mul_pd(z, z);
        let low = fold!(fold!(c!(3), z, c!(2)), z2, fold!(c!(1), z, c!(0)));
        let high = fold!(fold!(c!(7), z, c!(6)), z2, fold!(c!(5), z, c!(4)));
        let p = fold!(high, _mm256_mul_pd(z2, z2), low);
        let y = fold!(_mm256_mul_pd(s, z), p, s);
        // Beyond 1/2: pi/2 - 2 y.
        let w = _mm256_blendv_pd(y, _mm256_sub_pd(right, _mm256_add_pd(y, y)), far);
        _mm256_sub_pd(right, _mm256_xor_pd(w, _mm256_and_pd(sign, x)))
    }
}
#[cold]
#[inline(never)]
unsafe fn sure_acos(x: __m256, r: __m256) -> __m256 {
    let (mut xs, mut rs) = ([0f32; 8], [0f32; 8]);
    // SAFETY: the arrays hold 8 lanes; AVX is there, the caller has it.
    unsafe {
        _mm256_storeu_ps(xs.as_mut_ptr(), x);
        _mm256_storeu_ps(rs.as_mut_ptr(), r);
        for i in 0..8 {
            rs[i] = f64::from(xs[i]).acos() as f32;
        }
        _mm256_loadu_ps(rs.as_ptr())
    }
}

/// Four 128-bit pairs (a and b in the low halves, c and d...) to four component vectors.
#[inline(always)]
pub(super) unsafe fn turn4(a: __m256, b: __m256, c: __m256, d: __m256) -> [__m256; 4] {
    // SAFETY: the processor has the features, as the caller has checked.
    unsafe {
        let (l0, h0) = (_mm256_unpacklo_ps(a, b), _mm256_unpackhi_ps(a, b));
        let (l1, h1) = (_mm256_unpacklo_ps(c, d), _mm256_unpackhi_ps(c, d));
        [
            _mm256_shuffle_ps::<0b01_00_01_00>(l0, l1),
            _mm256_shuffle_ps::<0b11_10_11_10>(l0, l1),
            _mm256_shuffle_ps::<0b01_00_01_00>(h0, h1),
            _mm256_shuffle_ps::<0b11_10_11_10>(h0, h1),
        ]
    }
}
#[inline(always)]
pub(super) unsafe fn pair(lo: *const f32, hi: *const f32) -> __m256 {
    // SAFETY: the processor has the features, as the caller has checked; four floats can be read at both pointers (the caller's word).
    unsafe { _mm256_insertf128_ps::<1>(_mm256_castps128_ps256(_mm_loadu_ps(lo)), _mm_loadu_ps(hi)) }
}
#[inline(always)]
unsafe fn four_words(p: *const u8, stride: usize) -> __m128i {
    // SAFETY: the processor has the features, as the caller has checked; the four words can be read (the caller's word).
    unsafe {
        macro_rules! word {
            ($i:expr) => {
                p.add($i * stride).cast::<i32>().read_unaligned()
            };
        }
        let a = _mm_insert_epi32::<1>(_mm_cvtsi32_si128(word!(0)), word!(1));
        _mm_insert_epi32::<3>(_mm_insert_epi32::<2>(a, word!(2)), word!(3))
    }
}
/// The two halves as whole numbers, and back.
#[inline(always)]
unsafe fn halves(a: __m256) -> [__m128i; 2] {
    // SAFETY: the processor has the features, as the caller has checked.
    unsafe {
        [
            _mm_castps_si128(_mm256_castps256_ps128(a)),
            _mm_castps_si128(_mm256_extractf128_ps::<1>(a)),
        ]
    }
}
#[inline(always)]
unsafe fn join(a: [__m128i; 2]) -> __m256 {
    // SAFETY: the processor has the features, as the caller has checked.
    unsafe { _mm256_castsi256_ps(_mm256_insertf128_si256::<1>(_mm256_castsi128_si256(a[0]), a[1])) }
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

// SAFETY of the blocks below: AVX and POPCNT are there, and the pointers are valid for what the trait says is read or written: both are the
// caller's duty.
impl Lanes for Avx {
    type F = __m256;
    #[inline(always)]
    unsafe fn splat(v: f32) -> __m256 {
        // SAFETY: see the impl.
        unsafe { _mm256_set1_ps(v) }
    }
    #[inline(always)]
    unsafe fn bits(v: u32) -> __m256 {
        // SAFETY: see the impl.
        unsafe { _mm256_castsi256_ps(_mm256_set1_epi32(v as i32)) }
    }
    #[inline(always)]
    unsafe fn load(p: *const f32) -> __m256 {
        // SAFETY: see the impl.
        unsafe { _mm256_loadu_ps(p) }
    }
    #[inline(always)]
    unsafe fn store(p: *mut f32, a: __m256) {
        // SAFETY: see the impl.
        unsafe { _mm256_storeu_ps(p, a) }
    }
    ops! {
        add(a, b) = _mm256_add_ps(a, b);
        sub(a, b) = _mm256_sub_ps(a, b);
        mul(a, b) = _mm256_mul_ps(a, b);
        div(a, b) = _mm256_div_ps(a, b);
        sqrt(a) = _mm256_sqrt_ps(a);
        min(a, b) = _mm256_min_ps(a, b);
        max(a, b) = _mm256_max_ps(a, b);
        floor(a) = _mm256_floor_ps(a);
        and(a, b) = _mm256_and_ps(a, b);
        or(a, b) = _mm256_or_ps(a, b);
        xor(a, b) = _mm256_xor_ps(a, b);
        andnot(a, b) = _mm256_andnot_ps(a, b);
        lt(a, b) = _mm256_cmp_ps::<_CMP_LT_OQ>(a, b);
        le(a, b) = _mm256_cmp_ps::<_CMP_LE_OQ>(a, b);
        eq(a, b) = _mm256_cmp_ps::<_CMP_EQ_OQ>(a, b);
        pick(m, a, b) = _mm256_blendv_ps(b, a, m);
        near_mul_add(a, b, c) = _mm256_add_ps(_mm256_mul_ps(a, b), c);
        near_less(a, b, c) = _mm256_sub_ps(c, _mm256_mul_ps(a, b));
        near_minus(a, b, c) = _mm256_sub_ps(_mm256_mul_ps(a, b), c);
        near_root(a) = _mm256_rsqrt_ps(a);
        to_float(a) = _mm256_cvtepi32_ps(_mm256_castps_si256(a));
        to_int(a) = _mm256_castsi256_ps(_mm256_cvttps_epi32(a));
    }
    #[inline(always)]
    unsafe fn near_inverse(a: __m256) -> __m256 {
        // SAFETY: see the impl.
        unsafe {
            // One step of Newton: a division takes 15 cycles there.
            let r = _mm256_rcp_ps(a);
            _mm256_mul_ps(r, _mm256_sub_ps(_mm256_set1_ps(2.0), _mm256_mul_ps(a, r)))
        }
    }
    #[inline(always)]
    unsafe fn add_int(a: __m256, b: __m256) -> __m256 {
        // SAFETY: see the impl.
        unsafe {
            let ([a, c], [b, d]) = (halves(a), halves(b));
            join([_mm_add_epi32(a, b), _mm_add_epi32(c, d)])
        }
    }
    #[inline(always)]
    unsafe fn mul_int(a: __m256, b: __m256) -> __m256 {
        // SAFETY: see the impl.
        unsafe {
            let ([a, c], [b, d]) = (halves(a), halves(b));
            join([_mm_mullo_epi32(a, b), _mm_mullo_epi32(c, d)])
        }
    }
    #[inline(always)]
    unsafe fn signs(a: __m256) -> u32 {
        // SAFETY: see the impl.
        unsafe { _mm256_movemask_ps(a) as u32 }
    }
    #[inline(always)]
    unsafe fn acos(a: __m256) -> __m256 {
        // SAFETY: see the impl.
        unsafe {
            let lo = half_acos(_mm256_castps256_ps128(a));
            let hi = half_acos(_mm256_extractf128_ps::<1>(a));
            let r = _mm256_insertf128_ps::<1>(_mm256_castps128_ps256(_mm256_cvtpd_ps(lo)), _mm256_cvtpd_ps(hi));
            // Rounding to f32 drops 29 bits: it is certain unless they are within the error, 2^15 units at most, of the middle. They are at
            // the bottom of the low words; moved to the top, with the middle at the sign.
            let low = halves(_mm256_shuffle_ps::<0b10_00_10_00>(_mm256_castpd_ps(lo), _mm256_castpd_ps(hi)));
            let far = _mm_set1_epi32(DOUBT << 3);
            let limit = _mm_set1_epi32(i32::MIN + ((2 * DOUBT + 1) << 3));
            let near = low.map(|l| _mm_cmpgt_epi32(limit, _mm_add_epi32(_mm_slli_epi32::<3>(l), far)));
            if _mm_testz_si128(_mm_or_si128(near[0], near[1]), _mm_set1_epi32(-1)) == 0 {
                sure_acos(a, r)
            } else {
                r
            }
        }
    }
    #[inline(always)]
    unsafe fn over_127(k: __m256) -> __m256 {
        // 1/127 in two parts, the first short enough for an exact product (a test compares the 256 values).
        const FIRST: f32 = 1.0 / 128.0 + 1.0 / 16384.0;
        const REST: f32 = (1.0 / 127.0 - FIRST as f64) as f32;
        // SAFETY: see the impl.
        unsafe { _mm256_add_ps(_mm256_mul_ps(k, _mm256_set1_ps(FIRST)), _mm256_mul_ps(k, _mm256_set1_ps(REST))) }
    }
    #[inline(always)]
    unsafe fn shr<const N: i32>(a: __m256) -> __m256 {
        // SAFETY: see the impl.
        unsafe { join(halves(a).map(|a| _mm_srli_epi32::<N>(a))) }
    }
    #[inline(always)]
    unsafe fn shl<const N: i32>(a: __m256) -> __m256 {
        // SAFETY: see the impl.
        unsafe { join(halves(a).map(|a| _mm_slli_epi32::<N>(a))) }
    }
    #[inline(always)]
    unsafe fn sar<const N: i32>(a: __m256) -> __m256 {
        // SAFETY: see the impl.
        unsafe { join(halves(a).map(|a| _mm_srai_epi32::<N>(a))) }
    }
    #[inline(always)]
    unsafe fn store_codes(p: *mut i8, step: __m256, hand: __m256, null: __m256) {
        // SAFETY: see the impl.
        unsafe {
            let [a, b] = halves(_mm256_castsi256_ps(_mm256_cvtps_epi32(step)));
            let code = _mm_add_epi16(_mm_packs_epi32(a, b), _mm_set1_epi16(1));
            // Saturated, a float keeps its sign; 0 is not one of its values here.
            let ([a, b], [c, d]) = (halves(hand), halves(null));
            let code = _mm_sign_epi16(code, _mm_or_si128(_mm_packs_epi32(a, b), _mm_set1_epi16(1)));
            let code = _mm_andnot_si128(_mm_packs_epi32(c, d), code);
            _mm_storel_epi64(p.cast(), _mm_packs_epi16(code, code));
        }
    }
    #[inline(always)]
    unsafe fn equal32(list: &[u16; 32], x: u16) -> u32 {
        // SAFETY: the processor has the features, as the caller has checked; the list is 64 bytes.
        unsafe {
            let (p, x) = (list.as_ptr().cast::<__m128i>(), _mm_set1_epi16(x as i16));
            macro_rules! half {
                ($i:expr) => {{
                    let a = _mm_cmpeq_epi16(_mm_loadu_si128(p.add($i)), x);
                    let b = _mm_cmpeq_epi16(_mm_loadu_si128(p.add($i + 1)), x);
                    _mm_movemask_epi8(_mm_packs_epi16(a, b)) as u32
                }};
            }
            half!(0) | half!(2) << 16
        }
    }
    #[inline(always)]
    unsafe fn normals(p: *const u8, stride: usize) -> [__m256; 3] {
        // SAFETY: see the impl.
        unsafe {
            // By component: x of the four, y, z.
            let turn = _mm_setr_epi8(0, 4, 8, 12, 1, 5, 9, 13, 2, 6, 10, 14, -1, -1, -1, -1);
            let least = _mm_set1_epi8(-127);
            let a = _mm_shuffle_epi8(_mm_max_epi8(four_words(p, stride), least), turn);
            let b = _mm_shuffle_epi8(_mm_max_epi8(four_words(p.add(4 * stride), stride), least), turn);
            // (no closure around instructions the target does not have: they would not be inlined)
            macro_rules! component {
                ($a:expr, $b:expr) => {
                    _mm256_cvtepi32_ps(_mm256_castps_si256(join([
                        _mm_cvtepi8_epi32($a),
                        _mm_cvtepi8_epi32($b),
                    ])))
                };
            }
            [
                component!(a, b),
                component!(_mm_srli_si128::<4>(a), _mm_srli_si128::<4>(b)),
                component!(_mm_srli_si128::<8>(a), _mm_srli_si128::<8>(b)),
            ]
        }
    }
    #[inline(always)]
    unsafe fn sides(s: [__m256; 3], k: __m256, t: [__m256; 3], mark: __m256) -> __m256 {
        // SAFETY: see the impl.
        unsafe {
            // The eight whole numbers of each component in one register.
            macro_rules! whole {
                ($x:expr) => {{
                    let [a, b] = halves(_mm256_castsi256_ps(_mm256_cvtps_epi32($x)));
                    _mm_packs_epi32(a, b)
                }};
            }
            let s = [
                whole!(_mm256_mul_ps(s[0], k)),
                whole!(_mm256_mul_ps(s[1], k)),
                whole!(_mm256_mul_ps(s[2], k)),
            ];
            let t = [whole!(t[0]), whole!(t[1]), whole!(t[2])];
            let table = _mm_loadu_si128(NIBBLES.as_ptr().cast());
            // Two by two, one per byte and plus 8, then their marks.
            macro_rules! two {
                ($a:expr, $b:expr, $places:expr) => {{
                    // The first plus 8 borrows nothing from the second.
                    let both = _mm_add_epi16(_mm_add_epi16($a, _mm_set1_epi16(0x0808)), _mm_slli_epi16::<8>($b));
                    _mm_maddubs_epi16(_mm_shuffle_epi8(table, both), _mm_set1_epi16($places))
                }};
            }
            let marks = _mm_or_si128(two!(s[0], s[1], 0x0401), two!(s[2], t[0], 0x4010));
            let marks = _mm_or_si128(marks, _mm_slli_epi16::<8>(two!(t[1], t[2], 0x0401)));
            // Twelve bits, from the bit SIDE on.
            let marks = _mm_slli_epi16::<{ SIDE as i32 }>(marks);
            let zero = _mm_setzero_si128();
            _mm256_or_ps(join([_mm_unpacklo_epi16(marks, zero), _mm_unpackhi_epi16(marks, zero)]), mark)
        }
    }
    #[inline(always)]
    unsafe fn add_term(at: *mut [f32; 4], term: *const [f32; 4]) -> u32 {
        // SAFETY: see the impl.
        unsafe {
            let was = (*at)[3].to_bits();
            let (a, b) = (_mm_load_ps(at.cast()), _mm_load_ps(term.cast()));
            let sum = _mm_castps_si128(_mm_blend_ps::<8>(_mm_add_ps(a, b), _mm_or_ps(a, b)));
            _mm_store_si128(at.cast(), _mm_add_epi32(sum, _mm_setr_epi32(0, 0, 0, 1)));
            was
        }
    }
    #[inline(always)]
    unsafe fn load_words(p: *const u8, stride: usize) -> __m256 {
        // SAFETY: see the impl.
        unsafe { join([four_words(p, stride), four_words(p.add(4 * stride), stride)]) }
    }
    #[inline(always)]
    unsafe fn load3(p: *const f32) -> [__m256; 3] {
        // SAFETY: see the impl.
        unsafe {
            // x0 y0 z0 x1 | x4 y4 z4 x5, y1 z1 x2 y2 | y5.., z2 x3 y3 z3 | z6..
            let a = pair(p, p.add(12));
            let b = pair(p.add(4), p.add(16));
            let c = pair(p.add(8), p.add(20));
            let xy = _mm256_shuffle_ps::<0b10_01_11_10>(b, c); // x2 y2 x3 y3
            let yz = _mm256_shuffle_ps::<0b01_00_10_01>(a, b); // y0 z0 y1 z1
            [
                _mm256_shuffle_ps::<0b10_00_11_00>(a, xy),
                _mm256_shuffle_ps::<0b11_01_10_00>(yz, xy),
                _mm256_shuffle_ps::<0b11_00_11_01>(yz, c),
            ]
        }
    }
    #[inline(always)]
    unsafe fn load2(p: *const f32) -> [__m256; 2] {
        // SAFETY: see the impl.
        unsafe {
            let (a, b) = (pair(p, p.add(8)), pair(p.add(4), p.add(12)));
            [_mm256_shuffle_ps::<0b10_00_10_00>(a, b), _mm256_shuffle_ps::<0b11_01_11_01>(a, b)]
        }
    }
    #[inline(always)]
    unsafe fn load4(p: *const u8, stride: usize) -> [__m256; 4] {
        // SAFETY: see the impl.
        unsafe {
            macro_rules! two {
                ($i:expr) => {
                    pair(p.add($i * stride).cast(), p.add(($i + 4) * stride).cast())
                };
            }
            turn4(two!(0), two!(1), two!(2), two!(3))
        }
    }
    #[inline(always)]
    unsafe fn records(base: *const [f32; 8], at: *const u16, step: usize) -> [__m256; 8] {
        // SAFETY: see the impl.
        unsafe {
            macro_rules! one {
                ($i:expr) => {
                    base.add(usize::from(*at.add($i * step))).cast::<f32>()
                };
            }
            let r: [*const f32; 8] = [one!(0), one!(1), one!(2), one!(3), one!(4), one!(5), one!(6), one!(7)];
            let l = turn4(pair(r[0], r[4]), pair(r[1], r[5]), pair(r[2], r[6]), pair(r[3], r[7]));
            macro_rules! high {
                ($i:expr) => {
                    pair(r[$i].add(4), r[$i + 4].add(4))
                };
            }
            let h = turn4(high!(0), high!(1), high!(2), high!(3));
            [l[0], l[1], l[2], l[3], h[0], h[1], h[2], h[3]]
        }
    }
    #[inline(always)]
    unsafe fn store_records(p: *mut [f32; 8], a: [__m256; 8]) {
        // Sixteen bytes at a time: a store of 32 takes the port twice, and the halves are where they go already.
        // SAFETY: see the impl.
        unsafe {
            let p = p.cast::<f32>();
            for (at, four) in [(0, turn4(a[0], a[1], a[2], a[3])), (4, turn4(a[4], a[5], a[6], a[7]))] {
                for (i, q) in four.into_iter().enumerate() {
                    _mm_store_ps(p.add(8 * i + at), _mm256_castps256_ps128(q));
                    _mm_store_ps(p.add(8 * i + 32 + at), _mm256_extractf128_ps::<1>(q));
                }
            }
        }
    }
    #[inline(always)]
    unsafe fn store4(p: *mut [f32; 4], a: [__m256; 4]) {
        // SAFETY: see the impl.
        unsafe {
            let q = turn4(a[0], a[1], a[2], a[3]);
            for (i, q) in q.into_iter().enumerate() {
                _mm_store_ps(p.add(i).cast(), _mm256_castps256_ps128(q));
                _mm_store_ps(p.add(i + 4).cast(), _mm256_extractf128_ps::<1>(q));
            }
        }
    }
    #[inline(always)]
    unsafe fn ring(slots: *const [u32; 8], n: usize, v: usize) -> (bool, u64) {
        // SAFETY: the processor has the features, as the caller has checked; the slots are one aligned array, `n` is at most 8, the length
        // of `FIRST` less one.
        unsafe {
            debug_assert!((1..=8).contains(&n));
            let split = _mm_setr_epi8(0, 1, 4, 5, 8, 9, 12, 13, 2, 3, 6, 7, 10, 11, 14, 15);
            let a = _mm_shuffle_epi8(_mm_load_si128(slots.cast()), split);
            let b = _mm_shuffle_epi8(_mm_load_si128(slots.cast::<__m128i>().add(1)), split);
            let used = _mm_load_si128(FIRST.0.as_ptr().add(n).cast());
            let next = _mm_unpacklo_epi64(a, b);
            // An unused lane has v itself as its previous point: nobody's next point.
            let prev = _mm_blendv_epi8(_mm_set1_epi16(v as i16), _mm_unpackhi_epi64(a, b), used);
            macro_rules! round {
                ($r:expr) => {
                    _mm_and_si128(
                        _mm_cmpeq_epi16(next, _mm_alignr_epi8::<{ 2 * $r }>(prev, prev)),
                        _mm_load_si128(TURNS.0.as_ptr().add($r).cast()),
                    )
                };
            }
            let low = _mm_add_epi16(_mm_add_epi16(round!(0), round!(1)), _mm_add_epi16(round!(2), round!(3)));
            let high = _mm_add_epi16(_mm_add_epi16(round!(4), round!(5)), _mm_add_epi16(round!(6), round!(7)));
            let hits = _mm_and_si128(_mm_add_epi16(low, high), used);
            follow(hits, n)
        }
    }
    #[inline(always)]
    unsafe fn scan(ix: &[u16]) -> (u16, bool) {
        // SAFETY: the processor has the features, as the caller has checked; eight indices are read only where they are left in the slice.
        unsafe {
            let one = _mm_set1_epi16(1);
            let last = _mm_set1_epi16(0x0f0e);
            let mut top = _mm_setzero_si128();
            let mut i = 0;
            // limit: one more than the greatest index so far, in every lane.
            let mut limit = _mm_setzero_si128();
            while i + 8 <= ix.len() {
                let x = _mm_loadu_si128(ix.as_ptr().add(i).cast());
                let up = _mm_adds_epu16(x, one);
                // The greatest of the lanes before each one, by doubling.
                let a = _mm_max_epu16(up, _mm_slli_si128::<2>(up));
                let a = _mm_max_epu16(a, _mm_slli_si128::<4>(a));
                let a = _mm_max_epu16(_mm_max_epu16(a, _mm_slli_si128::<8>(a)), limit);
                let before = _mm_alignr_epi8::<14>(a, limit);
                top = _mm_max_epu16(top, x);
                i += 8;
                if _mm_movemask_epi8(_mm_cmpeq_epi16(_mm_max_epu16(x, before), before)) != 0xffff {
                    // Not in order: only the greatest index is left to find.
                    while i + 8 <= ix.len() {
                        top = _mm_max_epu16(top, _mm_loadu_si128(ix.as_ptr().add(i).cast()));
                        i += 8;
                    }
                    return (greatest(top, &ix[i..]), false);
                }
                limit = _mm_shuffle_epi8(a, last);
            }
            let mut last = _mm_extract_epi16::<0>(limit) as u16;
            let mut fits = true;
            for &x in &ix[i..] {
                fits &= x <= last;
                last = last.max(x.saturating_add(1));
            }
            (greatest(top, &ix[i..]), fits)
        }
    }
}

/// From the hits of each corner (their number in the high byte, the only one's index in the low byte) to what [`Lanes::ring`] says.
#[inline(always)]
pub(super) unsafe fn follow(hits: __m128i, n: usize) -> (bool, u64) {
    // SAFETY: the processor has the features, as the caller has checked.
    unsafe {
        let twice = _mm_testz_si128(hits, _mm_set1_epi16(0x0e00)) == 0;
        // after[i]: the corner whose previous point is the next point of corner i, 8 for nobody. Byte 8 is a sink.
        let nobody = _mm_xor_si128(hits, _mm_set1_epi16(0x100));
        let wide = _mm_or_si128(nobody, _mm_srli_epi16::<5>(nobody));
        let mut after = _mm_or_si128(
            _mm_shuffle_epi8(wide, _mm_setr_epi8(0, 2, 4, 6, 8, 10, 12, 14, -1, -1, -1, -1, -1, -1, -1, -1)),
            _mm_setr_epi32(0, 0, 8, 0),
        );
        let ends = _mm_cmpeq_epi8(after, _mm_set1_epi8(8));
        let order = if twice { u64::MAX } else { _mm_cvtsi128_si64(after) as u64 };
        // What a walk from each corner sees, doubled three times.
        let mut seen = _mm_setr_epi8(1, 2, 4, 8, 16, 32, 64, -128, 0, 0, 0, 0, 0, 0, 0, 0);
        for _ in 0..2 {
            seen = _mm_or_si128(seen, _mm_shuffle_epi8(seen, after));
            after = _mm_shuffle_epi8(after, after);
        }
        seen = _mm_or_si128(seen, _mm_shuffle_epi8(seen, after));
        let all = (1i32 << n) - 1;
        let full = _mm_movemask_epi8(_mm_cmpeq_epi8(seen, _mm_set1_epi8(all as i8))) & all;
        // Seen whole from everywhere: a cycle. From one corner, with an end: a path. A walk that closes on its middle has no end.
        let open = _mm_movemask_epi8(ends) & all;
        (!twice & ((full == all) | ((full != 0) & (open != 0))), order)
    }
}

#[inline(always)]
unsafe fn greatest(top: __m128i, rest: &[u16]) -> u16 {
    // SAFETY: the processor has the features, as the caller has checked.
    unsafe {
        // The least of the complements.
        let m = !(_mm_extract_epi16::<0>(_mm_minpos_epu16(_mm_xor_si128(top, _mm_set1_epi16(-1)))) as u16);
        rest.iter().fold(m, |m, &x| m.max(x))
    }
}
