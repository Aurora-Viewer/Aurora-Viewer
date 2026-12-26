// Follows the rules of MikkTSpace, Copyright (C) 2011 Morten S. Mikkelsen (zlib) and (c) 2017 The mikktspace Library Developers (MIT):
// notices in ../tangents.rs and NOTICE.md.

//! The common path, in arithmetic that is near the rule's and not equal to it: the weighted tangents of the corners, their sums, the codes.
//!
//! What a face keeps of its tangents is one of 127 directions a vertex, so a sum known to within a small part of a step gives the same code
//! as the rule's own, unless it falls next to the edge between two codes. Each corner therefore brings, with its weighted tangent, a bound
//! of how far from the rule's it can be; the greatest one counts for all the corners of a point; and [`pack`] only decides where their sum
//! cannot reach an edge. The rest is redone by the rule (see [`super::small`]), with what is not ordinary: one
//! vertex in a hundred on large faces, more on small ones, whose tangents often lie on the very edge between the first and the last code.
//!
//! # The bound of a corner
//! `u` = 2^-24, the relative error of one operation. Rule and kernels start from the same numbers: positions, unit normals `n` (`|n|^2` is
//! 1 within 9 u, or n is null), edges `e` and `f`, derivatives `S` and `T` before their normalization, all computed by the same operations.
//! Let `F(a)` be the exact `a - (n.a) n`, `sine(a) = |F(a)| / |a|`, `R = 1 / (sine(e) sine(f))`, so `1 / sine(e) <= R` and `1 / sine(e)^2 +
//! 1 / sine(f)^2 <= 1 + R^2`. For S, suppose a sine of at least 1/2.
//!
//! *Direction.* The rule's `flat` is within 5 u |a| of F(a) (3 for the dot, one for the product, one for the difference), and the
//! normalization before it adds u |a|, that after it 1 u and a length within 4.5 u: its unit tangent is within 6 u / sine + 5.5 u = 17.5 u
//! of the unit vector of F(S). Here `flat` has the same 5 u |S|, and the length is taken from `|S|^2 - (n.S)^2`, within 20 u |S|^2 (3 for
//! the first, 7 for the second, 1 for the difference, 9 for `|n|`): 10 u + 40 u + 9 u for the inverse length, Newton's step included.
//!
//! *Angle.* The rule's cosine is within 12 u of that of an angle which is itself within (12 R + 1) u of the exact one. Here
//! `e.f - (n.e)(n.f)` is within 20 u |e||f|, that is 20 R u of the cosine, the inverse lengths within 10 (1 + R^2) u together, and 11 u for
//! the root and the products. The cosines differ by D = 65 R^2 u at most. The slope of the arc cosine is `1 / sqrt(2 y - y^2)` for
//! y = 1 - |cosine|: over D, that makes at most 1.45 D / sqrt(y), y being either of the two. (Below D the angles are under `sqrt(2 D)`,
//! less than that; and y is kept above 60 u.) With the angle above, the polynomial and its roundings (30 u) and those of the angles
//! themselves (7 u): 95 R^2 u / sqrt(y) + 13 R^2 u + 38 u.
//!
//! *Sum.* The rule and the kernels each round it at most 7 times for a point that is kept here: 16 u times the sum of the angles.
//!
//! An angle is at most pi. In all: (17.5 + 59 + 2 + 16) pi u + 38 u + (95 / sqrt(y) + 13) R^2 u. With `L = 4 R^2 / sqrt(2 y)`, which is
//! what [`LEVEL`] tells, that is below [`BASE`] + [`SLOPE`] L.
//!
//! *Direction alone.* As long as that is less than the length of a term, the rule's is not null either, and an error of the angle does not
//! turn it: the two directions are within 17.5 u + 59 u + 3 u for the products, 80 u. With a sine under 1/2 these grow at most like its
//! inverse square, and L is given at least 4 times that (see `weigh`): 80 u (1 + L / 16) in every case.
use super::exact;
use super::kernels::{
    Aligned, BATCH, COUNT, EDGE, FAIL_S, FAIL_T, HIGH, LOW, MINUS, PLUS, Pack, Point, Triangles, UNMAPPED, V3, dot, normal, null, place,
    pour, sub3, times3, turn,
};
use super::lanes::Lanes;

