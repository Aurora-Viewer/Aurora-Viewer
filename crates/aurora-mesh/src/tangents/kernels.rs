// Follows the rules of MikkTSpace, Copyright (C) 2011 Morten S. Mikkelsen (zlib) and (c) 2017 The mikktspace Library Developers (MIT):
// notices in ../tangents.rs and NOTICE.md.

//! The loops over whole arrays, eight elements at a time, written once over [`Lanes`].
use super::exact;
use super::lanes::{Lanes, Plain, SIDE};
use super::near::{self, pack as near_pack, triangles as near_triangles};
#[cfg(target_arch = "x86_64")]
use super::{avx::Avx, avx2::Avx2};
use crate::cpu::Path;
use glam::{Mat4, Vec3};

/// A vertex as the kernels read it: position (scaled), u, normal (unit, unscaled), v.
#[derive(Clone, Copy, Default)]
#[repr(C, align(32))]
pub struct Record(pub [f32; 8]);

/// A point as the triangles fill it: one cache line.
#[derive(Clone, Copy, Default)]
#[repr(C, align(64))]
pub struct Point {
    /// The sum of the weighted tangents of its healthy corners.
    pub sum: [f32; 3],
    /// The marks of its corners (triangles that are not collapsed) together, and their number up to [`COUNT`].
    pub state: u32,
    /// Their number, when there are more than eight.
    pub many: u32,
    /// For the search of the last point: corners met, place in the zone's list.
    pub seen: u32,
    pub zone: u32,
    pub spare: u32,
    /// The first eight corners: next point | previous point << 16.
    pub slots: [u32; 8],
}
/// The corners of the points, by increasing number, those of collapsed triangles left out.
#[derive(Clone, Copy)]
pub struct Seats<'a> {
    /// The first eight of each point.
    pub first: &'a [[u32; 8]],
    /// Those after, each with its point, sorted.
    pub more: &'a [(u32, u32)],
}
impl<'a> Seats<'a> {
    /// The corners of the point `i`, which are `count` ([`Point::count`]).
    #[inline(always)]
    pub fn at(&self, i: u32, count: u32) -> impl Iterator<Item = u32> + use<'a> {
        let more = if count > 8 {
            let from = self.more.partition_point(|m| m.0 < i);
            &self.more[from..from + count as usize - 8]
        } else {
            &[]
        };
        self.first[i as usize][..count.min(8) as usize]
            .iter()
            .copied()
            .chain(more.iter().map(|m| m.1))
    }
}
impl Point {
    /// How many corners it has.
    #[inline(always)]
    pub fn count(&self) -> u32 {
        let n = self.state & COUNT;
        if n > 8 { self.many } else { n }
    }
}
/// A counter that stays at its greatest value.
pub const COUNT: u32 = 0xf;
/// For each of the six half axes, a corner whose tangent (or bitangent) does not lie clearly on its side. As long as one half axis
/// has none, any two corners are less than 178.9 degrees apart and the angular test holds for the whole point.
pub const FAIL_S: u32 = 0x3f << SIDE;
pub const FAIL_T: u32 = 0x3f << (SIDE + 6);
/// A corner that is not healthy, and a healthy one of each hand. Every corner has one of these: seen as a float by the additions that go
/// over it, a state is never subnormal.
pub const UNMAPPED: u32 = 1 << 28;
pub const MINUS: u32 = 1 << 29;
pub const PLUS: u32 = 1 << 30;
/// The most triangles for which corners have numbers small enough for the search of the last point.
pub const MOST_TRIANGLES: usize = (1 << 17) - 1;

/// Squared lengths between these are ordinary: no overflow, no subnormal, a component above tiny, an inverse length.
pub const LOW: f32 = 1.0 / (1u128 << 100) as f32;
pub const HIGH: f32 = (1u128 << 100) as f32;
/// The cosine beyond which a half axis is clear, with room for the approximate length of the bitangents.
const CLEAR: f32 = 0.0101;

pub type V3<S> = [<S as Lanes>::F; 3];

