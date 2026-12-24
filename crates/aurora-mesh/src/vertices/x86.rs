//! Eight vertices at a time, with AVX2 and FMA or with AVX alone: the same code, but for the few operations of [`fused`], [`less`] and
//! [`codes`].
//!
//! No loop ends on a partial batch: the last batch starts eight vertices before the end and writes some vertices again, with the same
//! bytes.
use super::{ANY, Axes, Bind, Bounds, SAME, STILL, SWAP_XY, SWAP_YZ, Streams, TIE, TIE_UNIT, UNIT_START, Vertex};
use std::arch::x86_64::*;

/// # Safety
/// AVX2 and FMA. `s.n >= 1` elements behind each pointer of `s`, room for `s.n` vertices behind `out`.
#[target_feature(enable = "avx2,fma")]
pub(super) unsafe fn with_avx2(s: &Streams, bind: Option<&Bind>, out: *mut Vertex) -> Bounds {
    // SAFETY: the caller's promises.
    unsafe { fill::<true>(s, bind, out) }
}

/// # Safety
/// As [`with_avx2`], with AVX only.
#[target_feature(enable = "avx")]
pub(super) unsafe fn with_avx(s: &Streams, bind: Option<&Bind>, out: *mut Vertex) -> Bounds {
    // SAFETY: the caller's promises.
    unsafe { fill::<false>(s, bind, out) }
}

/// `NEW` (AVX2 and FMA) is the entry's.
///
/// # Safety
/// As the two entries, the only callers: everything below must be inlined in them to be compiled for their processor.
#[inline(always)]
unsafe fn fill<const NEW: bool>(s: &Streams, bind: Option<&Bind>, out: *mut Vertex) -> Bounds {
    // SAFETY: the caller's promises; the length and the axes are the ones each function asks for.
    unsafe {
        let (axes, out) = (bind.map(|b| b.axes), out.cast::<f32>());
        let bind = bind.unwrap_or(&NOWHERE);
        if s.n > 8 {
            match axes {
                None => match still::<NEW, true>(s, out) {
                    Some(bounds) => bounds,
                    None => again::<NEW>(s, out),
                },
                Some(Axes::Same) => moved::<NEW, SAME>(s, bind, out),
                Some(Axes::SwapYz) => moved::<NEW, SWAP_YZ>(s, bind, out),
                Some(Axes::SwapXy) => moved::<NEW, SWAP_XY>(s, bind, out),
                Some(Axes::Any) => moved::<NEW, ANY>(s, bind, out),
            }
        } else {
            match axes {
                None => small::<NEW, STILL>(s, bind, out),
                Some(Axes::Same) => small::<NEW, SAME>(s, bind, out),
                Some(Axes::SwapYz) => small::<NEW, SWAP_YZ>(s, bind, out),
                Some(Axes::SwapXy) => small::<NEW, SWAP_XY>(s, bind, out),
                Some(Axes::Any) => small::<NEW, ANY>(s, bind, out),
            }
        }
    }
}

/// `a * b + c`, with one rounding or two: never where the plain loop's bits are needed.
#[inline(always)]
unsafe fn fused<const NEW: bool>(a: __m256, b: __m256, c: __m256) -> __m256 {
    // SAFETY: only register instructions of the features the entries enable.
    unsafe {
        if NEW {
            _mm256_fmadd_ps(a, b, c)
        } else {
            _mm256_add_ps(_mm256_mul_ps(a, b), c)
        }
    }
}

/// `c - a * b`.
#[inline(always)]
unsafe fn less<const NEW: bool>(a: __m256, b: __m256, c: __m256) -> __m256 {
    // SAFETY: as above.
    unsafe {
        if NEW {
            _mm256_fnmadd_ps(a, b, c)
        } else {
            _mm256_sub_ps(c, _mm256_mul_ps(a, b))
        }
    }
}

/// Stands for no bind shape, and is never read.
static NOWHERE: Bind = Bind {
    matrix: glam::Mat4::ZERO,
    normal: glam::Mat3::ZERO,
    axes: Axes::Any,
    scale: [0.0; 3],
    shift: [0.0; 3],
    normal_scale: [0.0; 3],
};

/// A bind shape in registers.
struct Motion {
    scale: [__m256; 3],
    shift: [__m256; 3],
    normal_scale: [__m256; 3],
    matrix: [[__m256; 3]; 3],
    normal: [[__m256; 3]; 3],
}