const UNIT: f64 = 1.0 / (1 << 24) as f64;
const BASE: f64 = 340.0 * UNIT;
const SLOPE: f64 = 40.0 * UNIT;
/// Of a single corner, for a level of 0: how far its term can turn, with the roundings of [`pack`], as a part of its length.
const TURN: f64 = 140.0 * UNIT;
/// The inverse square of the least sine of S for which that holds. Up to the second one the bound is stretched (it grows at most like it);
/// beyond, the corner is left to the rule.
const FLAT: f32 = 4.0;
const FLATTEST: f32 = 256.0;
/// The least `1 - |cosine|`.
const THIN: f64 = 60.0 * UNIT;
/// Squared lengths of edges from here on have products in the range of f32; positions are below 2^24 ([`super::generate`]).
const SHORT: f32 = 1.0 / (1u64 << 50) as f32;
/// The marks of the bound of a corner: the whole part of `L` (see above), 2 at least. Put together by an "or", those of several corners
/// make at least the greatest and less than twice as much. The greatest number of all says nothing.
const LEVEL: u32 = 0xfff << 16;
/// One of these marks.
const ONE: f32 = (1 << 16) as f32;
const UNBOUND: f32 = LEVEL as f32;
/// A unit component that rounds to a whole number once multiplied by this is clearly on one side: beyond 1/14, that is less than 86
/// degrees away from the half axis.
const SIDES: f32 = 7.0;

/// What a batch of triangles brings to its points.
#[repr(C, align(32))]
pub struct Batch {
    /// By group of eight, corner, triangle: the weighted tangent, then the marks, those of the bound included ([`LEVEL`]).
    terms: [Aligned<[[[f32; 4]; 8]; 3]>; BATCH / 8],
    /// Bits of the collapsed triangles.
    gone: [u32; BATCH / 8],
}
impl Default for Batch {
    fn default() -> Self {
        Batch {
            terms: [const { Aligned([[[0.0; 4]; 8]; 3]) }; BATCH / 8],
            gone: [0; BATCH / 8],
        }
    }
}

/// `a . b`, the products fused with the sums where the processor can.
#[inline(always)]
unsafe fn near_dot<S: Lanes>(a: V3<S>, b: V3<S>) -> S::F {
    // SAFETY: the caller has the instruction set.
    unsafe { S::near_mul_add(a[2], b[2], S::near_mul_add(a[1], b[1], S::mul(a[0], b[0]))) }
}
/// `a - k n`
#[inline(always)]
unsafe fn along<S: Lanes>(a: V3<S>, k: S::F, n: V3<S>) -> V3<S> {
    // SAFETY: the caller has the instruction set.
    unsafe {
        [
            S::near_less(n[0], k, a[0]),
            S::near_less(n[1], k, a[1]),
            S::near_less(n[2], k, a[2]),
        ]
    }
}
/// Twice `1 / sqrt(d)`, within 9 u.
#[inline(always)]
unsafe fn twice_root<S: Lanes>(d: S::F) -> S::F {
    // SAFETY: the caller has the instruction set.
    unsafe {
        let r = S::near_root(d);
        S::mul(r, S::near_less(S::mul(d, r), r, S::splat(3.0)))
    }
}