#[inline(always)]
pub unsafe fn dot<S: Lanes>(a: V3<S>, b: V3<S>) -> S::F {
    // SAFETY: the caller has the instruction set.
    unsafe { S::add(S::add(S::mul(a[0], b[0]), S::mul(a[1], b[1])), S::mul(a[2], b[2])) }
}
#[inline(always)]
pub unsafe fn sub3<S: Lanes>(a: V3<S>, b: V3<S>) -> V3<S> {
    // SAFETY: the caller has the instruction set.
    unsafe { [S::sub(a[0], b[0]), S::sub(a[1], b[1]), S::sub(a[2], b[2])] }
}
#[inline(always)]
pub unsafe fn times3<S: Lanes>(a: V3<S>, k: S::F) -> V3<S> {
    // SAFETY: the caller has the instruction set.
    unsafe { [S::mul(a[0], k), S::mul(a[1], k), S::mul(a[2], k)] }
}
#[inline(always)]
unsafe fn xor3<S: Lanes>(a: V3<S>, k: S::F) -> V3<S> {
    // SAFETY: the caller has the instruction set.
    unsafe { [S::xor(a[0], k), S::xor(a[1], k), S::xor(a[2], k)] }
}
#[inline(always)]
unsafe fn and3<S: Lanes>(a: V3<S>, k: S::F) -> V3<S> {
    // SAFETY: the caller has the instruction set.
    unsafe { [S::and(a[0], k), S::and(a[1], k), S::and(a[2], k)] }
}
/// The position and the normal of eight records.
#[inline(always)]
pub unsafe fn place<S: Lanes>(r: &[S::F; 8]) -> V3<S> {
    [r[0], r[1], r[2]]
}
#[inline(always)]
pub unsafe fn normal<S: Lanes>(r: &[S::F; 8]) -> V3<S> {
    [r[4], r[5], r[6]]
}
/// Which edges have no length: finite numbers are equal exactly when their difference is a zero.
#[inline(always)]
pub unsafe fn null<S: Lanes>(e: V3<S>) -> S::F {
    // SAFETY: the caller has the instruction set.
    unsafe { S::eq(S::or(S::or(e[0], e[1]), e[2]), S::splat(0.0)) }
}
/// `a` without its part along `n`.
#[inline(always)]
unsafe fn flat<S: Lanes>(a: V3<S>, n: V3<S>) -> V3<S> {
    // SAFETY: the caller has the instruction set.
    unsafe { sub3::<S>(a, times3::<S>(n, dot::<S>(n, a))) }
}
/// `1 / sqrt(d)`, rounded twice as the rule is.
#[inline(always)]
unsafe fn inverse_length<S: Lanes>(d: S::F) -> S::F {
    // SAFETY: the caller has the instruction set.
    unsafe { S::div(S::splat(1.0), S::sqrt(d)) }
}
#[inline(always)]
pub unsafe fn ordinary<S: Lanes>(d: S::F) -> S::F {
    // SAFETY: the caller has the instruction set.
    unsafe { S::and(S::le(S::splat(LOW), d), S::le(d, S::splat(HIGH))) }
}
/// The six bits of the half axes on which `a` is not clearly, those of an axis side by side.
#[inline(always)]
unsafe fn unclear<S: Lanes>(a: V3<S>, first: u32) -> S::F {
    // SAFETY: the caller has the instruction set.
    unsafe {
        let (above, below) = (S::splat(CLEAR), S::splat(-CLEAR));
        let mut r = S::splat(0.0);
        for (i, c) in a.into_iter().enumerate() {
            r = S::or(
                r,
                S::or(
                    S::and(S::le(c, above), S::bits(1 << (first + 2 * i as u32))),
                    S::and(S::le(below, c), S::bits(2 << (first + 2 * i as u32))),
                ),
            );
        }
        r
    }
}

pub struct Load<'a> {
    pub positions: &'a [[f32; 3]],
    pub normals: &'a [[f32; 3]],
    pub uvs: &'a [[f32; 2]],
    pub scale: Vec3,
    pub records: *mut Record,
    pub hashes: *mut u32,
}

/// What [`load`] saw: whether everything is finite, the box of the positions (after the scale).
#[derive(Clone, Copy)]
pub struct Seen {
    pub finite: bool,
    /// A normal is so short that its squared length has lost digits: the unit normal made of it is not of unit length.
    pub faint: bool,
    pub low: Vec3,
    pub high: Vec3,
}