#[inline(always)]
unsafe fn all(v: [f32; 3]) -> [__m256; 3] {
    // SAFETY: only register instructions of the features the callers enable.
    unsafe { [_mm256_set1_ps(v[0]), _mm256_set1_ps(v[1]), _mm256_set1_ps(v[2])] }
}

/// One output component of a whole matrix, with the plain loop's operations in its order.
#[inline(always)]
unsafe fn row(m: &[[__m256; 3]; 3], v: [__m256; 3], k: usize) -> __m256 {
    // SAFETY: as above.
    unsafe {
        let xy = _mm256_add_ps(_mm256_mul_ps(m[0][k], v[0]), _mm256_mul_ps(m[1][k], v[1]));
        _mm256_add_ps(xy, _mm256_mul_ps(m[2][k], v[2]))
    }
}

impl Motion {
    #[inline(always)]
    unsafe fn new(b: &Bind) -> Self {
        // SAFETY: only register instructions of the features the callers enable.
        unsafe {
            let m = &b.matrix;
            Self {
                scale: all(b.scale),
                shift: all(b.shift),
                normal_scale: all(b.normal_scale),
                matrix: [
                    all(m.x_axis.truncate().to_array()),
                    all(m.y_axis.truncate().to_array()),
                    all(m.z_axis.truncate().to_array()),
                ],
                normal: [
                    all(b.normal.x_axis.to_array()),
                    all(b.normal.y_axis.to_array()),
                    all(b.normal.z_axis.to_array()),
                ],
            }
        }
    }

    #[inline(always)]
    unsafe fn positions<const AXES: u8>(&self, q: [__m256; 3]) -> [__m256; 3] {
        // SAFETY: only register instructions of the features the callers enable.
        unsafe {
            let q = match AXES {
                STILL => return q,
                ANY => [row(&self.matrix, q, 0), row(&self.matrix, q, 1), row(&self.matrix, q, 2)],
                _ => {
                    let q = swap::<AXES>(q);
                    [
                        _mm256_mul_ps(q[0], self.scale[0]),
                        _mm256_mul_ps(q[1], self.scale[1]),
                        _mm256_mul_ps(q[2], self.scale[2]),
                    ]
                }
            };
            [
                _mm256_add_ps(q[0], self.shift[0]),
                _mm256_add_ps(q[1], self.shift[1]),
                _mm256_add_ps(q[2], self.shift[2]),
            ]
        }
    }

    #[inline(always)]
    unsafe fn normals<const AXES: u8>(&self, m: [__m256; 3]) -> [__m256; 3] {
        // SAFETY: as above.
        unsafe {
            match AXES {
                STILL => m,
                ANY => [row(&self.normal, m, 0), row(&self.normal, m, 1), row(&self.normal, m, 2)],
                _ => {
                    let (m, k) = (swap::<AXES>(m), &self.normal_scale);
                    [_mm256_mul_ps(m[0], k[0]), _mm256_mul_ps(m[1], k[1]), _mm256_mul_ps(m[2], k[2])]
                }
            }
        }
    }
}

/// Four vertices in each half of the registers, `x y z c`, from their components: vertices 0 1 2 3 and 4 5 6 7.
#[inline(always)]
unsafe fn rows(q: [__m256; 3], c: __m256i) -> [__m256; 4] {
    // SAFETY: only register instructions of the features the callers enable.
    unsafe {
        let c = _mm256_castsi256_ps(c);
        let (xy0, xy2) = (
            _mm256_castps_pd(_mm256_unpacklo_ps(q[0], q[1])),
            _mm256_castps_pd(_mm256_unpackhi_ps(q[0], q[1])),
        );
        let (zc0, zc2) = (
            _mm256_castps_pd(_mm256_unpacklo_ps(q[2], c)),
            _mm256_castps_pd(_mm256_unpackhi_ps(q[2], c)),
        );
        [
            _mm256_castpd_ps(_mm256_unpacklo_pd(xy0, zc0)),
            _mm256_castpd_ps(_mm256_unpackhi_pd(xy0, zc0)),
            _mm256_castpd_ps(_mm256_unpacklo_pd(xy2, zc2)),
            _mm256_castpd_ps(_mm256_unpackhi_pd(xy2, zc2)),
        ]
    }
}

/// Floats from `p` on in the low half, from `more` floats further in the high one.
#[inline(always)]
unsafe fn two(p: *const f32, more: usize) -> __m256 {
    // SAFETY: the caller has four floats at both places.
    unsafe { _mm256_insertf128_ps::<1>(_mm256_castps128_ps256(_mm_loadu_ps(p)), _mm_loadu_ps(p.add(more))) }
}