/// Fills a batch with the triangles `from..from + count` (`from` is a multiple of 8).
#[inline(always)]
unsafe fn weigh<S: Lanes>(f: &mut Triangles, from: usize, count: usize) {
    // SAFETY: the caller has the instruction set; `from + count` triangles are inside `corners`, the last few read from a copy whose other
    // lanes name record 0, which exists since a triangle does; the bit sets have a byte for each group (the caller's word).
    unsafe {
        let sign_bit = S::bits(1 << 31);
        for group in 0..count.div_ceil(8) {
            let batch = &mut *f.batch;
            let t = from + 8 * group;
            let lanes = (count - 8 * group).min(8);
            let mut at = f.corners.add(3 * t);
            let mut padded = [0u16; 24];
            if lanes < 8 {
                core::ptr::copy_nonoverlapping(at, padded.as_mut_ptr(), 3 * lanes);
                at = padded.as_ptr();
            }
            let a = S::records(f.records.cast(), at, 3);
            let b = S::records(f.records.cast(), at.add(1), 3);
            let c = S::records(f.records.cast(), at.add(2), 3);
            let e1 = sub3::<S>(place::<S>(&b), place::<S>(&a));
            let e2 = sub3::<S>(place::<S>(&c), place::<S>(&a));
            let e3 = sub3::<S>(place::<S>(&c), place::<S>(&b));
            let (du1, dv1, du2, dv2) = (S::sub(b[3], a[3]), S::sub(b[7], a[7]), S::sub(c[3], a[3]), S::sub(c[7], a[7]));
            // As the rule does, to the last bit, down to the dots.
            let area = S::sub(S::mul(du1, dv2), S::mul(dv1, du2));
            let s = sub3::<S>(times3::<S>(e1, dv2), times3::<S>(e2, dv1));
            let u = sub3::<S>(times3::<S>(e2, du1), times3::<S>(e1, du2));
            let (ds, du) = (dot::<S>(s, s), dot::<S>(u, u));
            let hand = S::and(area, sign_bit);
            let size = S::andnot(sign_bit, area);
            let (q1, q2, q3) = (near_dot::<S>(e1, e1), near_dot::<S>(e2, e2), near_dot::<S>(e3, e3));
            // With an area up to 2^50 the quotients of the rule are above tiny as soon as the derivatives are not null.
            let good = S::and(
                S::and(S::lt(S::splat(exact::TINY), size), S::le(size, S::splat((1u64 << 50) as f32))),
                S::and(
                    // (a NaN stays one in the sum)
                    S::and(S::le(S::splat(LOW), S::min(ds, du)), S::le(S::add(ds, du), S::splat(HIGH))),
                    S::le(S::splat(SHORT), S::min(q1, S::min(q2, q3))),
                ),
            );
            let good_bits = S::signs(good);

            // The three corners. The sides of the bitangent are only looked at: its length need not be that after the projection.
            let (e12, e13, e23) = (near_dot::<S>(e1, e2), near_dot::<S>(e1, e3), near_dot::<S>(e2, e3));
            let u = times3::<S>(u, S::xor(S::mul(S::near_root(du), S::splat(SIDES)), hand));
            let mark = S::pick(hand, S::bits(MINUS), S::bits(PLUS));
            let least = S::mul(ds, S::splat(1.0 / FLAT));
            let mut steep = S::splat(0.0);
            let ones = S::splat(ONE);
            macro_rules! corner {
                ($k:expr, $n:expr, $e:expr, $f:expr, $ef:expr, $qe:expr, $qf:expr, $qq:expr, $opposite:expr) => {{
                    let n = $n;
                    let ks = near_dot::<S>(n, s);
                    let flat = along::<S>(s, ks, n);
                    let d0 = S::near_less(ks, ks, ds);
                    let r0 = S::xor(twice_root::<S>(d0), hand);
                    let (ke, kf) = (near_dot::<S>(n, $e), near_dot::<S>(n, $f));
                    let (d1, d2) = (S::near_less(ke, ke, $qe), S::near_less(kf, kf, $qf));
                    let ef = if $opposite {
                        S::near_minus(ke, kf, $ef)
                    } else {
                        S::near_less(ke, kf, $ef)
                    };
                    let lengths = twice_root::<S>(S::mul(d1, d2));
                    let (angle, r) = angle::<S>(S::mul(ef, lengths));
                    let w = times3::<S>(flat, S::mul(angle, r0));
                    let v = along::<S>(u, near_dot::<S>(n, u), n);
                    // (the greatest number where an edge has no length left)
                    let level = S::mul(S::mul(S::mul(lengths, lengths), $qq), r);
                    let level = S::and(S::to_int(S::min(level, S::splat(UNBOUND))), S::bits(LEVEL));
                    let marks = S::sides(flat, S::mul(r0, S::splat(0.5 * SIDES)), v, S::or(mark, level));
                    S::store4(batch.terms[group].0[$k].as_mut_ptr(), [w[0], w[1], w[2], marks]);
                    // Also where it is a NaN.
                    steep = S::or(steep, S::andnot(S::le(least, d0), good));
                    d0
                }};
            }
            // Of the edges to the next and the previous corner one is given turned round at the second corner, and both at the third.
            let da = corner!(0, normal::<S>(&a), e1, e2, e12, q1, q2, S::mul(S::mul(q1, ones), q2), false);
            let db = corner!(1, normal::<S>(&b), e3, e1, e13, q3, q1, S::mul(S::mul(q3, ones), q1), true);
            let dc = corner!(2, normal::<S>(&c), e2, e3, e23, q2, q3, S::mul(S::mul(q2, ones), q3), false);

            let here = 0xff >> (8 - lanes);
            *f.mirrored.add(t / 8) = S::signs(hand) as u8;
            let steep_bits = S::signs(steep);
            if good_bits & here == here && steep_bits & here == 0 {
                *f.unmapped.add(t / 8) = 0;
                *f.collapsed.add(t / 8) = 0;
                batch.gone[group] = 0;
                continue;
            }
            if steep_bits != 0 {
                // A tangent near the normal: a wider bound, or the rule.
                for (k, d) in [da, db, dc].into_iter().enumerate() {
                    let ratio = S::div(least, d);
                    let up = S::and(S::lt(S::splat(0.0), d), S::le(ratio, S::splat(FLATTEST / FLAT)));
                    // (BASE is less than 9 SLOPE)
                    let mut wider = [0f32; 8];
                    let wide = S::and(S::lt(S::splat(1.0), ratio), S::mul(ratio, S::splat(16.0 * ONE)));
                    S::store(
                        wider.as_mut_ptr(),
                        S::and(S::to_int(S::min(wide, S::splat(UNBOUND))), S::bits(LEVEL)),
                    );
                    for (term, x) in batch.terms[group].0[k].iter_mut().zip(wider) {
                        term[3] = f32::from_bits(term[3].to_bits() | x.to_bits());
                    }
                    batch.keep(k, group, S::signs(up) | !good_bits, FAIL_S | FAIL_T, true);
                }
            }
            if good_bits & here != here {
                rest::<S>(f, t, lanes, at, group, good, [e1, e2, e3], S::lt(S::splat(exact::TINY), size));
            } else {
                *f.unmapped.add(t / 8) = 0;
                *f.collapsed.add(t / 8) = 0;
                batch.gone[group] = 0;
            }
        }
    }
}