/// Fills records and hashes.
///
/// # Safety
/// The three slices have one length; the outputs have room for it rounded up to 8, the records being aligned.
#[inline(always)]
unsafe fn load<S: Lanes>(l: &Load) -> Seen {
    // SAFETY: the caller has the instruction set; fewer than eight vertices are read from a padded copy; the outputs have room for a whole
    // group (the caller's word).
    unsafe {
        let n = l.positions.len();
        let (scale, scaled) = (l.scale, l.scale != Vec3::ONE);
        let (sx, sy, sz) = (S::splat(scale.x), S::splat(scale.y), S::splat(scale.z));
        let zero = S::splat(0.0);
        let (mut bad, mut faint) = (zero, zero);
        let (mut low, mut high) = ([S::splat(f32::INFINITY); 3], [S::splat(f32::NEG_INFINITY); 3]);
        let mut i = 0;
        while i < n {
            let (mut p, mut m, mut t) = (
                l.positions.as_ptr().add(i).cast::<f32>(),
                l.normals.as_ptr().add(i).cast::<f32>(),
                l.uvs.as_ptr().add(i).cast::<f32>(),
            );
            let mut tail = [0f32; 64];
            if n - i < 8 {
                // The last few: from a padded copy.
                let k = n - i;
                core::ptr::copy_nonoverlapping(p, tail.as_mut_ptr(), 3 * k);
                core::ptr::copy_nonoverlapping(m, tail.as_mut_ptr().add(24), 3 * k);
                core::ptr::copy_nonoverlapping(t, tail.as_mut_ptr().add(48), 2 * k);
                // The box must not see the padding.
                for k in 3 * k..24 {
                    tail[k] = tail[k % 3];
                }
                p = tail.as_ptr();
                m = p.add(24);
                t = p.add(48);
            }
            let mut p = S::load3(p);
            let m = S::load3(m);
            let uv = S::load2(t);
            let mut q = m;
            if scaled {
                p = [S::mul(p[0], sx), S::mul(p[1], sy), S::mul(p[2], sz)];
                q = [S::div(m[0], sx), S::div(m[1], sy), S::div(m[2], sz)];
            }
            // x - x is +0 for a finite x, NaN for the others.
            for x in [p[0], p[1], p[2], m[0], m[1], m[2], uv[0], uv[1]] {
                bad = S::or(bad, S::sub(x, x));
            }
            for k in 0..3 {
                low[k] = S::min(low[k], p[k]);
                high[k] = S::max(high[k], p[k]);
            }
            // Unit length, or null when the inverse length is not usable (0, infinite or NaN).
            let square = dot::<S>(q, q);
            faint = S::or(faint, S::and(S::lt(zero, square), S::lt(square, S::splat(LOW))));
            let r = inverse_length::<S>(square);
            let r = S::and(r, S::and(S::lt(zero, r), S::lt(r, S::splat(f32::INFINITY))));
            let usable = S::lt(zero, r);
            let w = and3::<S>(times3::<S>(q, r), usable);
            let all = [p[0], p[1], p[2], uv[0], w[0], w[1], w[2], uv[1]];
            S::store_records(l.records.add(i).cast(), all);
            // Equal vertices have equal hashes: + 0.0 turns a -0 into a +0.
            const ODD: [u32; 8] = [
                0x9e37_79b1,
                0x85eb_ca77,
                0xc2b2_ae3d,
                0x27d4_eb2f,
                0x1656_67b1,
                0xd35a_2d97,
                0x7fed_c5d3,
                0xa3b1_9535,
            ];
            let mut h = zero;
            for (c, k) in all.into_iter().zip(ODD) {
                h = S::add_int(h, S::mul_int(S::add(c, zero), S::bits(k)));
            }
            let h = S::mul_int(S::xor(h, S::shr::<15>(h)), S::bits(0x2c1b_3c6d));
            S::store(l.hashes.add(i).cast(), h);
            i += 8;
        }
        let mut seen = Seen {
            finite: S::signs(S::eq(bad, zero)) == 0xff,
            faint: S::signs(faint) != 0,
            low: Vec3::ZERO,
            high: Vec3::ZERO,
        };
        let mut lanes = [0f32; 8];
        for k in 0..3 {
            S::store(lanes.as_mut_ptr(), low[k]);
            seen.low[k] = lanes.into_iter().fold(f32::INFINITY, f32::min);
            S::store(lanes.as_mut_ptr(), high[k]);
            seen.high[k] = lanes.into_iter().fold(f32::NEG_INFINITY, f32::max);
        }
        seen
    }
}

pub struct Triangles<'a> {
    pub records: *const Record,
    pub points: *mut Point,
    /// How many points.
    pub used: usize,
    /// See [`Seats`]; `more` is left in the order of the triangles.
    pub seats: *mut [u32; 8],
    pub more: &'a mut Vec<(u32, u32)>,
    /// Three point numbers per triangle.
    pub corners: *const u16,
    pub count: usize,
    /// One bit per triangle.
    pub mirrored: *mut u8,
    pub unmapped: *mut u8,
    pub collapsed: *mut u8,
    pub batch: &'a mut near::Batch,
    /// The triangles of the two rare kinds.
    pub unmapped_list: &'a mut Vec<u32>,
    pub collapsed_list: &'a mut Vec<u32>,
}

/// How many triangles are weighed before they are poured. Weighing has long dependency chains, pouring has short ones that wait for each
/// other: apart, both keep the processor busy.
pub const BATCH: usize = 64;

#[repr(C, align(32))]
pub struct Aligned<T>(pub T);

/// Adds the corner `c`, whose weighted tangent and marks are `term`, to its point, or answers no when it is not one of the first eight:
/// its place is in [`Seats::more`].
#[inline(always)]
pub unsafe fn pour<S: Lanes>(points: *mut Point, seats: *mut [u32; 8], i: u32, c: u32, slot: u32, term: &[f32; 4]) -> bool {
    // SAFETY: the caller of the kernel: `i` is below the length of the points and of the seats. The sum and the state of a point are its
    // first 16 bytes, aligned like the terms of a batch.
    unsafe {
        let p = points.add(i as usize);
        let n = (S::add_term(p.cast(), term) & COUNT) as usize;
        if n < 8 {
            (*p).slots[n] = slot;
            (*seats.add(i as usize))[n] = c;
        }
        n < 8
    }
}