/// The components of the first four and of the last four of `n` packed triples; of three, the last one twice, for `n = 3`.
#[inline(always)]
unsafe fn triples(p: *const f32, n: usize) -> [__m256; 3] {
    // SAFETY: the caller has `3 * n` floats: 12 from the first one on and 12 up to the last one, or 9, read up to the last one too.
    unsafe {
        // x0 y0 z0 x1, y1 z1 x2 y2, z2 x3 y3 z3
        let [a, b, c] = if n == 3 {
            [two(p, 0), two(p.add(4), 0), _mm256_permute_ps::<0b11_10_01_11>(two(p.add(5), 0))]
        } else {
            let more = 3 * (n - 4);
            [two(p, more), two(p.add(4), more), two(p.add(8), more)]
        };
        let t = _mm256_shuffle_ps::<0b10_01_11_10>(b, c); // x2 y2 x3 y3
        let u = _mm256_shuffle_ps::<0b01_00_10_01>(a, b); // y0 z0 y1 z1
        [
            _mm256_shuffle_ps::<0b10_00_11_00>(a, t),
            _mm256_shuffle_ps::<0b11_01_10_00>(u, t),
            _mm256_shuffle_ps::<0b11_00_11_01>(u, c),
        ]
    }
}

/// The least (or the greatest) of four rows, by column.
#[inline(always)]
unsafe fn column<const MIN: bool>(v: [__m256; 4]) -> [f32; 3] {
    // SAFETY: only register instructions of the features the callers enable, and a store to a local.
    unsafe {
        let v = if MIN {
            let v = _mm256_min_ps(_mm256_min_ps(v[0], v[1]), _mm256_min_ps(v[2], v[3]));
            _mm_min_ps(_mm256_castps256_ps128(v), _mm256_extractf128_ps::<1>(v))
        } else {
            let v = _mm256_max_ps(_mm256_max_ps(v[0], v[1]), _mm256_max_ps(v[2], v[3]));
            _mm_max_ps(_mm256_castps256_ps128(v), _mm256_extractf128_ps::<1>(v))
        };
        let mut out = [0.0; 4];
        _mm_storeu_ps(out.as_mut_ptr(), v);
        [out[0], out[1], out[2]]
    }
}

/// Three to eight vertices in one batch: the first four in the low halves of the registers, the last four in the high ones, whatever they
/// share. Three vertices repeat the last one; one or two go through a copy of three.
///
/// # Safety
/// As [`fill`], with `s.n <= 8`; `AXES` is `bind.axes`, or `STILL`.
#[inline(always)]
unsafe fn small<const NEW: bool, const AXES: u8>(s: &Streams, bind: &Bind, out: *mut f32) -> Bounds {
    // SAFETY: from four vertices on, four are read and written from the first one and from the fourth before the end; with three, the loads
    // cover floats 0 to 8 of the triples and 0 to 5 of the uvs, and three vertices are written.
    unsafe {
        let (mut p, mut m, mut w, mut few) = ([[0.0f32; 3]; 3], [[0.0f32; 3]; 3], [[0.0f32; 2]; 3], [[0.0f32; 6]; 3]);
        let (mut s, mut to) = (*s, out);
        let count = s.n;
        if count < 3 {
            for k in 0..3 {
                let i = k.min(count - 1);
                p[k] = s.positions.cast::<[f32; 3]>().add(i).read();
                m[k] = s.normals.cast::<[f32; 3]>().add(i).read();
                w[k] = s.uvs.cast::<[f32; 2]>().add(i).read();
            }
            s = Streams {
                n: 3,
                positions: p.as_ptr().cast(),
                normals: m.as_ptr().cast(),
                uvs: w.as_ptr().cast(),
            };
            to = few.as_mut_ptr().cast();
        }
        let n = s.n;
        let end = n.wrapping_sub(4);
        let motion = Motion::new(bind);
        let (q, m) = (
            motion.positions::<AXES>(triples(s.positions, n)),
            motion.normals::<AXES>(triples(s.normals, n)),
        );
        // one batch: nothing to gain from the shortcut for lengths near 1, which wants a check of its own
        let c = codes::<NEW, false>(lengths::<NEW, false>(m, &mut _mm256_setzero_ps()));
        let v = rows(q, c);
        for (k, v) in rows(q, c).into_iter().enumerate() {
            let (o, w) = (to.add(6 * k), s.uvs.add(2 * k));
            if n > 3 {
                _mm_storeu_ps(o.add(6 * end), _mm256_extractf128_ps::<1>(v));
                o.add(6 * end + 4)
                    .cast::<u64>()
                    .write_unaligned(w.add(2 * end).cast::<u64>().read_unaligned());
            } else if k == 3 {
                break;
            }
            _mm_storeu_ps(o, _mm256_castps256_ps128(v));
            o.add(4).cast::<u64>().write_unaligned(w.cast::<u64>().read_unaligned());
        }
        if count < 3 {
            std::ptr::copy_nonoverlapping(few.as_ptr().cast(), out, 6 * count);
        }
        let sum = _mm256_add_ps(_mm256_add_ps(q[0], q[1]), q[2]);
        Bounds {
            min: column::<true>(v),
            max: column::<false>(v),
            finite: all_finite(sum),
        }
    }
}

