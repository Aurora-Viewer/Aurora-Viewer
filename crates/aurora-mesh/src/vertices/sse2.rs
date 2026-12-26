//! Four vertices at a time with SSE2, which every x86-64 processor has: for those without AVX, and small enough to serve faces of any size.
//!
//! No loop ends on a partial batch: the last batch starts four vertices before the end and writes some vertices again, with the same bytes.
use super::{ANY, Axes, Bind, Bounds, SAME, STILL, SWAP_XY, SWAP_YZ, Streams, TIE, TIE_UNIT, UNIT_START, Vertex};
use std::arch::x86_64::*;

type Three = [__m128; 3];

/// # Safety
/// `s.n >= 1` elements behind each pointer of `s`, room for `s.n` vertices behind `out`.
pub(super) unsafe fn fill(s: &Streams, bind: Option<&Bind>, out: *mut Vertex) -> Bounds {
    if s.n < 3 {
        // one or two vertices: a copy of three, the last one repeated
        let (mut p, mut m, mut w, mut three) = ([[0.0f32; 3]; 3], [[0.0f32; 3]; 3], [[0.0f32; 2]; 3], [[0.0f32; 6]; 3]);
        // SAFETY: `i` is below `n`; three vertices have room in `three`, and `n` of them behind `out`.
        unsafe {
            for k in 0..3 {
                let i = k.min(s.n - 1);
                p[k] = s.positions.cast::<[f32; 3]>().add(i).read();
                m[k] = s.normals.cast::<[f32; 3]>().add(i).read();
                w[k] = s.uvs.cast::<[f32; 2]>().add(i).read();
            }
            let copy = Streams {
                n: 3,
                positions: p.as_ptr().cast(),
                normals: m.as_ptr().cast(),
                uvs: w.as_ptr().cast(),
            };
            let bounds = fill(&copy, bind, three.as_mut_ptr().cast());
            std::ptr::copy_nonoverlapping(three.as_ptr(), out.cast(), s.n);
            return bounds;
        }
    }
    let out = out.cast::<f32>();
    // SAFETY: the caller's promises, and `s.n >= 3`; the axes are the ones each function asks for.
    unsafe {
        let Some(bind) = bind else {
            // normals of length 1 nearly always: a shortcut, and the general way when it does not hold
            let bounds = run::<STILL, true>(s, None, out);
            return match bounds {
                Some(bounds) => bounds,
                None => run::<STILL, false>(s, None, out).unwrap_or(Bounds::NONE),
            };
        };
        let bounds = match bind.axes {
            Axes::Same => run::<SAME, false>(s, Some(bind), out),
            Axes::SwapYz => run::<SWAP_YZ, false>(s, Some(bind), out),
            Axes::SwapXy => run::<SWAP_XY, false>(s, Some(bind), out),
            Axes::Any => run::<ANY, false>(s, Some(bind), out),
        };
        // never `None` without the shortcut; not finite would only mean a slower, sure way
        bounds.unwrap_or(Bounds::NONE)
    }
}

/// A bind shape in registers: by column, the scales alone on the diagonal of the exchanged axes.
struct Motion {
    scale: Three,
    shift: Three,
    normal_scale: Three,
    matrix: [Three; 3],
    normal: [Three; 3],
}

#[inline(always)]
fn all(v: [f32; 3]) -> Three {
    // SAFETY: SSE2 is part of x86-64.
    unsafe { [_mm_set1_ps(v[0]), _mm_set1_ps(v[1]), _mm_set1_ps(v[2])] }
}

#[inline(always)]
fn columns(x: glam::Vec3, y: glam::Vec3, z: glam::Vec3) -> [Three; 3] {
    [all(x.to_array()), all(y.to_array()), all(z.to_array())]
}

/// With the plain loop's operations in its order.
#[inline(always)]
fn whole(m: &[Three; 3], v: Three) -> Three {
    let row = |k: usize| {
        // SAFETY: SSE2 is part of x86-64.
        unsafe {
            _mm_add_ps(
                _mm_add_ps(_mm_mul_ps(m[0][k], v[0]), _mm_mul_ps(m[1][k], v[1])),
                _mm_mul_ps(m[2][k], v[2]),
            )
        }
    };
    [row(0), row(1), row(2)]
}

#[inline(always)]
fn swap<const AXES: u8>(v: Three) -> Three {
    match AXES {
        SWAP_YZ => [v[0], v[2], v[1]],
        SWAP_XY => [v[1], v[0], v[2]],
        _ => v,
    }
}