impl Batch {
    /// Empties the lanes of one corner that are not in `kept`: no weight, and the marks `other`, alone or with those they have.
    fn keep(&mut self, k: usize, group: usize, kept: u32, other: u32, added: bool) {
        for l in (0..8).filter(|l| kept >> l & 1 == 0) {
            let term = &mut self.terms[group].0[k][l];
            let marks = if added { term[3].to_bits() | other } else { other };
            *term = [0.0, 0.0, 0.0, f32::from_bits(marks)];
        }
    }
}

/// A group with triangles that are not healthy, or out of the ordinary.
#[cold]
#[inline(never)]
unsafe fn rest<S: Lanes>(f: &mut Triangles, t: usize, lanes: usize, at: *const u16, group: usize, good: S::F, e: [V3<S>; 3], mapped: S::F) {
    // SAFETY: as in `weigh`.
    unsafe {
        let batch = &mut *f.batch;
        let here = 0xffu32 >> (8 - lanes);
        for k in 0..3 {
            batch.keep(k, group, S::signs(good), UNMAPPED, false);
        }
        let collapsed = S::or(S::or(null::<S>(e[0]), null::<S>(e[1])), null::<S>(e[2]));
        let gone = S::signs(collapsed) & here;
        let mut healthy = S::signs(good) & here & !gone;
        let mut mirrored = u32::from(*f.mirrored.add(t / 8));
        let doubt = S::signs(mapped) & here & !healthy & !gone;
        // Derivatives, an area or edges out of the ordinary: the rule itself says whether the triangle is healthy.
        for l in (0..lanes).filter(|l| doubt >> l & 1 != 0) {
            let r = |k: usize| &(*f.records.add(usize::from(*at.add(3 * l + k)))).0;
            if let Some(h) = exact::derivatives([r(0), r(1), r(2)]) {
                healthy |= 1 << l;
                mirrored = mirrored & !(1 << l) | u32::from(h.mirrored) << l;
                for terms in &mut batch.terms[group].0 {
                    terms[l][3] = f32::from_bits(FAIL_S | if h.mirrored { MINUS } else { PLUS });
                }
            }
        }
        let unmapped = here & !healthy & !gone;
        *f.mirrored.add(t / 8) = mirrored as u8;
        *f.unmapped.add(t / 8) = unmapped as u8;
        *f.collapsed.add(t / 8) = gone as u8;
        batch.gone[group] = gone;
        for l in 0..lanes {
            if unmapped >> l & 1 != 0 {
                f.unmapped_list.push((t + l) as u32);
            } else if gone >> l & 1 != 0 {
                f.collapsed_list.push((t + l) as u32);
            }
        }
    }
}

