//! Every processor: one short pass after the other over a block of vertices, in plain arrays, a shape that compilers turn into whatever
//! vectors the target has. Positions stay packed; normals get one array per component.
use super::{Axes, Bind, Bounds, Streams, TIE_UNIT, Vertex};
use std::mem::MaybeUninit;

/// Vertices to a block: enough for the passes to be worth starting, all of it in the first cache, little to prepare for a small face.
const BLOCK: usize = 32;
/// Floats of four packed positions.
const FOUR: usize = 12;
type Column = [f32; BLOCK];

/// The box by place in a group of four packed positions.
struct Lanes {
    min: [f32; FOUR],
    max: [f32; FOUR],
    /// Stays zero as long as every position is finite.
    sum: [f32; FOUR],
}

/// # Safety
/// `s.n >= 1` elements behind each pointer of `s`, room for `s.n` vertices behind `out`.
pub(super) unsafe fn fill(s: &Streams, bind: Option<&Bind>, out: *mut Vertex) -> Bounds {
    // SAFETY: the caller's promise; what is not written yet is not read.
    let (positions, normals, uvs, out) = unsafe {
        (
            std::slice::from_raw_parts(s.positions.cast::<[f32; 3]>(), s.n),
            std::slice::from_raw_parts(s.normals.cast::<[f32; 3]>(), s.n),
            std::slice::from_raw_parts(s.uvs.cast::<[f32; 2]>(), s.n),
            std::slice::from_raw_parts_mut(out.cast::<MaybeUninit<Vertex>>(), s.n),
        )
    };
    let mut lanes = Lanes {
        min: [f32::INFINITY; FOUR],
        max: [f32::NEG_INFINITY; FOUR],
        sum: [0.0; FOUR],
    };
    let mut q = [[0.0f32; 3]; BLOCK];
    let mut m = [[0.0f32; BLOCK]; 3];
    let mut codes = [0u32; BLOCK];
    for (((p, n), uv), out) in positions
        .chunks(BLOCK)
        .zip(normals.chunks(BLOCK))
        .zip(uvs.chunks(BLOCK))
        .zip(out.chunks_mut(BLOCK))
    {
        let count = p.len();
        columns(n, &mut m);
        let p = match bind {
            None => {
                if !unit_codes(&mut codes[..count], &m) {
                    plain_codes(&mut codes[..count], &m);
                }
                p
            }
            Some(bind) => {
                turn_normals(&mut m, count, bind);
                plain_codes(&mut codes[..count], &m);
                turn_positions(&mut q[..count], p, bind);
                &q[..count]
            }
        };
        bounds(&mut lanes, p);
        for (((o, p), uv), c) in out.iter_mut().zip(p).zip(uv).zip(&codes) {
            o.write(Vertex {
                pos: *p,
                normal: c.to_le_bytes().map(|b| b as i8),
                uv: *uv,
            });
        }
    }
    let least = |k: usize| {
        lanes
            .min
            .iter()
            .skip(k)
            .step_by(3)
            .fold(f32::INFINITY, |a, &c| if a < c { a } else { c })
    };
    let most = |k: usize| {
        lanes
            .max
            .iter()
            .skip(k)
            .step_by(3)
            .fold(f32::NEG_INFINITY, |a, &c| if a > c { a } else { c })
    };
    Bounds {
        min: std::array::from_fn(least),
        max: std::array::from_fn(most),
        finite: lanes.sum.iter().all(|&s| s == 0.0),
    }
}

fn columns(from: &[[f32; 3]], [x, y, z]: &mut [Column; 3]) {
    for (((v, x), y), z) in from.iter().zip(x).zip(y).zip(z) {
        (*x, *y, *z) = (v[0], v[1], v[2]);
    }
}

fn turn_normals(m: &mut [Column; 3], n: usize, bind: &Bind) {
    match bind.axes {
        Axes::Same => {}
        Axes::SwapYz => m.swap(1, 2),
        Axes::SwapXy => m.swap(0, 1),
        Axes::Any => {
            let ([x, y, z], r) = (m, &bind.normal);
            for ((x, y), z) in x[..n].iter_mut().zip(&mut y[..n]).zip(&mut z[..n]) {
                let row = |k: usize| (r.x_axis[k] * *x + r.y_axis[k] * *y) + r.z_axis[k] * *z;
                (*x, *y, *z) = (row(0), row(1), row(2));
            }
            return;
        }
    }
    for (m, r) in m.iter_mut().zip(bind.normal_scale) {
        m[..n].iter_mut().for_each(|m| *m *= r);
    }
}