#[inline(always)]
fn each(a: Three, b: Three, f: impl Fn(__m128, __m128) -> __m128) -> Three {
    [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2])]
}

#[inline(always)]
fn times(a: Three, b: Three) -> Three {
    // SAFETY: SSE2 is part of x86-64.
    each(a, b, |a, b| unsafe { _mm_mul_ps(a, b) })
}

impl Motion {
    fn new(b: &Bind) -> Self {
        let m = &b.matrix;
        Self {
            scale: all(b.scale),
            shift: all(b.shift),
            normal_scale: all(b.normal_scale),
            matrix: columns(m.x_axis.truncate(), m.y_axis.truncate(), m.z_axis.truncate()),
            normal: columns(b.normal.x_axis, b.normal.y_axis, b.normal.z_axis),
        }
    }

    #[inline(always)]
    fn positions<const AXES: u8>(&self, q: Three) -> Three {
        let q = if AXES == ANY {
            whole(&self.matrix, q)
        } else {
            times(swap::<AXES>(q), self.scale)
        };
        // SAFETY: SSE2 is part of x86-64.
        each(q, self.shift, |a, b| unsafe { _mm_add_ps(a, b) })
    }

    #[inline(always)]
    fn normals<const AXES: u8>(&self, m: Three) -> Three {
        if AXES == ANY {
            whole(&self.normal, m)
        } else {
            times(swap::<AXES>(m), self.normal_scale)
        }
    }
}

/// Twelve floats from `p` on; or nine, the last triple twice, when `only` three are there.
#[inline(always)]
unsafe fn load(p: *const f32, only: bool) -> Three {
    // SAFETY: the caller has 12 floats behind `p`, or 9 with `only`.
    unsafe {
        if only {
            let v = _mm_loadu_ps(p.add(5));
            return [_mm_loadu_ps(p), _mm_loadu_ps(p.add(4)), _mm_shuffle_ps::<0b11_10_01_11>(v, v)];
        }
        [_mm_loadu_ps(p), _mm_loadu_ps(p.add(4)), _mm_loadu_ps(p.add(8))]
    }
}

/// `x0 y0 z0 x1`, `y1 z1 x2 y2`, `z2 x3 y3 z3` to components.
#[inline(always)]
fn split([a, b, c]: Three) -> Three {
    // SAFETY: SSE2 is part of x86-64.
    unsafe {
        let t = _mm_shuffle_ps::<0b10_01_11_10>(b, c); // x2 y2 x3 y3
        let u = _mm_shuffle_ps::<0b01_00_10_01>(a, b); // y0 z0 y1 z1
        [
            _mm_shuffle_ps::<0b10_00_11_00>(a, t),
            _mm_shuffle_ps::<0b11_01_10_00>(u, t),
            _mm_shuffle_ps::<0b11_00_11_01>(u, c),
        ]
    }
}