#[inline(always)]
unsafe fn near_one(seen: __m256) -> bool {
    // SAFETY: only register instructions of the features the callers enable.
    unsafe { _mm256_testc_si256(_mm256_set1_epi32(UNIT_START | 0xfff), _mm256_castps_si256(seen)) == 1 }
}

/// Vertex of each lane after [`split`]; also the lane of each vertex.
const ORDER: [usize; 8] = [0, 3, 6, 1, 4, 7, 2, 5];

/// Eight packed triples as x, y and z, in the lanes' [`ORDER`]: the same blends of loads that start one float further for each component,
/// so that no lane has to move. Reads two floats past the triples unless `LAST`.
#[inline(always)]
unsafe fn split<const LAST: bool>(p: *const f32) -> [__m256; 3] {
    // SAFETY: the caller has 26 floats behind `p`, or 24 when `LAST`.
    unsafe { [split_one::<LAST>(p, 0), split_one::<LAST>(p, 1), split_one::<LAST>(p, 2)] }
}

/// Component `k` of [`split`].
#[inline(always)]
unsafe fn split_one<const LAST: bool>(p: *const f32, k: usize) -> __m256 {
    // SAFETY: as in `split`; the masked load reads its lanes 2 and 5 only, the ones that are wanted.
    unsafe {
        let v = _mm256_blend_ps::<0b1001_0010>(_mm256_loadu_ps(p.add(k)), _mm256_loadu_ps(p.add(8 + k)));
        let end = if LAST {
            _mm256_maskload_ps(p.wrapping_add(16 + k), _mm256_setr_epi32(0, 0, -1, 0, 0, -1, 0, 0))
        } else {
            _mm256_loadu_ps(p.add(16 + k))
        };
        _mm256_blend_ps::<0b0010_0100>(v, end)
    }
}

/// Normals on their way to codes: the components, and the factor that gives them their length.
#[derive(Clone, Copy)]
struct Lengths {
    m: [__m256; 3],
    y: __m256,
}

/// With `UNIT`, lengths are taken to be within 2^-11 of 1, and `seen` tells whether they were.
#[inline(always)]
unsafe fn lengths<const NEW: bool, const UNIT: bool>(m: [__m256; 3], seen: &mut __m256) -> Lengths {
    // SAFETY: only register instructions of the features the callers enable.
    unsafe {
        if UNIT {
            // l + 1 + 2^-11 lies in [2, 2 + 2^-10) exactly when l is near enough to 1: then its bits are 0x40000000 to 0x40000fff, and no
            // other value of the sum (always above 1, or NaN) has all its bits among those.
            let l = fused::<NEW>(m[0], m[0], _mm256_set1_ps(1.0 + 1.0 / 2048.0));
            let l = fused::<NEW>(m[2], m[2], fused::<NEW>(m[1], m[1], l));
            *seen = _mm256_or_ps(*seen, l);
            // 1 / sqrt(1 + d) = 1 - d / 2 + 3 / 8 d d, times 127 * 65536.
            return Lengths {
                m,
                y: less::<NEW>(l, _mm256_set1_ps(4161536.0), _mm256_set1_ps(16648176.0)),
            };
        }
        let l = fused::<NEW>(m[2], m[2], fused::<NEW>(m[1], m[1], _mm256_mul_ps(m[0], m[0])));
        // One Newton step: y (3 - l y y) / 2, always a little short; the factor is half of 127 * 65536, raised by half of the worst
        // shortfall.
        let e = _mm256_rsqrt_ps(l);
        let step = less::<NEW>(_mm256_mul_ps(l, e), e, _mm256_set1_ps(3.0));
        Lengths {
            m,
            y: _mm256_mul_ps(step, _mm256_mul_ps(e, _mm256_set1_ps(4161536.5))),
        }
    }
}