/// `acos(x) / sqrt(1 - x)` on 0..=1 in powers of 2 x, times `sqrt(1/2)`: minimax, within 6.4e-7 radians.
const ACOS: [f32; 6] = {
    const C: [f64; 6] = [
        1.5707956895313027,
        -0.21454281717465068,
        0.08817105615841038,
        -0.04592723551593923,
        0.02062006929887509,
        -0.004911177536032648,
    ];
    let mut r = [0.0; 6];
    let mut i = 0;
    while i < 6 {
        r[i] = (C[i] / (1 << i) as f64 / core::f64::consts::SQRT_2) as f32;
        i += 1;
    }
    r
};
/// The angle whose cosine is half of `twice`, and `1 / sqrt(2 - |twice|)`.
#[inline(always)]
pub unsafe fn angle<S: Lanes>(twice: S::F) -> (S::F, S::F) {
    // SAFETY: the caller has the instruction set.
    unsafe {
        let x = S::andnot(S::bits(1 << 31), twice);
        let y = S::max(S::sub(S::splat(2.0), x), S::splat((2.0 * THIN) as f32));
        let r = S::near_root(y);
        let yr = S::mul(y, r);
        // sqrt(y), with one step of Newton.
        let root = S::mul(yr, S::near_less(S::mul(yr, r), S::splat(0.5), S::splat(1.5)));
        let x2 = S::mul(x, x);
        let c = |i: usize| S::splat(ACOS[i]);
        let p = S::near_mul_add(
            S::near_mul_add(S::near_mul_add(c(5), x, c(4)), x2, S::near_mul_add(c(3), x, c(2))),
            x2,
            S::near_mul_add(c(1), x, c(0)),
        );
        let a = S::mul(root, p);
        (S::pick(twice, S::sub(S::splat(core::f32::consts::PI), a), a), r)
    }
}

/// Pours every triangle into its three points: sum, bound, marks, slots. With a position beyond 2^24 on some axis, the sums and the marks
/// mean nothing, and `generate` does not look at them.
///
/// # Safety
/// `corners` holds `3 * count` numbers below the length of `records`, `points` and `seats`; the bit sets have `count / 8 + 1` bytes, and
/// there is room for `used` points rounded up to 8.
#[inline(always)]
pub unsafe fn triangles<S: Lanes>(f: &mut Triangles) {
    // SAFETY: the caller has the instruction set; the corners read are those of triangles below `f.count`, and name points (the caller's
    // word).
    unsafe {
        let mut from = 0;
        let mut cleared = 0;
        while from < f.count {
            let count = (f.count - from).min(BATCH);
            // The points are emptied when the triangles come near them: they are in the cache by then, and stay there.
            let corners = core::slice::from_raw_parts(f.corners.add(3 * from), 3 * count);
            let to = usize::from(S::scan(corners).0) + 1;
            clear(f.points, &mut cleared, to);
            weigh::<S>(f, from, count);
            let (batch, points, seats, corners) = (&*f.batch, f.points, f.seats, f.corners);
            for (group, terms) in batch.terms.iter().enumerate().take(count.div_ceil(8)) {
                let first = 3 * (from + 8 * group);
                #[allow(clippy::needless_range_loop)]
                for l in 0..(count - 8 * group).min(8) {
                    if batch.gone[group] >> l & 1 != 0 {
                        continue;
                    }
                    let c = first + 3 * l;
                    let at = corners.add(c);
                    let (i0, i1, i2) = (u32::from(*at), u32::from(*at.add(1)), u32::from(*at.add(2)));
                    for (k, (i, slot)) in [(i0, i1 | i2 << 16), (i1, i2 | i0 << 16), (i2, i0 | i1 << 16)]
                        .into_iter()
                        .enumerate()
                    {
                        let c = (c + k) as u32;
                        if !pour::<S>(points, seats, i, c, slot, &terms.0[k][l]) {
                            overflow(points, f.more, i, c);
                        }
                    }
                }
            }
            from += BATCH;
        }
        clear(f.points, &mut cleared, f.used.next_multiple_of(8));
    }
}