/// Runs over the face; nothing when `UNIT` (lengths taken to be within 2^-11 of 1) and one was not.
///
/// # Safety
/// As [`fill`], with `s.n >= 3`; `bind` is there unless `AXES` is `STILL`, and `AXES` is its own.
#[inline(always)]
unsafe fn run<const AXES: u8, const UNIT: bool>(s: &Streams, bind: Option<&Bind>, out: *mut f32) -> Option<Bounds> {
    // SAFETY: every batch starts at or before `n - 4` and touches four elements of each stream and four vertices, or three when there are
    // three.
    unsafe {
        let n = s.n;
        let only = n == 3;
        let motion = bind.map(Motion::new);
        let mut min = [_mm_set1_ps(f32::INFINITY); 3];
        let mut max = [_mm_set1_ps(f32::NEG_INFINITY); 3];
        let mut sum = _mm_setzero_ps();
        let mut seen = _mm_castsi128_ps(_mm_set1_epi32(UNIT_START));
        let mut at = 0;
        loop {
            let (p, w, o) = (s.positions.add(3 * at), s.uvs.add(2 * at), out.add(6 * at));
            // the lines written 96 vertices later: processors fetch ahead for loads only
            _mm_prefetch::<_MM_HINT_T0>(o.wrapping_add(6 * 96).cast_const().cast());
            _mm_prefetch::<_MM_HINT_T0>(o.wrapping_add(6 * 96 + 16).cast_const().cast());
            let mut q = load(p, only);
            let mut m = split(load(s.normals.add(3 * at), only));
            if let Some(motion) = &motion {
                m = motion.normals::<AXES>(m);
                q = motion.positions::<AXES>(split(q));
            }
            // the operands' order is the plain loop's: the running value first
            min = each(min, q, |a, b| _mm_min_ps(a, b));
            max = each(max, q, |a, b| _mm_max_ps(a, b));
            sum = _mm_add_ps(_mm_add_ps(sum, q[0]), _mm_add_ps(q[1], q[2]));
            let c = codes::<UNIT>(m, &mut seen);
            if AXES == STILL {
                // positions as they are, 16 bytes at a time, the fourth float replaced by the codes
                for (k, c) in [c, _mm_shuffle_epi32::<1>(c), _mm_shuffle_epi32::<2>(c), _mm_shuffle_epi32::<3>(c)]
                    .into_iter()
                    .enumerate()
                {
                    if k < 3 {
                        let v = if k == 2 && only {
                            _mm_loadu_ps(p.add(5))
                        } else {
                            _mm_loadu_ps(p.add(3 * k))
                        };
                        let v = if k == 2 && only { _mm_shuffle_ps::<0b11_11_10_01>(v, v) } else { v };
                        _mm_storeu_ps(o.add(6 * k), v);
                    } else if only {
                        break;
                    } else {
                        // the last float of the stream may be the last one: x3 y3 z3 from one float before
                        let v = _mm_loadu_ps(p.add(8));
                        _mm_storeu_ps(o.add(18), _mm_shuffle_ps::<0b11_11_10_01>(v, v));
                    }
                    o.add(6 * k + 3).cast::<i32>().write_unaligned(_mm_cvtsi128_si32(c));
                }
            } else {
                let c = _mm_castsi128_ps(c);
                let (xy0, xy2) = (_mm_unpacklo_ps(q[0], q[1]), _mm_unpackhi_ps(q[0], q[1]));
                let (zc0, zc2) = (_mm_unpacklo_ps(q[2], c), _mm_unpackhi_ps(q[2], c));
                _mm_storeu_ps(o, _mm_movelh_ps(xy0, zc0));
                _mm_storeu_ps(o.add(6), _mm_movehl_ps(zc0, xy0));
                _mm_storeu_ps(o.add(12), _mm_movelh_ps(xy2, zc2));
                if !only {
                    _mm_storeu_ps(o.add(18), _mm_movehl_ps(zc2, xy2));
                }
            }
            for k in 0..if only { 3 } else { 4 } {
                o.add(6 * k + 4)
                    .cast::<f64>()
                    .write_unaligned(w.add(2 * k).cast::<f64>().read_unaligned());
            }
            if at + 4 >= n {
                break;
            }
            at = (at + 4).min(n - 4);
        }
        if UNIT
            && _mm_movemask_epi8(_mm_cmpeq_epi32(
                _mm_andnot_si128(_mm_set1_epi32(0xfff), _mm_castps_si128(seen)),
                _mm_set1_epi32(UNIT_START),
            )) != 0xffff
        {
            return None;
        }
        let finite = _mm_movemask_ps(_mm_cmpeq_ps(_mm_sub_ps(sum, sum), _mm_setzero_ps())) == 0xf;
        let (mut low, mut high) = ([0.0f32; 12], [0.0f32; 12]);
        for k in 0..3 {
            _mm_storeu_ps(low.as_mut_ptr().add(4 * k), min[k]);
            _mm_storeu_ps(high.as_mut_ptr().add(4 * k), max[k]);
        }
        // packed triples without a bind shape, components with one
        let place = |c: usize, k: usize| if AXES == STILL { 3 * k + c } else { 4 * c + k };
        let least = |c: usize| {
            (0..4)
                .map(|k| low[place(c, k)])
                .fold(f32::INFINITY, |a, v| if a < v { a } else { v })
        };
        let most = |c: usize| {
            (0..4)
                .map(|k| high[place(c, k)])
                .fold(f32::NEG_INFINITY, |a, v| if a > v { a } else { v })
        };
        Some(Bounds {
            min: std::array::from_fn(least),
            max: std::array::from_fn(most),
            finite,
        })
    }
}