/// With the plain loop's operations in its order.
fn turn_positions(q: &mut [[f32; 3]], p: &[[f32; 3]], bind: &Bind) {
    let (s, t) = (bind.scale, bind.shift);
    let place = |v: [f32; 3]| [v[0] * s[0] + t[0], v[1] * s[1] + t[1], v[2] * s[2] + t[2]];
    match bind.axes {
        Axes::Same => {
            let (s4, t4): ([f32; FOUR], [f32; FOUR]) = (std::array::from_fn(|k| s[k % 3]), std::array::from_fn(|k| t[k % 3]));
            let ((q, rest), (p, last)) = (q.as_flattened_mut().as_chunks_mut::<FOUR>(), p.as_flattened().as_chunks::<FOUR>());
            for (q, p) in q.iter_mut().zip(p) {
                *q = std::array::from_fn(|k| p[k] * s4[k] + t4[k]);
            }
            for (k, (q, p)) in rest.iter_mut().zip(last).enumerate() {
                *q = p * s4[k] + t4[k];
            }
        }
        Axes::SwapYz => q.iter_mut().zip(p).for_each(|(q, p)| *q = place([p[0], p[2], p[1]])),
        Axes::SwapXy => q.iter_mut().zip(p).for_each(|(q, p)| *q = place([p[1], p[0], p[2]])),
        Axes::Any => {
            let a = &bind.matrix;
            for (q, p) in q.iter_mut().zip(p) {
                let row = |k: usize| ((a.x_axis[k] * p[0] + a.y_axis[k] * p[1]) + a.z_axis[k] * p[2]) + t[k];
                *q = [row(0), row(1), row(2)];
            }
        }
    }
}

fn bounds(lanes: &mut Lanes, p: &[[f32; 3]]) {
    // by value: the compiler must see that nothing overlaps
    let (mut min, mut max, mut sum) = (lanes.min, lanes.max, lanes.sum);
    let mut meet = |c: [f32; FOUR]| {
        min = std::array::from_fn(|j| if min[j] < c[j] { min[j] } else { c[j] });
        max = std::array::from_fn(|j| if max[j] > c[j] { max[j] } else { c[j] });
        sum = std::array::from_fn(|j| sum[j] + c[j] * 0.0);
    };
    let (fours, rest) = p.as_chunks::<4>();
    for c in fours {
        meet(std::array::from_fn(|j| c.as_flattened()[j]));
    }
    if let Some(&last) = rest.last() {
        let c: [[f32; 3]; 4] = std::array::from_fn(|k| rest.get(k).copied().unwrap_or(last));
        meet(std::array::from_fn(|j| c.as_flattened()[j]));
    }
    *lanes = Lanes { min, max, sum };
}

/// The codes of normals whose length is within 2^-11 of 1, as nearly all are, without a root or a division. False, `codes` meaningless,
/// when one is not, or when a component is so near to a rounding tie that the shortcut could fall on the other side of it.
fn unit_codes(codes: &mut [u32], [x, y, z]: &[Column; 3]) -> bool {
    // 128 codes more, so that the conversion's truncation is a floor; and the conversion is one more error of one
    const TIE: i32 = TIE_UNIT + 1;
    const HALF: f32 = (128 * 65536 + 32768 + TIE) as f32;
    let mut doubt = 0u32;
    for (((c, x), y), z) in codes.iter_mut().zip(x).zip(y).zip(z) {
        let l = (x * x + y * y) + z * z;
        let near = l > 1.0 - 1.0 / 2048.0 && l < 1.0 + 1.0 / 2048.0;
        // 1 / sqrt(1 + d) = 1 - d / 2 + 3 / 8 d d, times 127 * 65536
        let f = 12484608.0 - 4161536.0 * l;
        let code = |v: f32| {
            let v = if near { v * f + HALF } else { 0.0 };
            // SAFETY: `v` is 0, or at most 1.001 * 127 * 65536 from `HALF`: |v| <= sqrt(l).
            unsafe { v.to_int_unchecked::<i32>() as u32 }
        };
        let (a, b, d) = (code(*x), code(*y), code(*z));
        let far = |t: u32| (t & 0xffff).wrapping_sub(2 * TIE as u32);
        doubt |= far(a) | far(b) | far(d);
        *c = ((a >> 16) | (b >> 16) << 8 | (d >> 16) << 16) ^ 0x0080_8080;
    }
    doubt >> 31 == 0
}

/// The codes by the plain formula, division and all.
fn plain_codes(codes: &mut [u32], [x, y, z]: &[Column; 3]) {
    for (((c, x), y), z) in codes.iter_mut().zip(x).zip(y).zip(z) {
        let i = 1.0 / ((x * x + y * y) + z * z).sqrt();
        // A length that is zero, infinite or NaN has no usable inverse: its normal becomes 0 0 1.
        let good = i > 0.0 && i < f32::INFINITY;
        let code = |v: f32, instead: f32| {
            let v = if good { v * i } else { instead };
            let v = if v < 1.0 { v } else { 1.0 };
            let v = if v > -1.0 { v } else { -1.0 };
            // SAFETY: between -254 and 254, never NaN: both comparisons above choose the constant then.
            let twice = unsafe { (v * 254.0).to_int_unchecked::<i32>() };
            // plus one when not negative
            ((twice + 1 + (twice >> 31)) >> 1) as u32 & 0xff
        };
        *c = code(*x, 0.0) | code(*y, 0.0) << 8 | code(*z, 1.0) << 16;
    }
}