/// The default, with its hand: no fan at all.
pub const NO_FAN: [f32; 4] = [1.0, 0.0, 0.0, -1.0];

/// Sorts the points: those whose corners all make one fan with one common sum are left as they are, those that no healthy corner
/// touches take the default, the others are listed, with the order of their corners ([`Lanes::ring`]). Answers how many are listed, and
/// whether all the points have a corner.
///
/// # Safety
/// `points` holds `count` points filled by [`triangles`], `out` and `after` room for as many numbers.
#[inline(always)]
unsafe fn rings<S: Lanes>(points: *mut Point, count: usize, out: *mut u32, after: *mut u64) -> (usize, bool) {
    // SAFETY: the caller has the instruction set; `listed` is at most `i`, below `count`; a point with a hand has a corner, so `n` is at
    // least 1.
    unsafe {
        let (mut listed, mut all) = (0, true);
        for i in 0..count {
            let p = &mut *points.add(i);
            let state = p.state;
            if state & (PLUS | MINUS) == 0 {
                all &= state != 0;
                p.sum = [1.0, 0.0, 0.0];
                continue;
            }
            let n = (state & COUNT) as usize;
            let (whole, order) = S::ring(&p.slots, n.min(8), i);
            let plain = (n <= 8) & (state & (PLUS | MINUS) != PLUS | MINUS) & (state & FAIL_S != FAIL_S) & (state & FAIL_T != FAIL_T);
            *out.add(listed) = i as u32;
            *after.add(listed) = if n <= 8 { order } else { u64::MAX };
            listed += usize::from(!(whole & plain));
        }
        (listed, all)
    }
}

pub struct Pack<'a> {
    /// `[x, y, z, hand]`, 16-byte steps or more.
    pub sums: *const u8,
    pub sum_stride: usize,
    /// The packed normals, one u32 each.
    pub normals: *const u8,
    pub normal_stride: usize,
    pub count: usize,
    pub scale: Vec3,
    pub bind: Option<&'a Mat4>,
    pub codes: *mut i8,
}

/// The distance (in steps) from the edge of a code under which the lanes do not decide, whatever the tangent.
pub const EDGE: f32 = 1.0e-4;
/// atan(q)/q in q^2 on 0..=1, within 5.9e-7 (radians), in steps of the code.
pub const ATAN: [f32; 7] = {
    #[allow(clippy::excessive_precision)]
    let c = [
        0.999999416637,
        -0.333270133669,
        0.198873213528,
        -0.135121768662,
        0.084354116129,
        -0.0374430083998,
        0.00800691119697,
    ];
    let mut r = [0.0; 7];
    let mut i = 0;
    while i < 7 {
        r[i] = (c[i] * 127.0 / core::f64::consts::TAU) as f32;
        i += 1;
    }
    r
};
/// The angle of (x, y) in steps of the code, plus a half: the code changes at the whole numbers. Then the inverse of the greater of |x| and
/// |y|.
#[inline(always)]
pub unsafe fn turn<S: Lanes>(x: S::F, y: S::F) -> (S::F, S::F) {
    // SAFETY: the caller has the instruction set.
    unsafe {
        let sign_bit = S::bits(1 << 31);
        let (ax, ay) = (S::andnot(sign_bit, x), S::andnot(sign_bit, y));
        let inv = S::near_inverse(S::max(ax, ay));
        let q = S::mul(S::min(ax, ay), inv);
        let q2 = S::mul(q, q);
        let q4 = S::mul(q2, q2);
        let c = |i: usize| S::splat(ATAN[i]);
        let high = S::near_mul_add(S::near_mul_add(c(6), q2, c(5)), q2, c(4));
        let mid = S::near_mul_add(c(3), q2, c(2));
        let base = S::near_mul_add(c(1), q2, c(0));
        let g = S::mul(q, S::near_mul_add(S::near_mul_add(high, q4, mid), q4, base));
        let g = S::pick(S::lt(ax, ay), S::sub(S::splat(31.75), g), g);
        let g = S::pick(x, S::sub(S::splat(63.5), g), g);
        let g = S::pick(y, S::sub(S::splat(127.0), g), g);
        (S::add(g, S::splat(0.5)), inv)
    }
}

/// The signed byte at the top of each lane, as the normal's component it stands for.
#[inline(always)]
unsafe fn top_byte<S: Lanes>(w: S::F) -> S::F {
    // SAFETY: the caller has the instruction set.
    unsafe { S::max(S::over_127(S::to_float(S::sar::<24>(w))), S::splat(-1.0)) }
}