/// The codes of four normals, one per 32-bit lane.
#[inline(always)]
fn codes<const UNIT: bool>(m: Three, seen: &mut __m128) -> __m128i {
    // SAFETY: SSE2 is part of x86-64.
    unsafe {
        let square = |k: usize| _mm_mul_ps(m[k], m[k]);
        let (y, tie);
        if UNIT {
            // l + 1 + 2^-11 lies in [2, 2 + 2^-10) exactly when l is near enough to 1: then its bits are 0x40000000 to 0x40000fff, and no
            // other value of the sum (always above 1, or NaN) has all its bits among those.
            let l = _mm_add_ps(
                _mm_add_ps(_mm_add_ps(_mm_set1_ps(1.0 + 1.0 / 2048.0), square(0)), square(1)),
                square(2),
            );
            *seen = _mm_or_ps(*seen, l);
            // 1 / sqrt(1 + d) = 1 - d / 2 + 3 / 8 d d, times 127 * 65536
            y = _mm_sub_ps(_mm_set1_ps(16648176.0), _mm_mul_ps(l, _mm_set1_ps(4161536.0)));
            tie = TIE_UNIT;
        } else {
            let l = _mm_add_ps(_mm_add_ps(square(0), square(1)), square(2));
            // one Newton step, as the AVX kernels do it
            let e = _mm_rsqrt_ps(l);
            let step = _mm_sub_ps(_mm_set1_ps(3.0), _mm_mul_ps(_mm_mul_ps(l, e), e));
            y = _mm_mul_ps(step, _mm_mul_ps(e, _mm_set1_ps(4161536.5)));
            tie = TIE;
        }
        // The code is in bits 16 to 23 once half a code is added; bits 0 to 15 tell how far the next tie is.
        let half = _mm_set1_ps((32768 + tie) as f32);
        let t = [
            _mm_cvtps_epi32(_mm_add_ps(_mm_mul_ps(m[0], y), half)),
            _mm_cvtps_epi32(_mm_add_ps(_mm_mul_ps(m[1], y), half)),
            _mm_cvtps_epi32(_mm_add_ps(_mm_mul_ps(m[2], y), half)),
        ];
        // The saturated difference has its top bit set only for a fraction below twice the bound; what is not a number converts to
        // 0x80000000.
        let near = |t: __m128i| _mm_subs_epu16(_mm_set1_epi32(0x7fff + 2 * tie), t);
        if _mm_movemask_epi8(_mm_or_si128(_mm_or_si128(near(t[0]), near(t[1])), near(t[2]))) & 0x2222 != 0 {
            return exact(m);
        }
        let x = _mm_and_si128(_mm_srli_epi32::<16>(t[0]), _mm_set1_epi32(0xff));
        let y = _mm_and_si128(_mm_srli_epi32::<8>(t[1]), _mm_set1_epi32(0xff00));
        let z = _mm_and_si128(t[2], _mm_set1_epi32(0xff_0000));
        _mm_or_si128(_mm_or_si128(x, y), z)
    }
}

/// [`codes`] by the plain formula.
#[cold]
#[inline(never)]
fn exact(m: Three) -> __m128i {
    // SAFETY: SSE2 is part of x86-64, and nothing here touches memory.
    unsafe {
        let l = _mm_add_ps(_mm_add_ps(_mm_mul_ps(m[0], m[0]), _mm_mul_ps(m[1], m[1])), _mm_mul_ps(m[2], m[2]));
        let inverse = _mm_div_ps(_mm_set1_ps(1.0), _mm_sqrt_ps(l));
        let good = _mm_and_ps(
            _mm_cmpgt_ps(inverse, _mm_setzero_ps()),
            _mm_cmplt_ps(inverse, _mm_set1_ps(f32::INFINITY)),
        );
        let mut all = _mm_setzero_si128();
        for (k, c) in m.into_iter().enumerate() {
            let instead = _mm_set1_ps(if k == 2 { 1.0 } else { 0.0 });
            let c = _mm_or_ps(_mm_and_ps(good, _mm_mul_ps(c, inverse)), _mm_andnot_ps(good, instead));
            let c = _mm_max_ps(_mm_min_ps(c, _mm_set1_ps(1.0)), _mm_set1_ps(-1.0));
            let twice = _mm_cvttps_epi32(_mm_mul_ps(c, _mm_set1_ps(254.0)));
            // plus one when not negative
            let up = _mm_add_epi32(_mm_set1_epi32(1), _mm_srai_epi32::<31>(twice));
            let code = _mm_and_si128(_mm_srai_epi32::<1>(_mm_add_epi32(twice, up)), _mm_set1_epi32(0xff));
            all = _mm_or_si128(all, _mm_sll_epi32(code, _mm_cvtsi32_si128(8 * k as i32)));
        }
        all
    }
}
