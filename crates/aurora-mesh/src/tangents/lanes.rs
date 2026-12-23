//! Eight f32 lanes, written once for every processor: each operation rounds like the scalar one, so the lane count and the
//! instruction set never change a byte. Only what has `near` in its name is free to differ, within what it says.

/// What the kernels ask of a processor. A mask is a vector whose lanes are all ones or all zeros.
///
/// # Safety
/// The caller of any function has checked that the processor has the instruction set of the implementation; the pointers
/// are valid for what each function says it touches.
pub trait Lanes: Copy {
    type F: Copy;
    unsafe fn splat(v: f32) -> Self::F;
    unsafe fn bits(v: u32) -> Self::F;
    /// Eight f32 at `p`, any alignment.
    unsafe fn load(p: *const f32) -> Self::F;
    unsafe fn store(p: *mut f32, a: Self::F);
    unsafe fn add(a: Self::F, b: Self::F) -> Self::F;
    unsafe fn sub(a: Self::F, b: Self::F) -> Self::F;
    unsafe fn mul(a: Self::F, b: Self::F) -> Self::F;
    unsafe fn div(a: Self::F, b: Self::F) -> Self::F;
    unsafe fn sqrt(a: Self::F) -> Self::F;
    /// The smaller lane; `b` when one of them is a NaN.
    unsafe fn min(a: Self::F, b: Self::F) -> Self::F;
    /// The greater lane; `b` when one of them is a NaN.
    unsafe fn max(a: Self::F, b: Self::F) -> Self::F;
    unsafe fn floor(a: Self::F) -> Self::F;
    unsafe fn and(a: Self::F, b: Self::F) -> Self::F;
    unsafe fn or(a: Self::F, b: Self::F) -> Self::F;
    unsafe fn xor(a: Self::F, b: Self::F) -> Self::F;
    /// `!a & b`
    unsafe fn andnot(a: Self::F, b: Self::F) -> Self::F;
    unsafe fn lt(a: Self::F, b: Self::F) -> Self::F;
    unsafe fn le(a: Self::F, b: Self::F) -> Self::F;
    unsafe fn eq(a: Self::F, b: Self::F) -> Self::F;
    /// `m ? a : b`
    unsafe fn pick(m: Self::F, a: Self::F, b: Self::F) -> Self::F;
    /// The sign bits, lane 0 first.
    unsafe fn signs(a: Self::F) -> u32;
    /// `a * b + c`, fused or not: only where an error bound covers both.
    unsafe fn near_mul_add(a: Self::F, b: Self::F, c: Self::F) -> Self::F;
    /// `c - a * b`, likewise.
    unsafe fn near_less(a: Self::F, b: Self::F, c: Self::F) -> Self::F;
    /// `a * b - c`, likewise.
    unsafe fn near_minus(a: Self::F, b: Self::F, c: Self::F) -> Self::F;
    /// About `1 / sqrt(a)` for a normal `a`, relative error under 2^-11.
    unsafe fn near_root(a: Self::F) -> Self::F;
    /// About `1 / a` for a normal `a`, relative error under 2^-21.
    unsafe fn near_inverse(a: Self::F) -> Self::F;
    /// The arc cosine of lanes in -1..=1, equal to `(x as f64).acos() as f32`.
    unsafe fn acos(a: Self::F) -> Self::F;
    /// `k / 127` for whole `k` in -128..=127.
    unsafe fn over_127(k: Self::F) -> Self::F;
    // The lanes as 32-bit integers.
    unsafe fn add_int(a: Self::F, b: Self::F) -> Self::F;
    unsafe fn mul_int(a: Self::F, b: Self::F) -> Self::F;
    unsafe fn shr<const N: i32>(a: Self::F) -> Self::F;
    unsafe fn shl<const N: i32>(a: Self::F) -> Self::F;
    unsafe fn sar<const N: i32>(a: Self::F) -> Self::F;
    unsafe fn to_float(a: Self::F) -> Self::F;
    /// Whole lanes in the i32 range to integers.
    unsafe fn to_int(a: Self::F) -> Self::F;
    /// The codes at `p` (8 bytes): one more than the whole number `step` (0 to 126), negated where the sign of `hand` is set, 0 in the
    /// lanes of the mask `null`.
    unsafe fn store_codes(p: *mut i8, step: Self::F, hand: Self::F, null: Self::F);
    /// The places of `x` in the list.
    unsafe fn equal32(list: &[u16; 32], x: u16) -> u32;
    /// The first three bytes at `p`, `p + stride`..., as signed whole numbers of at least -127.
    unsafe fn normals(p: *const u8, stride: usize) -> [Self::F; 3];
    /// For each lane, `mark` and the bits [`side_bits`] of the six numbers `s * k` and `t` (up to 7.4 in absolute value).
    unsafe fn sides(s: [Self::F; 3], k: Self::F, t: [Self::F; 3], mark: Self::F) -> Self::F;
    /// Adds to `at` (16 bytes, aligned) the first three numbers of `term`, puts its bits together with those of the fourth, adds one to
    /// them, and answers what they were.
    unsafe fn add_term(at: *mut [f32; 4], term: *const [f32; 4]) -> u32;
    /// The u32 at `p`, `p + stride` bytes...
    unsafe fn load_words(p: *const u8, stride: usize) -> Self::F;
    /// x, y, z of eight packed triples at `p` (96 bytes).
    unsafe fn load3(p: *const f32) -> [Self::F; 3];
    /// u, v of eight packed pairs at `p` (64 bytes).
    unsafe fn load2(p: *const f32) -> [Self::F; 2];
    /// The four floats at `p`, `p + stride` bytes..., one vector per component.
    unsafe fn load4(p: *const u8, stride: usize) -> [Self::F; 4];
    /// The records `base[at[0]]`, `base[at[step]]`... (32 bytes each), one vector per component.
    unsafe fn records(base: *const [f32; 8], at: *const u16, step: usize) -> [Self::F; 8];
    /// The reverse of `records` for eight packed records at `p` (32-byte aligned).
    unsafe fn store_records(p: *mut [f32; 8], a: [Self::F; 8]);
    /// Eight packed quads at `p` (16-byte aligned).
    unsafe fn store4(p: *mut [f32; 4], a: [Self::F; 4]);
    /// Whether the `n` corners (1..=8) of `slots`, each `next | previous << 16`, form one open or closed ring around point
    /// `v`: every edge held at most once per direction where it is shared, and all the corners linked. `v` is in no slot.
    ///
    /// Then, one byte per corner, the corner after each one (the one whose previous point is its next point), 8 when there is none;
    /// `u64::MAX` when one has several.
    unsafe fn ring(slots: *const [u32; 8], n: usize, v: usize) -> (bool, u64);
    /// The greatest index, and whether each index is at most one more than all those before it (first use in order).
    unsafe fn scan(ix: &[u16]) -> (u16, bool);
}