/// From exact sums to codes, by the operations of the rule. The vertices whose code is not certain are pushed to `doubtful`. The fourth
/// component of a sum only tells its hand, by its sign.
///
/// # Safety
/// `sums` has room for `count` rounded up to 8, `normals` for `count`, `codes` for `count` rounded up to 8.
#[inline(always)]
unsafe fn pack<S: Lanes>(p: &Pack, doubtful: &mut Vec<u32>) {
    // SAFETY: the caller has the instruction set; eight normals are read together only where eight are left; the sums and the codes have
    // the room (the caller's word).
    unsafe {
        let one = S::splat(1.0);
        let zero = S::splat(0.0);
        let sign_bit = S::bits(1 << 31);
        let scale = [S::splat(p.scale.x), S::splat(p.scale.y), S::splat(p.scale.z)];
        let mut i = 0;
        while i < p.count {
            let lanes = (p.count - i).min(8);
            let [x, y, z, hand] = S::load4(p.sums.add(i * p.sum_stride), p.sum_stride);
            let mut words = [0u32; 8];
            let words = if lanes == 8 {
                S::load_words(p.normals.add(i * p.normal_stride), p.normal_stride)
            } else {
                for (l, w) in words.iter_mut().enumerate().take(lanes) {
                    *w = p.normals.add((i + l) * p.normal_stride).cast::<u32>().read_unaligned();
                }
                S::load(words.as_ptr().cast())
            };
            let sum = [x, y, z];
            let d = dot::<S>(sum, sum);
            let mut sure = ordinary::<S>(d);
            let raw = times3::<S>(sum, inverse_length::<S>(d));
            let r = [S::mul(raw[0], scale[0]), S::mul(raw[1], scale[1]), S::mul(raw[2], scale[2])];
            let d = dot::<S>(r, r);
            sure = S::and(sure, ordinary::<S>(d));
            let mut r = times3::<S>(r, inverse_length::<S>(d));
            if let Some(m) = p.bind {
                let mut b = r;
                for (i, b) in b.iter_mut().enumerate() {
                    let (x, y, z) = (S::splat(m.x_axis[i]), S::splat(m.y_axis[i]), S::splat(m.z_axis[i]));
                    *b = S::add(S::add(S::mul(x, r[0]), S::mul(y, r[1])), S::mul(z, r[2]));
                }
                let d = dot::<S>(b, b);
                sure = S::and(sure, ordinary::<S>(d));
                r = times3::<S>(b, inverse_length::<S>(d));
            }
            // The frame of the packed normal.
            let q = [
                top_byte::<S>(S::shl::<24>(words)),
                top_byte::<S>(S::shl::<16>(words)),
                top_byte::<S>(S::shl::<8>(words)),
            ];
            let d = dot::<S>(q, q);
            let null = S::eq(d, zero);
            let n = times3::<S>(q, inverse_length::<S>(d));
            let side = S::and(S::lt(n[2], zero), sign_bit);
            let sz = S::or(side, one);
            let a = S::div(S::splat(-1.0), S::add(sz, n[2]));
            let b = S::mul(S::mul(n[0], n[1]), a);
            let first = [
                S::add(one, S::mul(S::mul(S::xor(n[0], side), n[0]), a)),
                S::xor(b, side),
                S::xor(n[0], S::xor(side, sign_bit)),
            ];
            let second = [b, S::add(sz, S::mul(S::mul(n[1], n[1]), a)), S::xor(n[1], sign_bit)];
            let (x, y) = (dot::<S>(r, first), dot::<S>(r, second));
            sure = S::and(sure, S::lt(S::splat(1e-12), S::add(S::mul(x, x), S::mul(y, y))));
            // Near enough from here on: everything before this line is exact.
            let (g, _) = turn::<S>(x, y);
            let mut step = S::floor(g);
            let rest = S::sub(g, step);
            let mut clear = S::and(S::lt(S::splat(EDGE), rest), S::lt(rest, S::splat(1.0 - EDGE)));
            if S::signs(S::and(sure, clear)) != 0xff {
                // Opposite to the first axis (box mapping) the edge is at pi, and the rounding of the arc tangent to f32 puts the flip
                // at y = 3.18e-8 |x|: below, the angle is the f32 above pi and the step 64; above, 63.
                let (ax, ay) = (S::andnot(sign_bit, x), S::andnot(sign_bit, y));
                let near = S::and(S::lt(x, zero), S::lt(ay, S::mul(ax, S::splat(1e-3))));
                let before = S::and(near, S::lt(S::mul(ax, S::splat(4e-8)), y));
                let after = S::and(near, S::lt(y, S::mul(ax, S::splat(2.5e-8))));
                step = S::pick(before, S::splat(63.0), S::pick(after, S::splat(64.0), step));
                clear = S::or(clear, S::or(before, after));
            }
            let step = S::and(step, S::lt(step, S::splat(127.0)));
            S::store_codes(p.codes.add(i), step, hand, null);
            let mut ask = S::signs(S::andnot(S::or(S::and(sure, clear), null), S::bits(1 << 31))) & (0xff >> (8 - lanes));
            while ask != 0 {
                doubtful.push(i as u32 + ask.trailing_zeros());
                ask &= ask - 1;
            }
            i += 8;
        }
    }
}