/// The codes of eight normals, one per 32-bit lane.
#[inline(always)]
unsafe fn codes<const NEW: bool, const UNIT: bool>(Lengths { m, y }: Lengths) -> __m256i {
    // SAFETY: only register instructions of the features the callers enable.
    unsafe {
        // The code is in bits 16 to 23 once half a code is added; bits 0 to 15 tell how far the next tie is.
        let tie = if UNIT { TIE_UNIT } else { TIE };
        let half = _mm256_set1_ps((32768 + tie) as f32);
        let t = [
            _mm256_cvtps_epi32(fused::<NEW>(m[0], y, half)),
            _mm256_cvtps_epi32(fused::<NEW>(m[1], y, half)),
            _mm256_cvtps_epi32(fused::<NEW>(m[2], y, half)),
        ];
        // A zero, infinite or NaN length gives infinities and NaNs, which convert to 0x80000000: near a tie as well. The saturated
        // difference has its top bit set only for a fraction below twice the bound: bit 1 of the four of each lane, the others mean
        // nothing.
        if NEW {
            let least = _mm256_min_epu16(_mm256_min_epu16(t[0], t[1]), t[2]);
            if _mm256_movemask_epi8(_mm256_subs_epu16(_mm256_set1_epi32(0x7fff + 2 * tie), least)) & 0x2222_2222 != 0 {
                return exact(m[0], m[1], m[2]);
            }
            let xy = _mm256_blend_epi16::<0b10101010>(_mm256_srli_epi32::<16>(t[0]), t[1]);
            let packed = _mm256_packs_epi16(xy, _mm256_srli_epi32::<16>(t[2]));
            return _mm256_shuffle_epi8(packed, _mm256_set_epi64x(BYTES[1], BYTES[0], BYTES[1], BYTES[0]));
        }
        let l = [
            _mm256_castsi256_si128(t[0]),
            _mm256_castsi256_si128(t[1]),
            _mm256_castsi256_si128(t[2]),
        ];
        let h = [
            _mm256_extractf128_si256::<1>(t[0]),
            _mm256_extractf128_si256::<1>(t[1]),
            _mm256_extractf128_si256::<1>(t[2]),
        ];
        let near = _mm_subs_epu16(
            _mm_set1_epi16((0x7fff + 2 * tie) as i16),
            _mm_blend_epi16::<0b10101010>(least_of(l), _mm_slli_epi32::<16>(least_of(h))),
        );
        if _mm_movemask_epi8(near) & 0xaaaa != 0 {
            return exact(m[0], m[1], m[2]);
        }
        _mm256_insertf128_si256::<1>(_mm256_castsi128_si256(codes_of(l)), codes_of(h))
    }
}

/// `x z x z…` in pairs of bytes to `x y z 0`.
const BYTES: [i64; 2] = [0x0b0a_0302_0908_0100, 0x0f0e_0706_0d0c_0504];

#[inline(always)]
unsafe fn least_of(t: [__m128i; 3]) -> __m128i {
    // SAFETY: only register instructions of the features the callers enable.
    unsafe { _mm_min_epu16(_mm_min_epu16(t[0], t[1]), t[2]) }
}

#[inline(always)]
unsafe fn codes_of(t: [__m128i; 3]) -> __m128i {
    // SAFETY: as above.
    unsafe {
        let xy = _mm_blend_epi16::<0b10101010>(_mm_srli_epi32::<16>(t[0]), t[1]);
        _mm_shuffle_epi8(_mm_packs_epi16(xy, _mm_srli_epi32::<16>(t[2])), _mm_set_epi64x(BYTES[1], BYTES[0]))
    }
}