/// Empties the points from `cleared` to `to`.
#[inline(always)]
unsafe fn clear(points: *mut Point, cleared: &mut usize, to: usize) {
    if to > *cleared {
        // SAFETY: the caller of the kernel: there are as many points, and nothing in a point but numbers.
        unsafe { points.add(*cleared).write_bytes(0, to - *cleared) };
        *cleared = to;
    }
}

/// One more corner than a point has slots.
#[cold]
#[inline(never)]
unsafe fn overflow(points: *mut Point, more: &mut Vec<(u32, u32)>, i: u32, c: u32) {
    more.push((i, c));
    // SAFETY: the caller of the kernel: `i` is below the length of the points.
    let state = unsafe { &mut (*points.add(i as usize)).state };
    if *state & COUNT == COUNT {
        // It must not come back to 0.
        *state -= 1;
    }
}

/// What the marks of one corner say of the error of its term, if they do.
#[cfg(test)]
pub fn bound(state: u32) -> Option<f64> {
    let level = (state & LEVEL) >> LEVEL.trailing_zeros();
    let known = level < LEVEL >> LEVEL.trailing_zeros() && state & FAIL_S != FAIL_S;
    known.then_some(2.0 * (BASE + SLOPE + SLOPE * f64::from(level)))
}

/// How far the directions can be from one another, as long as [`bound`] is under half the length of the term.
#[cfg(test)]
pub fn turn_of(state: u32) -> f64 {
    80.0 * UNIT * (1.0 + (1.0 + f64::from((state & LEVEL) >> LEVEL.trailing_zeros())) / 16.0)
}