/// Unit length, and whether that was ordinary.
#[inline(always)]
unsafe fn unit<S: Lanes>(a: V3<S>) -> (V3<S>, S::F) {
    // SAFETY: the caller has the instruction set.
    unsafe {
        let d = dot::<S>(a, a);
        (times3::<S>(a, inverse_length::<S>(d)), ordinary::<S>(d))
    }
}
/// `y` in the lanes at corner 1, `z` at corner 2, `x` elsewhere.
#[inline(always)]
unsafe fn by_corner<S: Lanes>(at1: S::F, at2: S::F, x: V3<S>, y: V3<S>, z: V3<S>) -> V3<S> {
    // SAFETY: the caller has the instruction set.
    unsafe {
        [
            S::pick(at2, z[0], S::pick(at1, y[0], x[0])),
            S::pick(at2, z[1], S::pick(at1, y[1], x[1])),
            S::pick(at2, z[2], S::pick(at1, y[2], x[2])),
        ]
    }
}

pub struct Corners<'a> {
    pub records: *const Record,
    /// The face's indices, three per triangle.
    pub indices: *const u16,
    pub mirrored: *const u8,
    pub unmapped: *const u8,
    /// Corner numbers.
    pub list: &'a [u32],
    /// Unit tangent across the normal, then the angle.
    pub tangents: *mut [f32; 4],
    /// Unit bitangent across the normal.
    pub bitangents: *mut [f32; 4],
    /// The tangent times the angle, then 0.
    pub weights: *mut [f32; 4],
    /// The half axes on which it is not clearly (`FAIL_S`, `FAIL_T`).
    pub marks: *mut u32,
}

/// Tangent, bitangent and angle of any corners (those of unmapped triangles are left meaningless).
///
/// # Safety
/// `list` names corners of triangles that are not collapsed, all inside `indices`; the outputs have room for its length rounded up to 8.
#[inline(always)]
unsafe fn corners<S: Lanes>(l: &Corners) {
    // SAFETY: the caller has the instruction set; the corners named are inside `indices`, which name records; the lanes past the end read
    // record 0, which exists since a corner does; the outputs have the room (the caller's word).
    unsafe {
        let one = S::splat(1.0);
        let sign_bit = S::bits(1 << 31);
        let mut i = 0;
        while i < l.list.len() {
            let lanes = (l.list.len() - i).min(8);
            let mut at = [0u16; 24];
            let mut turn = [0u32; 8];
            let mut hands = [0u32; 8];
            let mut healthy = 0;
            for j in 0..lanes {
                let c = l.list[i + j];
                let (t, k) = (c / 3, c % 3);
                let from = l.indices.add(3 * t as usize);
                for m in 0..3 {
                    at[3 * j + m] = *from.add(m);
                }
                turn[j] = k;
                let bit = |set: *const u8| u32::from(*set.add(t as usize / 8) >> (t % 8) & 1);
                hands[j] = bit(l.mirrored) << 31;
                healthy |= (bit(l.unmapped) ^ 1) << j;
            }
            let a = S::records(l.records.cast(), at.as_ptr(), 3);
            let b = S::records(l.records.cast(), at.as_ptr().add(1), 3);
            let c = S::records(l.records.cast(), at.as_ptr().add(2), 3);
            let turn: S::F = S::load(turn.as_ptr().cast());
            let hand = S::load(hands.as_ptr().cast());
            // Lanes at corner 1, at corner 2 (their numbers' low bits, moved to the sign).
            let (at1, at2) = (S::shl::<31>(turn), S::shl::<30>(turn));
            let e1 = sub3::<S>(place::<S>(&b), place::<S>(&a));
            let e2 = sub3::<S>(place::<S>(&c), place::<S>(&a));
            let e3 = sub3::<S>(place::<S>(&c), place::<S>(&b));
            let (du1, dv1, du2, dv2) = (S::sub(b[3], a[3]), S::sub(b[7], a[7]), S::sub(c[3], a[3]), S::sub(c[7], a[7]));
            let s = sub3::<S>(times3::<S>(e1, dv2), times3::<S>(e2, dv1));
            let u = sub3::<S>(times3::<S>(e2, du1), times3::<S>(e1, du2));
            let (ds, du) = (dot::<S>(s, s), dot::<S>(u, u));
            let s = xor3::<S>(times3::<S>(s, inverse_length::<S>(ds)), hand);
            let u = xor3::<S>(times3::<S>(u, inverse_length::<S>(du)), hand);
            let n = by_corner::<S>(at1, at2, normal::<S>(&a), normal::<S>(&b), normal::<S>(&c));
            // The edges to the next and to the previous corner, up to a common sign at corner 2, and one of them at corner 1.
            let e = by_corner::<S>(at1, at2, e1, e3, e2);
            let f = by_corner::<S>(at1, at2, e2, e1, e3);
            let (sb, ok0) = unit::<S>(flat::<S>(s, n));
            let (ub, ok1) = unit::<S>(flat::<S>(u, n));
            let (eb, ok2) = unit::<S>(flat::<S>(e, n));
            let (fb, ok3) = unit::<S>(flat::<S>(f, n));
            let x = S::xor(dot::<S>(eb, fb), S::and(S::andnot(at2, at1), sign_bit));
            let angle = S::acos(S::max(S::min(x, one), S::splat(-1.0)));
            S::store4(l.tangents.add(i), [sb[0], sb[1], sb[2], angle]);
            S::store4(l.bitangents.add(i), [ub[0], ub[1], ub[2], angle]);
            S::store4(
                l.weights.add(i),
                [S::mul(sb[0], angle), S::mul(sb[1], angle), S::mul(sb[2], angle), S::splat(0.0)],
            );
            S::store(l.marks.add(i).cast(), S::or(unclear::<S>(sb, SIDE), unclear::<S>(ub, SIDE + 6)));
            let ok = S::and(
                S::and(ordinary::<S>(ds), ordinary::<S>(du)),
                S::and(S::and(ok0, ok1), S::and(ok2, ok3)),
            );
            let mut ask = !S::signs(ok) & healthy;
            while ask != 0 {
                let j = ask.trailing_zeros() as usize;
                ask &= ask - 1;
                let r = |k: usize| &(*l.records.add(usize::from(at[3 * j + k]))).0;
                let r = [r(0), r(1), r(2)];
                if let Some(h) = exact::derivatives(r) {
                    let (s, t, angle) = exact::corner(r, &h, (l.list[i + j] % 3) as usize);
                    (*l.tangents.add(i + j)) = [s.x, s.y, s.z, angle];
                    (*l.bitangents.add(i + j)) = [t.x, t.y, t.z, angle];
                    (*l.weights.add(i + j)) = [s.x * angle, s.y * angle, s.z * angle, 0.0];
                    (*l.marks.add(i + j)) = FAIL_S | FAIL_T;
                }
            }
            i += 8;
        }
    }
}