/// [`codes`] by the plain formula, division and all.
#[cold]
#[inline(never)]
#[target_feature(enable = "avx")]
fn exact(x: __m256, y: __m256, z: __m256) -> __m256i {
    let m = [x, y, z];
    let l = _mm256_add_ps(
        _mm256_add_ps(_mm256_mul_ps(m[0], m[0]), _mm256_mul_ps(m[1], m[1])),
        _mm256_mul_ps(m[2], m[2]),
    );
    let inverse = _mm256_div_ps(_mm256_set1_ps(1.0), _mm256_sqrt_ps(l));
    let good = _mm256_and_ps(
        _mm256_cmp_ps::<_CMP_GT_OQ>(inverse, _mm256_setzero_ps()),
        _mm256_cmp_ps::<_CMP_LT_OQ>(inverse, _mm256_set1_ps(f32::INFINITY)),
    );
    let mut all = _mm256_setzero_ps();
    for (k, c) in m.into_iter().enumerate() {
        let instead = _mm256_set1_ps(if k == 2 { 1.0 } else { 0.0 });
        let c = _mm256_blendv_ps(instead, _mm256_mul_ps(c, inverse), good);
        let c = _mm256_max_ps(_mm256_min_ps(c, _mm256_set1_ps(1.0)), _mm256_set1_ps(-1.0));
        let twice = _mm256_cvttps_epi32(_mm256_mul_ps(c, _mm256_set1_ps(254.0)));
        let four = |twice: __m128i| {
            // plus one when not negative
            let up = _mm_add_epi32(_mm_set1_epi32(1), _mm_srai_epi32::<31>(twice));
            let code = _mm_and_si128(_mm_srai_epi32::<1>(_mm_add_epi32(twice, up)), _mm_set1_epi32(0xff));
            _mm_sll_epi32(code, _mm_cvtsi32_si128(8 * k as i32))
        };
        let c = _mm256_insertf128_si256::<1>(
            _mm256_castsi128_si256(four(_mm256_castsi256_si128(twice))),
            four(_mm256_extractf128_si256::<1>(twice)),
        );
        all = _mm256_or_ps(all, _mm256_castsi256_ps(c));
    }
    _mm256_castps_si256(all)
}

#[inline(always)]
unsafe fn all_finite(sum: __m256) -> bool {
    // SAFETY: only register instructions of the features the callers enable.
    unsafe { _mm256_movemask_ps(_mm256_cmp_ps::<_CMP_EQ_OQ>(_mm256_sub_ps(sum, sum), _mm256_setzero_ps())) == 0xff }
}

/// Without a bind shape, a face where a normal's length is not near 1.
///
/// # Safety
/// As [`fill`], with `s.n > 8`.
#[inline(always)]
unsafe fn again<const NEW: bool>(s: &Streams, out: *mut f32) -> Bounds {
    // SAFETY: the caller's promises.
    unsafe { still::<NEW, false>(s, out) }.unwrap_or(Bounds::NONE)
}

/// Without a bind shape; nothing when `UNIT` and a length is not near 1. The vector units have enough to do with the normals: positions and
/// uvs go through plain loads and stores, the codes taking the place of each position's fourth float. The lengths of a batch are computed
/// during the batch before: two short chains of dependent operations instead of a long one, which the processor cannot overlap with enough
/// of its neighbours.
///
/// # Safety
/// As [`fill`], with `s.n > 8`.
#[inline(always)]
unsafe fn still<const NEW: bool, const UNIT: bool>(s: &Streams, out: *mut f32) -> Option<Bounds> {
    // SAFETY: every batch starts at or before `last`, and touches eight elements of each stream and eight vertices; all but the last one
    // may read one element more, which exists.
    unsafe {
        let last = s.n - 8;
        let mut b = Still {
            min: [_mm256_set1_ps(f32::INFINITY); 3],
            max: [_mm256_set1_ps(f32::NEG_INFINITY); 3],
            sum: _mm256_setzero_ps(),
            seen: _mm256_castsi256_ps(_mm256_set1_epi32(UNIT_START)),
        };
        let mut next = lengths::<NEW, UNIT>(split::<false>(s.normals), &mut b.seen);
        let mut i = 0;
        while i + 8 < last {
            let c = codes::<NEW, UNIT>(next);
            next = lengths::<NEW, UNIT>(split::<false>(s.normals.add(3 * i + 24)), &mut b.seen);
            b.batch::<NEW, false>(s, i, c, out);
            i += 8;
        }
        let c = codes::<NEW, UNIT>(next);
        next = lengths::<NEW, UNIT>(split::<true>(s.normals.add(3 * last)), &mut b.seen);
        b.batch::<NEW, false>(s, i, c, out);
        b.batch::<NEW, true>(s, last, codes::<NEW, UNIT>(next), out);
        if UNIT && !near_one(b.seen) {
            return None;
        }
        Some(Bounds {
            min: gather::<true>(b.min),
            max: gather::<false>(b.max),
            finite: all_finite(b.sum),
        })
    }
}