/// From sums to codes. The vertices whose code is not certain are pushed to `doubtful`.
///
/// The fourth component of a sum holds the marks of its corners: the bound `b` of its error is their number times that of the greatest
/// level ([`LEVEL`]). Neither the length of the sum nor that of the tangent matters, so nothing is normalized. The scale and the matrix
/// make the error at most `G b`, `G` being the largest scale times the norm of the matrix. The roundings of the rule and those below
/// (normalizations, matrix, frame, projection) stay under 50 u times the length, that is under a third of `b`, whose [`BASE`] is more than
/// 100 u for each unit of angle. Along the unit circle of the vertex an error is at most 1.2 times itself over the length of the projected
/// tangent, as long as the result is under half a step: 1.6 `G b` in all.
///
/// # Safety
/// `sums` has room for `count` rounded up to 8, `normals` for `count`, `codes` for `count` rounded up to 8.
#[inline(always)]
pub unsafe fn pack<S: Lanes>(p: &Pack, doubtful: &mut Vec<u32>) {
    // SAFETY: the caller has the instruction set; eight normals are read together only where eight are left; the sums and the codes have
    // the room (the caller's word).
    unsafe {
        let zero = S::splat(0.0);
        let sign_bit = S::bits(1 << 31);
        let scaled = p.scale != glam::Vec3::ONE;
        let scale = [S::splat(p.scale.x), S::splat(p.scale.y), S::splat(p.scale.z)];
        let norm = p.bind.map_or(1.0, |m| {
            let x = [m.x_axis, m.y_axis, m.z_axis].map(|c| c.truncate().length_squared());
            (x[0] + x[1] + x[2]).sqrt()
        });
        let (least, most) = (p.scale.min_element(), p.scale.max_element());
        // Far from the ordinary, products could vanish or overflow without a word: everything to the rule.
        const FAR: f32 = (1 << 20) as f32;
        let usable = least > 1.0 / FAR && most < FAR && norm > 1.0 / FAR && norm < FAR;
        let gain = if usable {
            norm * most * 1.6 * 127.0 / core::f32::consts::TAU
        } else {
            f32::INFINITY
        };
        // The default direction comes with no error, but has no corner to answer for what is lost here.
        let alone = S::splat(gain * BASE as f32);
        // The weighted tangents are doubled, and `L` was cut to a whole number.
        let base = S::splat(gain * (2.0 * (BASE + SLOPE)) as f32);
        let slope = S::splat(gain * (2.0 * SLOPE) as f32 / ONE);
        let mut i = 0;
        while i < p.count {
            let lanes = (p.count - i).min(8);
            let [x, y, z, state] = S::load4(p.sums.add(i * p.sum_stride), p.sum_stride);
            let q = if lanes == 8 {
                S::normals(p.normals.add(i * p.normal_stride), p.normal_stride)
            } else {
                let mut words = [[0u8; 4]; 8];
                for (l, w) in words.iter_mut().enumerate().take(lanes) {
                    *w = p.normals.add((i + l) * p.normal_stride).cast::<[u8; 4]>().read();
                }
                S::normals(words.as_ptr().cast(), 4)
            };
            let mut r = [x, y, z];
            if scaled {
                r = [S::mul(x, scale[0]), S::mul(y, scale[1]), S::mul(z, scale[2])];
            }
            if let Some(m) = p.bind {
                let mut b = r;
                for (i, b) in b.iter_mut().enumerate() {
                    *b = near_dot::<S>([S::splat(m.x_axis[i]), S::splat(m.y_axis[i]), S::splat(m.z_axis[i])], r);
                }
                r = b;
            }
            // The rule's frame of a unit normal n, z being the sign of its last component and m = -(n.x r.x + n.y r.y) / (1 + |n.z|) - z
            // r.z: x = r.x + n.x m, y = z (r.y + n.y m). Here with the normal as it is, whole numbers of length l.
            let d = near_dot::<S>(q, q);
            let null = S::eq(d, zero);
            let root = S::near_root(d);
            let inverse = S::mul(S::mul(root, S::splat(0.5)), S::near_less(S::mul(d, root), root, S::splat(3.0)));
            let l = S::mul(d, inverse);
            let side = S::and(q[2], sign_bit);
            let height = S::near_inverse(S::add(l, S::andnot(sign_bit, q[2])));
            let across = S::near_mul_add(q[1], r[1], S::mul(q[0], r[0]));
            let m = S::mul(S::near_mul_add(across, height, S::xor(r[2], side)), inverse);
            let x = S::near_less(q[0], m, r[0]);
            let y = S::xor(S::near_less(q[1], m, r[1]), side);
            let (g, inv) = turn::<S>(x, y);
            let step = S::floor(g);
            let rest = S::sub(g, step);
            let worst = S::to_float(S::and(state, S::bits(LEVEL)));
            let count = S::to_float(S::and(state, S::bits(COUNT)));
            let bound = S::near_mul_add(count, S::near_mul_add(worst, slope, base), alone);
            let margin = S::near_mul_add(bound, inv, S::splat(EDGE));
            // Not where one of them is a NaN.
            let clear = S::and(S::lt(margin, rest), S::lt(rest, S::sub(S::splat(1.0), margin)));
            let clear = S::and(clear, S::lt(worst, S::splat(UNBOUND)));
            let step = S::and(step, S::lt(step, S::splat(127.0)));
            S::store_codes(p.codes.add(i), step, S::eq(S::and(state, S::bits(PLUS)), zero), null);
            let mut ask = !S::signs(S::or(clear, null)) & (0xff >> (8 - lanes));
            if ask != 0 {
                // A single corner: what is not certain is mostly its angle, which does not turn it.
                let [x, y, z, _] = S::load4(p.sums.add(i * p.sum_stride), p.sum_stride);
                let square = near_dot::<S>([x, y, z], [x, y, z]);
                let length = S::mul(square, S::near_root(square));
                let single = S::and(S::eq(count, S::splat(1.0)), S::lt(bound, S::mul(length, S::splat(0.5 * gain))));
                let turned = S::mul(
                    length,
                    S::near_mul_add(worst, S::splat(gain * (TURN / 16.0) as f32 / ONE), S::splat(gain * TURN as f32)),
                );
                let margin = S::near_mul_add(turned, inv, S::splat(EDGE));
                let clear = S::and(S::lt(margin, rest), S::lt(rest, S::sub(S::splat(1.0), margin)));
                ask &= !S::signs(S::and(S::and(single, clear), S::lt(worst, S::splat(UNBOUND))));
            }
            while ask != 0 {
                doubtful.push(i as u32 + ask.trailing_zeros());
                ask &= ask - 1;
            }
            i += 8;
        }
    }
}