/// The angular test of eight members of a fan, from number `from` on, against all `n`: the bits of those that fail with some other one,
/// and for each the sum of the weighted tangents of the members it gets along with, itself included.
///
/// # Safety
/// `axes` (tangents, bitangents, weighted tangents, by component) have `n` numbers each and room for `n` rounded up to 8; `from` is a
/// multiple of 8 below `n`.
#[inline(always)]
unsafe fn cone<S: Lanes>(axes: &[*const f32; 9], n: usize, from: usize, sums: &mut [[f32; 8]; 3]) -> u32 {
    // SAFETY: the caller has the instruction set; `b` is below `n`, and `from + 8` within the room of the lists.
    unsafe {
        let mine: [S::F; 6] = [
            S::load(axes[0].add(from)),
            S::load(axes[1].add(from)),
            S::load(axes[2].add(from)),
            S::load(axes[3].add(from)),
            S::load(axes[4].add(from)),
            S::load(axes[5].add(from)),
        ];
        let limit = S::splat(-1.0);
        let mut sum = [S::splat(0.0); 3];
        let mut all = S::bits(u32::MAX);
        for b in 0..n {
            macro_rules! theirs {
                ($k:expr) => {
                    S::splat(*axes[$k].add(b))
                };
            }
            let ds = dot::<S>([mine[0], mine[1], mine[2]], [theirs!(0), theirs!(1), theirs!(2)]);
            let du = dot::<S>([mine[3], mine[4], mine[5]], [theirs!(3), theirs!(4), theirs!(5)]);
            // A NaN fails.
            let mut along = S::and(S::lt(limit, ds), S::lt(limit, du));
            if b.wrapping_sub(from) < 8 {
                let mut own = [0u32; 8];
                own[b - from] = u32::MAX;
                along = S::or(along, S::load(own.as_ptr().cast()));
            }
            all = S::and(all, along);
            for (k, sum) in sum.iter_mut().enumerate() {
                *sum = S::pick(along, S::add(*sum, theirs!(6 + k)), *sum);
            }
        }
        for (to, sum) in sums.iter_mut().zip(sum) {
            S::store(to.as_mut_ptr(), sum);
        }
        !S::signs(all) & 0xff
    }
}

/// How many slices the longest side of the box is cut into to name the points.
pub const SLICES: usize = 2048;