/// The marks of a number: a bit unless it rounds to 1 or more, another unless it rounds to -1 or less.
pub const fn side_bits(rounded: i32) -> u32 {
    (rounded < 1) as u32 | ((rounded > -1) as u32) << 1
}
/// Where the marks of the first of six numbers go; each other one two bits further.
pub const SIDE: u32 = 4;
/// Added to a number up to 7.4 in absolute value, it leaves the whole number nearest to it, plus 8, in the low four bits.
pub const NIBBLE: f32 = (3 << 22) as f32 + 8.0;
/// [`side_bits`] by these four bits.
pub const NIBBLES: [i8; 16] = {
    let mut t = [3; 16];
    let mut i = 1;
    while i < 16 {
        t[i] = side_bits(i as i32 - 8) as i8;
        i += 1;
    }
    t
};

/// Plain Rust: any processor. The compiler turns most of it into 128-bit vectors.
#[derive(Clone, Copy)]
pub struct Plain;

#[derive(Clone, Copy)]
#[repr(C, align(32))]
pub struct F8(pub [f32; 8]);

#[inline(always)]
fn zip(a: F8, b: F8, f: impl Fn(f32, f32) -> f32) -> F8 {
    let mut r = [0.0; 8];
    for i in 0..8 {
        r[i] = f(a.0[i], b.0[i]);
    }
    F8(r)
}
#[inline(always)]
fn zip_bits(a: F8, b: F8, f: impl Fn(u32, u32) -> u32) -> F8 {
    zip(a, b, |x, y| f32::from_bits(f(x.to_bits(), y.to_bits())))
}
#[inline(always)]
fn each(a: F8, f: impl Fn(f32) -> f32) -> F8 {
    zip(a, a, |x, _| f(x))
}
#[inline(always)]
fn each_bits(a: F8, f: impl Fn(u32) -> u32) -> F8 {
    each(a, |x| f32::from_bits(f(x.to_bits())))
}
#[inline(always)]
fn mask(b: bool) -> f32 {
    f32::from_bits((b as u32).wrapping_neg())
}
#[inline(always)]
fn build(f: impl Fn(usize) -> f32) -> F8 {
    let mut r = [0.0; 8];
    for (i, r) in r.iter_mut().enumerate() {
        *r = f(i);
    }
    F8(r)
}