#[inline(always)]
fn swap<const AXES: u8>(v: [__m256; 3]) -> [__m256; 3] {
    match AXES {
        SWAP_YZ => [v[0], v[2], v[1]],
        SWAP_XY => [v[1], v[0], v[2]],
        _ => v,
    }
}

/// Asks for the lines that will be written 96 vertices later. The stores of a face that does not fit the first cache wait for their lines
/// one after the other, and the processor fetches ahead for loads only: a quarter of such a face's time. The inputs need no such help.
#[inline(always)]
unsafe fn ahead(o: *const f32) {
    for line in 0..3 {
        // SAFETY: a prefetch may be given any address.
        unsafe { _mm_prefetch::<_MM_HINT_T0>(o.wrapping_add(6 * 96 + 16 * line).cast()) };
    }
}

struct Still {
    min: [__m256; 3],
    max: [__m256; 3],
    sum: __m256,
    seen: __m256,
}

impl Still {
    #[inline(always)]
    unsafe fn batch<const NEW: bool, const LAST: bool>(&mut self, s: &Streams, at: usize, c: __m256i, out: *mut f32) {
        // SAFETY: the caller's: eight elements from `at` on, nine unless `LAST`.
        unsafe {
            let (p, w, o) = (s.positions.add(3 * at), s.uvs.add(2 * at), out.add(6 * at));
            if !LAST {
                ahead(o);
            }
            self.meet::<NEW>([_mm256_loadu_ps(p), _mm256_loadu_ps(p.add(8)), _mm256_loadu_ps(p.add(16))]);
            scatter::<LAST>(p, w, c, o);
        }
    }

    /// Eight packed positions join the box.
    #[inline(always)]
    unsafe fn meet<const NEW: bool>(&mut self, q: [__m256; 3]) {
        // SAFETY: only register instructions of the features the callers enable.
        unsafe {
            for k in 0..3 {
                // the operands' order is the plain loop's: the running value first
                self.min[k] = _mm256_min_ps(self.min[k], q[k]);
                self.max[k] = _mm256_max_ps(self.max[k], q[k]);
            }
            self.sum = _mm256_add_ps(_mm256_add_ps(self.sum, q[0]), _mm256_add_ps(q[1], q[2]));
        }
    }
}

/// Eight packed positions, their uvs and their codes as eight vertices. Reads one float past the positions unless `LAST`.
#[inline(always)]
unsafe fn scatter<const LAST: bool>(p: *const f32, w: *const f32, c: __m256i, o: *mut f32) {
    // SAFETY: the caller has 25 floats behind `p` (24 when `LAST`), 16 behind `w` and room for 48 behind `o`.
    unsafe {
        let c = _mm256_castsi256_ps(c);
        let (l, h) = (_mm256_castps256_ps128(c), _mm256_extractf128_ps::<1>(c));
        // the fourth lane of each is the codes of vertex 0, 1, 2…: see ORDER
        let fourth = [
            _mm_permute_ps::<0b00_00_00_00>(l),
            l,
            _mm_permute_ps::<0b10_10_10_10>(h),
            _mm_permute_ps::<0b01_01_01_01>(l),
            _mm_permute_ps::<0b00_00_00_00>(h),
            h,
            _mm_permute_ps::<0b10_10_10_10>(l),
            _mm_permute_ps::<0b01_01_01_01>(h),
        ];
        for (v, c) in fourth.into_iter().enumerate() {
            let o = o.add(6 * v);
            let xyz = if LAST && v == 7 {
                let zero = _mm_loadu_ps(p.add(20));
                _mm_permute_ps::<0b00_11_10_01>(zero)
            } else {
                _mm_loadu_ps(p.add(3 * v))
            };
            _mm_storeu_ps(o, _mm_blend_ps::<0b1000>(xyz, c));
            o.add(4).cast::<f64>().write_unaligned(w.add(2 * v).cast::<f64>().read_unaligned());
        }
    }
}

#[inline(always)]
unsafe fn both<const MIN: bool>(a: __m128, b: __m128) -> __m128 {
    // SAFETY: only register instructions of the features the callers enable.
    unsafe { if MIN { _mm_min_ps(a, b) } else { _mm_max_ps(a, b) } }
}