/// Adds to `out` the places of `x` in `list`, whose length is a multiple of 32.
///
/// # Safety
/// None but the instruction set.
#[inline(always)]
unsafe fn find<S: Lanes>(list: &[u16], x: u16, out: &mut Vec<u32>) {
    for (b, block) in list.as_chunks::<32>().0.iter().enumerate() {
        // SAFETY: the caller has the instruction set.
        let mut found = unsafe { S::equal32(block, x) };
        while found != 0 {
            out.push(32 * b as u32 + found.trailing_zeros());
            found &= found - 1;
        }
    }
}

/// The slice of each record: `(p - low) / side` along an axis, clamped to 0..=1, 0 for a NaN, times `SLICES`.
///
/// # Safety
/// `out` has room for the records rounded up to 8.
#[inline(always)]
unsafe fn slices<S: Lanes>(records: &[Record], (axis, low, side): (usize, f32, f32), out: *mut u16) {
    // SAFETY: the caller has the instruction set; eight records are read only where they are left; `out` has the room (the caller's word).
    unsafe {
        assert!(axis < 3);
        let (low, side) = (S::splat(low), S::splat(side));
        let mut i = 0;
        while i < records.len() {
            let x = if records.len() - i >= 8 {
                S::load_words(records.as_ptr().add(i).cast::<f32>().add(axis).cast(), size_of::<Record>())
            } else {
                let mut last = [0f32; 8];
                last.iter_mut().zip(&records[i..]).for_each(|(l, r)| *l = r.0[axis]);
                S::load(last.as_ptr())
            };
            let q = S::div(S::sub(x, low), side);
            // Both answer the second one for a NaN.
            let q = S::min(S::max(q, S::splat(0.0)), S::splat(1.0));
            let q = S::min(S::mul(q, S::splat(SLICES as f32)), S::splat((SLICES - 1) as f32));
            let mut at = [0u32; 8];
            S::store(at.as_mut_ptr().cast(), S::to_int(q));
            out.add(i).cast::<[u16; 8]>().write_unaligned(at.map(|s| s as u16));
            i += 8;
        }
    }
}

/// One entry per kernel: its body compiled for each instruction set, behind a match.
macro_rules! entries {
    ($($(#[$doc:meta])* $name:ident = $body:ident($($arg:ident: $ty:ty),*) $(-> $out:ty)?;)+) => { $(
        $(#[$doc])*
        ///
        /// # Safety
        /// That of the kernel, and the processor has the instructions of `path`: it comes from [`crate::cpu::path`].
        pub unsafe fn $name(path: Path, $($arg: $ty),*) $(-> $out)? {
            #[cfg(target_arch = "x86_64")]
            #[target_feature(enable = "avx2,fma,bmi1,bmi2,lzcnt,popcnt")]
            unsafe fn avx2($($arg: $ty),*) $(-> $out)? {
                // SAFETY: the caller's.
                unsafe { $body::<Avx2>($($arg),*) }
            }
            #[cfg(target_arch = "x86_64")]
            #[target_feature(enable = "ssse3,sse4.1,popcnt,avx")]
            unsafe fn avx($($arg: $ty),*) $(-> $out)? {
                // SAFETY: the caller's.
                unsafe { $body::<Avx>($($arg),*) }
            }
            match path {
                // SAFETY: the caller's; the processor has the features when it has this path.
                #[cfg(target_arch = "x86_64")]
                Path::Avx2 => unsafe { avx2($($arg),*) },
                // SAFETY: the same.
                #[cfg(target_arch = "x86_64")]
                Path::Avx => unsafe { avx($($arg),*) },
                // SAFETY: the caller's.
                _ => unsafe { $body::<Plain>($($arg),*) },
            }
        }
    )+ };
}
entries! {
    /// See [`load`].
    run_load = load(l: &Load) -> Seen;
    /// See [`slices`].
    run_slices = slices(records: &[Record], along: (usize, f32, f32), out: *mut u16);
    /// See [`near::triangles`].
    run_triangles = near_triangles(f: &mut Triangles);
    /// See [`find`].
    run_find = find(list: &[u16], x: u16, out: &mut Vec<u32>);
    /// See [`near::pack`].
    run_near_pack = near_pack(p: &Pack, doubtful: &mut Vec<u32>);
    /// See [`rings`].
    run_rings = rings(points: *mut Point, count: usize, out: *mut u32, after: *mut u64) -> (usize, bool);
    /// See [`pack`].
    run_pack = pack(p: &Pack, doubtful: &mut Vec<u32>);
    /// See [`corners`].
    run_corners = corners(l: &Corners);
    /// See [`cone`].
    run_cone = cone(axes: &[*const f32; 9], n: usize, from: usize, sums: &mut [[f32; 8]; 3]) -> u32;
    /// See [`Lanes::scan`].
    run_scan = scan(ix: &[u16]) -> (u16, bool);
}
#[inline(always)]
unsafe fn scan<S: Lanes>(ix: &[u16]) -> (u16, bool) {
    // SAFETY: the caller's.
    unsafe { S::scan(ix) }
}