// SAFETY (every raw read and write below): the caller vouches for the pointers, as the trait asks.
impl Lanes for Plain {
    type F = F8;
    #[inline(always)]
    unsafe fn splat(v: f32) -> F8 {
        F8([v; 8])
    }
    #[inline(always)]
    unsafe fn bits(v: u32) -> F8 {
        F8([f32::from_bits(v); 8])
    }
    #[inline(always)]
    unsafe fn load(p: *const f32) -> F8 {
        // SAFETY: see the impl.
        F8(unsafe { p.cast::<[f32; 8]>().read_unaligned() })
    }
    #[inline(always)]
    unsafe fn store(p: *mut f32, a: F8) {
        // SAFETY: see the impl.
        unsafe { p.cast::<[f32; 8]>().write_unaligned(a.0) }
    }
    #[inline(always)]
    unsafe fn add(a: F8, b: F8) -> F8 {
        zip(a, b, |x, y| x + y)
    }
    #[inline(always)]
    unsafe fn sub(a: F8, b: F8) -> F8 {
        zip(a, b, |x, y| x - y)
    }
    #[inline(always)]
    unsafe fn mul(a: F8, b: F8) -> F8 {
        zip(a, b, |x, y| x * y)
    }
    #[inline(always)]
    unsafe fn div(a: F8, b: F8) -> F8 {
        zip(a, b, |x, y| x / y)
    }
    #[inline(always)]
    unsafe fn sqrt(a: F8) -> F8 {
        each(a, f32::sqrt)
    }
    #[inline(always)]
    unsafe fn min(a: F8, b: F8) -> F8 {
        zip(a, b, |x, y| if x < y { x } else { y })
    }
    #[inline(always)]
    unsafe fn max(a: F8, b: F8) -> F8 {
        zip(a, b, |x, y| if x > y { x } else { y })
    }
    #[inline(always)]
    unsafe fn floor(a: F8) -> F8 {
        each(a, f32::floor)
    }
    #[inline(always)]
    unsafe fn and(a: F8, b: F8) -> F8 {
        zip_bits(a, b, |x, y| x & y)
    }
    #[inline(always)]
    unsafe fn or(a: F8, b: F8) -> F8 {
        zip_bits(a, b, |x, y| x | y)
    }
    #[inline(always)]
    unsafe fn xor(a: F8, b: F8) -> F8 {
        zip_bits(a, b, |x, y| x ^ y)
    }
    #[inline(always)]
    unsafe fn andnot(a: F8, b: F8) -> F8 {
        zip_bits(a, b, |x, y| !x & y)
    }
    #[inline(always)]
    unsafe fn lt(a: F8, b: F8) -> F8 {
        zip(a, b, |x, y| mask(x < y))
    }
    #[inline(always)]
    unsafe fn le(a: F8, b: F8) -> F8 {
        zip(a, b, |x, y| mask(x <= y))
    }
    #[inline(always)]
    unsafe fn eq(a: F8, b: F8) -> F8 {
        zip(a, b, |x, y| mask(x == y))
    }
    #[inline(always)]
    unsafe fn pick(m: F8, a: F8, b: F8) -> F8 {
        build(|i| if m.0[i].to_bits() >> 31 != 0 { a.0[i] } else { b.0[i] })
    }
    #[inline(always)]
    unsafe fn signs(a: F8) -> u32 {
        a.0.iter().enumerate().fold(0, |m, (i, x)| m | (x.to_bits() >> 31) << i)
    }
    #[inline(always)]
    unsafe fn near_mul_add(a: F8, b: F8, c: F8) -> F8 {
        build(|i| a.0[i] * b.0[i] + c.0[i])
    }
    #[inline(always)]
    unsafe fn near_less(a: F8, b: F8, c: F8) -> F8 {
        build(|i| c.0[i] - a.0[i] * b.0[i])
    }
    #[inline(always)]
    unsafe fn near_minus(a: F8, b: F8, c: F8) -> F8 {
        build(|i| a.0[i] * b.0[i] - c.0[i])
    }
    #[inline(always)]
    unsafe fn near_root(a: F8) -> F8 {
        each(a, |x| 1.0 / x.sqrt())
    }
    #[inline(always)]
    unsafe fn near_inverse(a: F8) -> F8 {
        each(a, |x| 1.0 / x)
    }
    #[inline(always)]
    unsafe fn acos(a: F8) -> F8 {
        each(a, |x| f64::from(x).acos() as f32)
    }
    #[inline(always)]
    unsafe fn over_127(k: F8) -> F8 {
        each(k, |x| x / 127.0)
    }
    #[inline(always)]
    unsafe fn add_int(a: F8, b: F8) -> F8 {
        zip_bits(a, b, u32::wrapping_add)
    }
    #[inline(always)]
    unsafe fn mul_int(a: F8, b: F8) -> F8 {
        zip_bits(a, b, u32::wrapping_mul)
    }
    #[inline(always)]
    unsafe fn shr<const N: i32>(a: F8) -> F8 {
        each_bits(a, |x| x >> N)
    }
    #[inline(always)]
    unsafe fn shl<const N: i32>(a: F8) -> F8 {
        each_bits(a, |x| x << N)
    }
    #[inline(always)]
    unsafe fn sar<const N: i32>(a: F8) -> F8 {
        each_bits(a, |x| ((x as i32) >> N) as u32)
    }
    #[inline(always)]
    unsafe fn to_float(a: F8) -> F8 {
        each(a, |x| x.to_bits() as i32 as f32)
    }
    #[inline(always)]
    unsafe fn to_int(a: F8) -> F8 {
        each(a, |x| f32::from_bits(x as i32 as u32))
    }
    #[inline(always)]
    unsafe fn store_codes(p: *mut i8, step: F8, hand: F8, null: F8) {
        let mut codes = [0i8; 8];
        for (i, c) in codes.iter_mut().enumerate() {
            let code = step.0[i] as i8 + 1;
            let code = if hand.0[i].is_sign_negative() { -code } else { code };
            *c = if null.0[i].to_bits() != 0 { 0 } else { code };
        }
        // SAFETY: see the impl.
        unsafe { p.cast::<[i8; 8]>().write_unaligned(codes) }
    }
    #[inline(always)]
    unsafe fn equal32(list: &[u16; 32], x: u16) -> u32 {
        (0..32).fold(0, |m, i| m | u32::from(list[i] == x) << i)
    }
    #[inline(always)]
    unsafe fn normals(p: *const u8, stride: usize) -> [F8; 3] {
        // SAFETY: see the impl.
        [0, 1, 2].map(|k| build(|i| f32::from(unsafe { *p.add(i * stride + k).cast::<i8>() }.max(-127))))
    }
    #[inline(always)]
    unsafe fn sides(s: [F8; 3], k: F8, t: [F8; 3], mark: F8) -> F8 {
        build(|i| {
            let six = [
                s[0].0[i] * k.0[i],
                s[1].0[i] * k.0[i],
                s[2].0[i] * k.0[i],
                t[0].0[i],
                t[1].0[i],
                t[2].0[i],
            ];
            let bits = |x: f32| NIBBLES[((x + NIBBLE).to_bits() & 15) as usize] as u32;
            let marks = six
                .into_iter()
                .enumerate()
                .fold(0, |m, (j, x)| m | bits(x) << (SIDE + 2 * j as u32));
            f32::from_bits(marks | mark.0[i].to_bits())
        })
    }
    #[inline(always)]
    unsafe fn add_term(at: *mut [f32; 4], term: *const [f32; 4]) -> u32 {
        // SAFETY: see the impl.
        let (a, b) = unsafe { (&mut *at, &*term) };
        let was = a[3].to_bits();
        *a = [a[0] + b[0], a[1] + b[1], a[2] + b[2], f32::from_bits((was | b[3].to_bits()) + 1)];
        was
    }
    #[inline(always)]
    unsafe fn load_words(p: *const u8, stride: usize) -> F8 {
        // SAFETY: see the impl.
        build(|i| unsafe { p.add(i * stride).cast::<f32>().read_unaligned() })
    }
    #[inline(always)]
    unsafe fn load3(p: *const f32) -> [F8; 3] {
        // SAFETY: see the impl.
        [0, 1, 2].map(|k| build(|i| unsafe { *p.add(3 * i + k) }))
    }
    #[inline(always)]
    unsafe fn load2(p: *const f32) -> [F8; 2] {
        // SAFETY: see the impl.
        [0, 1].map(|k| build(|i| unsafe { *p.add(2 * i + k) }))
    }
    #[inline(always)]
    unsafe fn load4(p: *const u8, stride: usize) -> [F8; 4] {
        // SAFETY: see the impl.
        [0, 1, 2, 3].map(|k| build(|i| unsafe { *p.add(i * stride).cast::<f32>().add(k) }))
    }
    #[inline(always)]
    unsafe fn records(base: *const [f32; 8], at: *const u16, step: usize) -> [F8; 8] {
        // SAFETY: see the impl.
        [0, 1, 2, 3, 4, 5, 6, 7].map(|k| build(|i| unsafe { (*base.add(usize::from(*at.add(i * step))))[k] }))
    }
    #[inline(always)]
    unsafe fn store_records(p: *mut [f32; 8], a: [F8; 8]) {
        for i in 0..8 {
            // SAFETY: see the impl.
            unsafe { *p.add(i) = a.map(|c| c.0[i]) }
        }
    }
    #[inline(always)]
    unsafe fn store4(p: *mut [f32; 4], a: [F8; 4]) {
        for i in 0..8 {
            // SAFETY: see the impl.
            unsafe { *p.add(i) = a.map(|c| c.0[i]) }
        }
    }
    #[inline(always)]
    unsafe fn ring(slots: *const [u32; 8], n: usize, _v: usize) -> (bool, u64) {
        // SAFETY: see the impl.
        let s = unsafe { &(&*slots)[..n] };
        // after[i]: the corner whose previous point is the next point of corner i.
        let (mut after, mut ends) = ([8usize; 8], 0);
        for (i, a) in s.iter().enumerate() {
            let mut hits = 0;
            for (j, b) in s.iter().enumerate() {
                if b >> 16 == a & 0xffff {
                    after[i] = j;
                    hits += 1;
                }
            }
            if hits > 1 {
                return (false, u64::MAX);
            }
            ends += usize::from(hits == 0);
        }
        // A walk that sees all the corners is a path (it stops at the only end), or a cycle when it comes back to its start.
        let whole = (0..n).any(|start| {
            let (mut at, mut seen) = (start, 0);
            loop {
                seen |= 1 << at;
                at = after[at];
                if at == 8 || seen >> at & 1 != 0 {
                    return seen == (1usize << n) - 1 && if at == 8 { ends == 1 } else { at == start };
                }
            }
        });
        (whole, u64::from_le_bytes(after.map(|a| a as u8)))
    }
    #[inline(always)]
    unsafe fn scan(ix: &[u16]) -> (u16, bool) {
        let (mut top, mut fits, mut limit) = (0, true, 0u16);
        for &i in ix {
            fits &= i <= limit;
            limit = limit.max(i.saturating_add(1));
            top = top.max(i);
        }
        (top, fits)
    }
}