/// The three bounds held in 24 lanes in the order of packed triples.
#[inline(always)]
unsafe fn gather<const MIN: bool>(v: [__m256; 3]) -> [f32; 3] {
    // SAFETY: only register instructions of the features the callers enable, and a store to a local.
    unsafe {
        let a = both::<MIN>(_mm256_castps256_ps128(v[0]), _mm256_extractf128_ps::<1>(v[1])); // x y z x
        let b = both::<MIN>(_mm256_extractf128_ps::<1>(v[0]), _mm256_castps256_ps128(v[2])); // y z x y
        let c = both::<MIN>(_mm256_castps256_ps128(v[1]), _mm256_extractf128_ps::<1>(v[2])); // z x y z
        let d = both::<MIN>(
            a,
            both::<MIN>(_mm_shuffle_ps::<0b00_01_00_10>(b, b), _mm_shuffle_ps::<0b00_00_10_01>(c, c)),
        );
        // the fourth lanes: x, y, z
        let e = _mm_shuffle_ps::<0b11_11_11_11>(a, b); // x x y y
        let e = _mm_shuffle_ps::<0b11_11_10_00>(e, c); // x y z z
        let mut out = [0.0; 4];
        _mm_storeu_ps(out.as_mut_ptr(), both::<MIN>(d, e));
        [out[0], out[1], out[2]]
    }
}

#[inline(always)]
unsafe fn lowest<const MIN: bool>(v: __m256) -> f32 {
    // SAFETY: only register instructions of the features the callers enable.
    unsafe {
        let v = both::<MIN>(_mm256_castps256_ps128(v), _mm256_extractf128_ps::<1>(v));
        let v = both::<MIN>(v, _mm_movehl_ps(v, v));
        _mm_cvtss_f32(both::<MIN>(v, _mm_movehdup_ps(v)))
    }
}

/// With a bind shape. The positions are taken apart, as the whole matrix needs, and put back with the codes as fourth component.
///
/// # Safety
/// As [`fill`], with `s.n > 8`; `AXES` is `bind.axes`.
#[inline(always)]
unsafe fn moved<const NEW: bool, const AXES: u8>(s: &Streams, bind: &Bind, out: *mut f32) -> Bounds {
    // SAFETY: every batch starts at or before `n - 8`, and touches eight elements of each stream and eight vertices.
    unsafe {
        let n = s.n;
        let motion = Motion::new(bind);
        let mut min = [_mm256_set1_ps(f32::INFINITY); 3];
        let mut max = [_mm256_set1_ps(f32::NEG_INFINITY); 3];
        let mut sum = _mm256_setzero_ps();
        let mut unused = _mm256_setzero_ps();
        let mut next = lengths::<NEW, false>(motion.normals::<AXES>(split::<false>(s.normals)), &mut unused);
        let mut at = 0;
        loop {
            // the lengths of a batch come from the turn before, as in `still`
            let c = codes::<NEW, false>(next);
            let last = at == n - 8;
            let then = (at + 8).min(n - 8);
            if then != n - 8 {
                next = lengths::<NEW, false>(motion.normals::<AXES>(split::<false>(s.normals.add(3 * then))), &mut unused);
            } else if !last {
                next = lengths::<NEW, false>(motion.normals::<AXES>(split::<true>(s.normals.add(3 * then))), &mut unused);
            }
            let (p, w, o) = (s.positions.add(3 * at), s.uvs.add(2 * at), out.add(6 * at));
            ahead(o);
            let q = motion.positions::<AXES>(if last { split::<true>(p) } else { split::<false>(p) });
            for k in 0..3 {
                min[k] = _mm256_min_ps(min[k], q[k]);
                max[k] = _mm256_max_ps(max[k], q[k]);
            }
            sum = _mm256_add_ps(_mm256_add_ps(sum, q[0]), _mm256_add_ps(q[1], q[2]));
            for (k, v) in rows(q, c).into_iter().enumerate() {
                _mm_storeu_ps(o.add(6 * ORDER[k]), _mm256_castps256_ps128(v));
                _mm_storeu_ps(o.add(6 * ORDER[k + 4]), _mm256_extractf128_ps::<1>(v));
            }
            for v in 0..8 {
                o.add(6 * v + 4)
                    .cast::<f64>()
                    .write_unaligned(w.add(2 * v).cast::<f64>().read_unaligned());
            }
            if last {
                break;
            }
            at = then;
        }
        Bounds {
            min: [lowest::<true>(min[0]), lowest::<true>(min[1]), lowest::<true>(min[2])],
            max: [lowest::<false>(max[0]), lowest::<false>(max[1]), lowest::<false>(max[2])],
            finite: all_finite(sum),
        }
    }
}
