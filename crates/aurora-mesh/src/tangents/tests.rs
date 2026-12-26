//! The kernels against their plain definitions: every input where there are few enough, many of the difficult ones elsewhere.
use super::kernels::{self, Pack};
#[cfg(target_arch = "x86_64")]
use super::lanes::F8;
use super::lanes::{Lanes, Plain};
use super::{Scratch, Vec3, exact, generate};
use crate::MeshFace;
use crate::cpu::{PATHS, Path};

/// A small generator of the xorshift family, enough to vary tests.
struct Rng(u64);
impl Rng {
    fn draw(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        ((self.draw() >> 32) as usize * n) >> 32
    }
    fn unit(&mut self) -> f32 {
        (self.draw() >> 40) as f32 / (1u64 << 24) as f32
    }
    fn chance(&mut self, p: f32) -> bool {
        self.unit() < p
    }
}

/// Runs `part(i)` for the numbers below `parts`, four at a time.
fn four(parts: u32, part: impl Fn(u32) + Sync) {
    let next = std::sync::atomic::AtomicU32::new(0);
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if i >= parts {
                        break;
                    }
                    part(i);
                }
            });
        }
    });
}

#[cfg(target_arch = "x86_64")]
macro_rules! fast {
    ($name:ident, $module:ident, $lanes:ident, $features:literal) => {
        mod $name {
            use super::super::lanes::Lanes;
            use super::super::$module::$lanes;
            use super::*;

            /// How many of the 2^20 numbers from `from` on have another arc cosine than the rule's.
            #[target_feature(enable = $features)]
            fn wrong_acos(from: u32) -> u32 {
                let mut wrong = 0;
                for i in (0..1 << 20).step_by(8) {
                    let x: [f32; 8] = std::array::from_fn(|l| f32::from_bits(from + i + l as u32));
                    // Past 1 there is nothing to compare.
                    let x = x.map(|x| if x.abs() <= 1.0 { x } else { x.signum() });
                    let mut r = [0f32; 8];
                    // SAFETY: the features are those of this function; the arrays have eight lanes.
                    unsafe { $lanes::store(r.as_mut_ptr(), $lanes::acos($lanes::load(x.as_ptr()))) };
                    wrong += x
                        .iter()
                        .zip(r)
                        .filter(|(x, r)| (f64::from(**x).acos() as f32).to_bits() != r.to_bits())
                        .count() as u32;
                }
                wrong
            }

            #[test]
            fn acos_of_every_number() {
                if !Path::$lanes.supported() {
                    return;
                }
                let blocks = (1f32.to_bits() >> 20) + 1;
                // One block in 32 by default, an odd step so that both signs and every exponent have theirs.
                let step = if cfg!(debug_assertions) { 31 } else { 1 };
                four((2 * blocks).div_ceil(step), |i| {
                    let i = i * step;
                    let from = ((i % blocks) << 20) | (i / blocks) << 31;
                    // SAFETY: `supported` has said so.
                    assert_eq!(unsafe { wrong_acos(from) }, 0, "from {from:#x}");
                });
            }

            #[test]
            fn division_by_127_of_every_byte() {
                #[target_feature(enable = $features)]
                fn all() {
                    for k in -128..=127 {
                        let mut r = [0f32; 8];
                        // SAFETY: as above.
                        unsafe { $lanes::store(r.as_mut_ptr(), $lanes::over_127($lanes::splat(k as f32))) };
                        assert_eq!(r[0].to_bits(), (k as f32 / 127.0).to_bits());
                    }
                }
                if Path::$lanes.supported() {
                    // SAFETY: `supported` has said so.
                    unsafe { all() }
                }
            }

            #[test]
            fn rings_and_scans_like_the_plain_ones() {
                #[target_feature(enable = $features)]
                fn ring(slots: &Slots, n: usize) -> (bool, u64) {
                    // SAFETY: the slots are aligned, n is in 1..=8.
                    unsafe { $lanes::ring(&slots.0, n, 0) }
                }
                #[target_feature(enable = $features)]
                fn scan(ix: &[u16]) -> (u16, bool) {
                    // SAFETY: a slice is valid.
                    unsafe { $lanes::scan(ix) }
                }
                if !Path::$lanes.supported() {
                    return;
                }
                let mut r = Rng(77);
                let mut whole = 0;
                for _ in 0..4_000_000 {
                    let slots = slots(&mut r);
                    let n = 1 + r.below(8);
                    // SAFETY: `supported` has said so; n is in 1..=8.
                    let (a, b) = unsafe { (ring(&slots, n), Plain::ring(&slots.0, n, 0)) };
                    assert_eq!(a, b, "{slots:x?} {n}");
                    whole += usize::from(a.0);
                }
                assert!(whole > 100_000, "{whole}");
                for _ in 0..200_000 {
                    let ix = numbers(&mut r);
                    // SAFETY: as above.
                    let (a, b) = unsafe { (scan(&ix), Plain::scan(&ix)) };
                    assert_eq!(a, b, "{ix:?}");
                }
            }
        }
    };
}
#[cfg(target_arch = "x86_64")]
fast!(with_avx2, avx2, Avx2, "avx2,fma,bmi1,popcnt");
#[cfg(target_arch = "x86_64")]
fast!(with_avx, avx, Avx, "avx,popcnt");

#[repr(C, align(32))]
#[derive(Debug)]
struct Slots([u32; 8]);
/// The slots of a point: often a ring in some order, damaged or not; sometimes anything.
fn slots(r: &mut Rng) -> Slots {
    let n = 1 + r.below(8);
    let names = 1 + r.below(12);
    let mut s: [u32; 8] = std::array::from_fn(|i| {
        let next = |k: usize| 100 + if k == n { 0 } else { k as u32 };
        if i < n {
            next(i + 1) | next(i) << 16
        } else {
            // Never the point itself, which is 0 here.
            r.draw() as u32 | 0x1_0001
        }
    });
    if r.chance(0.3) {
        s[n - 1] = 200 | s[n - 1] & 0xffff_0000;
    }
    for i in (1..n).rev() {
        s.swap(i, r.below(i + 1));
    }
    if r.chance(0.3) {
        s[r.below(8)] = (1 + r.below(names) as u32) | (1 + r.below(names) as u32) << 16;
    }
    if r.chance(0.2) {
        s = std::array::from_fn(|_| (1 + r.below(names) as u32) | (1 + r.below(names) as u32) << 16);
    }
    Slots(s)
}
/// Indices nearly in the order of first use.
#[cfg(target_arch = "x86_64")]
fn numbers(r: &mut Rng) -> Vec<u16> {
    let (n, start) = (r.below(100), if r.chance(0.002) { 65_500 } else { 0 });
    let mut top = 0;
    let mut v: Vec<u16> = (0..n)
        .map(|_| {
            let x = if r.chance(0.5) { top } else { r.below(top + 1) };
            top = top.max((x + 1).min(65_535));
            x as u16
        })
        .collect();
    if start > 0 {
        v.iter_mut().for_each(|x| *x = x.saturating_add(start));
        v.splice(0..0, 0..start);
    }
    if n > 0 && r.chance(0.3) {
        let i = r.below(v.len());
        v[i] = v[i].saturating_add(r.below(3) as u16);
    }
    v
}

/// What the plain ring says, against a walk by names.
#[test]
fn plain_ring_like_its_definition() {
    let mut r = Rng(5);
    for _ in 0..1_000_000 {
        let s = slots(&mut r);
        let n = 1 + r.below(8);
        let s8 = &s.0[..n];
        let after = |i: usize| (0..n).filter(|&j| s8[j] >> 16 == s8[i] & 0xffff).collect::<Vec<_>>();
        let once = (0..n).all(|i| after(i).len() < 2);
        // One path or one cycle: from some corner, following the names meets every corner once.
        let whole = once
            && (0..n).any(|start| {
                let mut met = vec![start];
                while let Some(&next) = after(met[met.len() - 1]).first() {
                    if met.contains(&next) {
                        return next == start && met.len() == n;
                    }
                    met.push(next);
                }
                met.len() == n
            });
        // SAFETY: the array is valid; n is in 1..=8.
        let (got, order) = unsafe { Plain::ring(&s.0, n, 0) };
        assert_eq!(got, whole, "{s:x?} {n}");
        if once {
            let order = order.to_le_bytes();
            assert!((0..n).all(|i| usize::from(order[i]) == after(i).first().copied().unwrap_or(8)));
        } else {
            assert_eq!(order, u64::MAX);
        }
    }
}

/// The approximate angle of the codes against the true one, for every quotient the arc tangent can meet: well under the margin.
#[test]
fn error_of_the_approximate_angle() {
    let c = kernels::ATAN;
    let steps = 127.0 / core::f64::consts::TAU;
    let error = |fused: bool, q: f32| {
        let f = |a: f32, b: f32, c: f32| if fused { a.mul_add(b, c) } else { a * b + c };
        let q2 = q * q;
        let q4 = q2 * q2;
        let (high, mid, base) = (f(f(c[6], q2, c[5]), q2, c[4]), f(c[3], q2, c[2]), f(c[1], q2, c[0]));
        (f64::from(q * f(f(high, q4, mid), q4, base)) - f64::from(q).atan() * steps).abs()
    };
    let worst = std::sync::Mutex::new(0f64);
    // Every f32 from 2^-7 to 1, one in 1,024 below.
    let (from, to) = ((1.0f32 / 128.0).to_bits() >> 16, 1f32.to_bits() >> 16);
    four(to, |block| {
        let step = if block < from { 1024 } else { 1 };
        let worst_here = (0..1u32 << 16)
            .step_by(step)
            .map(|i| f32::from_bits(block << 16 | i))
            .fold(0f64, |w, q| w.max(error(true, q)).max(error(false, q)));
        let mut w = worst.lock().unwrap();
        *w = w.max(worst_here);
    });
    let worst = worst.into_inner().unwrap();
    // The rest of the margin is for the quotient (relative error 2^-21: 1e-5 steps), and the f32 roundings of the rule and of the
    // lanes, 2^-18 each around 127 steps.
    println!("worst error of the angle: {worst:e} steps");
    assert!(worst < 0.2 * f64::from(kernels::EDGE), "{worst}");
}

/// Eight triangles with their own points, among them thin ones, flat corners, normals next to an edge, uvs that nearly vanish.
fn eight(r: &mut Rng) -> [kernels::Record; 24] {
    let mut out = [kernels::Record::default(); 24];
    let size = 10f32.powi(r.below(9) as i32 - 4);
    let far = if r.chance(0.3) { size * 10f32.powi(r.below(4) as i32) } else { 0.0 };
    let any = |r: &mut Rng| Vec3::new(r.unit() - 0.5, r.unit() - 0.5, r.unit() - 0.5);
    for t in out.as_chunks_mut::<3>().0 {
        let mut p = [any(r), any(r), any(r)];
        let small = 10f32.powi(-(r.below(7) as i32));
        match r.below(5) {
            // A corner nearly flat, or nearly null.
            0 => p[2] = p[0].lerp(p[1], r.unit() * 3.0 - 1.0) + any(r) * small,
            1 => p[2] = p[0] + any(r) * small,
            _ => {}
        }
        let face = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or(Vec3::Z);
        let normals = [0, 1, 2].map(|k| match r.below(4) {
            0 => any(r),
            1 => (p[(k + 1) % 3] - p[k]) + any(r) * 10f32.powi(-(r.below(5) as i32)),
            _ => face + any(r) * r.unit(),
        });
        let thin = if r.chance(0.2) { 10f32.powi(-(r.below(7) as i32)) } else { 1.0 };
        for (k, out) in t.iter_mut().enumerate() {
            let q = p[k] * size + Vec3::splat(far);
            let n = exact::unit_or(normals[k], Vec3::ZERO);
            out.0 = [q.x, q.y, q.z, r.unit() * 2.0, n.x, n.y, n.z, r.unit() * thin];
        }
    }
    out
}

/// The proof at the head of `near`, tried: no corner is farther from the rule's than its marks say.
#[test]
fn corners_within_their_bound() {
    for path in all_paths() {
        let mut r = Rng(0x51ed_270b);
        let (mut worst, mut turned, mut told, mut all) = (0f64, 0f64, 0, 0);
        for _ in 0..if cfg!(debug_assertions) { 20_000 } else { 200_000 } {
            let records = eight(&mut r);
            let corners: [u16; 24] = std::array::from_fn(|i| i as u16);
            let mut points = [kernels::Point::default(); 24];
            let mut seats = [[0; 8]; 24];
            let (mut sets, mut lists) = ([[0u8; 2]; 3], [vec![], vec![]]);
            let [mirrored, unmapped, collapsed] = &mut sets;
            let [unmapped_list, collapsed_list] = &mut lists;
            let mut f = kernels::Triangles {
                records: records.as_ptr(),
                points: points.as_mut_ptr(),
                used: 24,
                seats: seats.as_mut_ptr(),
                more: &mut vec![],
                corners: corners.as_ptr(),
                count: 8,
                mirrored: mirrored.as_mut_ptr(),
                unmapped: unmapped.as_mut_ptr(),
                collapsed: collapsed.as_mut_ptr(),
                batch: &mut Default::default(),
                unmapped_list,
                collapsed_list,
            };
            // SAFETY: the corners name the 24 records, points and seats; the sets have two bytes for eight triangles; `path` is supported.
            unsafe { kernels::run_triangles(path, &mut f) };
            for (t, records) in records.as_chunks::<3>().0.iter().enumerate() {
                let three = [&records[0].0, &records[1].0, &records[2].0];
                let healthy = exact::derivatives(three).filter(|_| collapsed[0] >> t & 1 == 0);
                assert_eq!(healthy.is_none(), (unmapped[0] | collapsed[0]) >> t & 1 != 0);
                let Some(healthy) = healthy else { continue };
                assert_eq!(healthy.mirrored, mirrored[0] >> t & 1 != 0);
                for k in 0..3 {
                    let p = &points[3 * t + k];
                    all += 1;
                    let Some(bound) = super::near::bound(p.state) else { continue };
                    if !p.sum.iter().all(|x| x.is_finite()) {
                        continue;
                    }
                    told += 1;
                    let (s, _, angle) = exact::corner(three, &healthy, k);
                    let near = p.sum.map(f64::from);
                    let rule = [s[0], s[1], s[2]].map(|x| 2.0 * f64::from(x) * f64::from(angle));
                    let length = |a: [f64; 3]| a.iter().map(|x| x * x).sum::<f64>().sqrt();
                    let apart = |a: [f64; 3], b: [f64; 3]| length([a[0] - b[0], a[1] - b[1], a[2] - b[2]]);
                    let off = apart(near, rule);
                    if bound < 0.5 * length(near) {
                        let turn = apart(near.map(|x| x / length(near)), rule.map(|x| x / length(rule)));
                        let most = super::near::turn_of(p.state);
                        turned = turned.max(turn / most);
                        assert!(turn <= most, "{path:?}: turned by {turn:e}, over {most:e}, {three:?} corner {k}");
                    }
                    worst = worst.max(off / bound);
                    assert!(off <= bound, "{path:?}: {off:e} over {bound:e}, {three:?} corner {k}");
                }
            }
        }
        println!("{path:?}: at most {worst:.3} of the bound, {turned:.3} of the turn, {told} corners of {all} have one");
        assert!(told * 10 > all * 6);
    }
}

/// Codes from the lanes, those they doubt redone by the rule, as [`super::generate`] does. Answers how many they doubt.
fn packed(path: Path, sums: &[[f32; 4]], normals: &[[i8; 4]], scale: Vec3, bind: Option<&glam::Mat4>) -> (Vec<i8>, usize) {
    assert!(sums.len().is_multiple_of(8) && normals.len() == sums.len());
    let mut codes = vec![0i8; sums.len()];
    let mut doubtful = vec![];
    let pack = Pack {
        sums: sums.as_ptr().cast(),
        sum_stride: 16,
        normals: normals.as_ptr().cast(),
        normal_stride: 4,
        count: sums.len(),
        scale,
        bind,
        codes: codes.as_mut_ptr(),
    };
    // SAFETY: the arrays have one length, a multiple of 8; `path` is the processor's or the plain one.
    unsafe { kernels::run_pack(path, &pack, &mut doubtful) };
    for &i in &doubtful {
        let (i, s) = (i as usize, sums[i as usize]);
        codes[i] = exact::code(normals[i], Vec3::new(s[0], s[1], s[2]), s[3] < 0.0, scale, bind);
    }
    (codes, doubtful.len())
}

#[test]
fn half_turn_uses_the_vertex_packers_rounding() {
    let normal = [0, 0, 127, 0];
    let offsets = [0.0, -0.0, 1e-8, -1e-8, 2.4e-8, 3.2e-8, 4.1e-8, -4.1e-8];
    for hand in [1.0, -1.0] {
        let sums = offsets.map(|y| [-1.0, y, 0.0, hand]);
        let expected = offsets.map(|y| crate::vertex::pack_tangent(normal, [-1.0, y, 0.0], hand));
        for path in all_paths() {
            let (codes, doubtful) = packed(path, &sums, &[normal; 8], Vec3::ONE, None);
            assert_eq!(doubtful, sums.len(), "{path:?}");
            assert_eq!(codes, expected, "{path:?}, hand {hand}");
        }
    }
}

#[test]
fn codes_like_the_rule() {
    four(if cfg!(debug_assertions) { 8 } else { 64 }, |seed| {
        let mut r = Rng(u64::from(seed) * 0x9e37_79b9 + 1);
        let (mut doubts, mut total) = (0, 0);
        for round in 0..40 {
            let n = 8 * 1024;
            let normals: Vec<[i8; 4]> = (0..n)
                .map(|_| match round % 4 {
                    0 => [0, 0, 127, 0],
                    1 => [[0, 0, -127, 9], [127, 0, 0, 0], [0, -127, 0, 0], [0, 0, 0, 5]][r.below(4)],
                    _ => (r.draw() as u32).to_le_bytes().map(|b| b as i8),
                })
                .collect();
            let sums: Vec<[f32; 4]> = normals
                .iter()
                .map(|q| {
                    // A direction in the normal's own frame, close to the edge between two codes (half steps of 1/127 turn), in units of
                    // the last place or in thousandths of a step.
                    let near = match round / 4 % 3 {
                        0 => (r.unit() - 0.5) * 6e-4,
                        1 => (r.unit() - 0.5) * 1e-5,
                        _ => r.unit(),
                    };
                    let edge = f64::from(r.below(127) as u32) + 0.5 + f64::from(near);
                    let (y, x) = (edge / 127.0 * core::f64::consts::TAU).sin_cos();
                    let q = [0, 1, 2].map(|k| (f32::from(q[k]) / 127.0).max(-1.0));
                    let l = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt();
                    let n = q.map(|c| f64::from(c / l));
                    let z = if n[2] >= 0.0 { 1.0 } else { -1.0 };
                    let a = -1.0 / (z + n[2]);
                    let b = n[0] * n[1] * a;
                    let (e, f) = ([1.0 + z * n[0] * n[0] * a, z * b, -z * n[0]], [b, z + n[1] * n[1] * a, -n[1]]);
                    let length = 2f64.powi(r.below(20) as i32 - 10) * (1.0 + f64::from(r.unit()));
                    let s = [0, 1, 2].map(|k| ((e[k] * x + f[k] * y) * length) as f32);
                    let s = if s.iter().any(|c| c.is_nan()) { [1.0, 2.0, 3.0] } else { s };
                    [s[0], s[1], s[2], if r.chance(0.5) { 1.0 } else { -1.0 }]
                })
                .collect();
            let m = glam::Mat4::from_rotation_y(r.unit() * 6.0);
            let (scale, bind) = match round % 5 {
                3 => (Vec3::new(0.3 + r.unit(), 0.3 + r.unit(), 0.3 + r.unit()), None),
                4 => (Vec3::ONE, Some(&m)),
                _ => (Vec3::ONE, None),
            };
            for path in all_paths() {
                let (codes, doubt) = packed(path, &sums, &normals, scale, bind);
                doubts += doubt;
                total += n;
                for i in 0..n {
                    let s = sums[i];
                    let truth = exact::code(normals[i], Vec3::new(s[0], s[1], s[2]), s[3] < 0.0, scale, bind);
                    assert_eq!(codes[i], truth, "{path:?} {:?} {s:?} {scale} {bind:?}", normals[i]);
                }
            }
        }
        // Far from the edges the lanes decide alone.
        assert!(doubts * 3 < total * 2, "{doubts} of {total}");
    });
}

/// Every path this processor has.
fn all_paths() -> impl Iterator<Item = Path> {
    PATHS.into_iter().filter(|p| p.supported())
}

/// The operations of `S` on two vectors against the plain ones.
///
/// # Safety
/// The processor has the instructions of `S`.
#[cfg(target_arch = "x86_64")]
#[inline(always)]
unsafe fn check_lanes<S: Lanes>(a: F8, b: F8) {
    type Two<F> = unsafe fn(F, F) -> F;
    // SAFETY: the instructions are there, the arrays have eight lanes.
    unsafe {
        let (x, y) = (S::load(a.0.as_ptr()), S::load(b.0.as_ptr()));
        let same = |name: &str, r: S::F, p: F8| {
            let mut lanes = [0f32; 8];
            S::store(lanes.as_mut_ptr(), r);
            for i in 0..8 {
                let (r, p) = (lanes[i], p.0[i]);
                assert!(
                    r.to_bits() == p.to_bits() || r.is_nan() && p.is_nan(),
                    "{name} of {} and {}",
                    a.0[i],
                    b.0[i]
                );
            }
        };
        macro_rules! same {
            ($($f:ident),+) => { $({
                let (f, p): (Two<S::F>, Two<F8>) = (S::$f, Plain::$f);
                same(stringify!($f), f(x, y), p(a, b));
            })+ };
        }
        same!(add, sub, mul, div, min, max, and, or, xor, andnot, lt, le, eq, add_int, mul_int);
        same("floor", S::floor(x), Plain::floor(a));
        same("sqrt", S::sqrt(x), Plain::sqrt(a));
        same("shr", S::shr::<7>(x), Plain::shr::<7>(a));
        same("shl", S::shl::<7>(x), Plain::shl::<7>(a));
        same("sar", S::sar::<7>(x), Plain::sar::<7>(a));
        same("pick", S::pick(x, x, y), Plain::pick(a, a, b));
        same("to_float", S::to_float(x), Plain::to_float(a));
        assert_eq!(S::signs(x), Plain::signs(a));
    }
}

/// The other lanes, on numbers of every kind.
#[cfg(target_arch = "x86_64")]
#[test]
fn lanes_like_the_plain_ones() {
    #[target_feature(enable = "avx2,fma,bmi1,popcnt")]
    fn avx2(a: F8, b: F8) {
        // SAFETY: the features are those of this function.
        unsafe { check_lanes::<super::avx2::Avx2>(a, b) }
    }
    #[target_feature(enable = "avx,popcnt")]
    fn avx(a: F8, b: F8) {
        // SAFETY: the features are those of this function.
        unsafe { check_lanes::<super::avx::Avx>(a, b) }
    }
    let mut r = Rng(3);
    let special = [
        0.0,
        -0.0,
        1.0,
        -1.0,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::NAN,
        f32::MIN_POSITIVE,
        1e-45,
    ];
    for _ in 0..500_000 {
        let mut any = || {
            F8(std::array::from_fn(|_| {
                if r.chance(0.2) {
                    special[r.below(9)]
                } else {
                    f32::from_bits(r.draw() as u32)
                }
            }))
        };
        let (a, b) = (any(), any());
        // SAFETY: `supported` has said so.
        unsafe {
            if Path::Avx2.supported() {
                avx2(a, b);
            }
            if Path::Avx.supported() {
                avx(a, b);
            }
        }
    }
}

/// Large faces of each kind, each making other tables grow: what a thread keeps after them stays small, and a small face finds it warm.
#[test]
fn large_faces_give_their_memory_back() {
    let mut r = Rng(0x5eed);
    let mut face = |vertices: usize, triangles: usize, kind: u32| {
        let mut f = MeshFace::default();
        for i in 0..vertices {
            let (x, y) = ((i % 256) as f32, (i / 256) as f32);
            f.positions.push([x, y, r.unit()]);
            f.normals.push([0.0, 0.0, 1.0]);
            f.uvs.push([x * 0.1 + r.unit() * 0.02, y * 0.1]);
        }
        for i in 0..triangles {
            f.indices.extend(match kind {
                // sheet, loose triangles, both sides of loose triangles, anything
                0 => [i / 2, i / 2 + 1 + 255 * (i % 2), i / 2 + 256 + i % 2].map(|v| (v % vertices) as u16),
                1 => [3 * i, 3 * i + 1, 3 * i + 2].map(|v| (v % vertices) as u16),
                2 => [3 * (i / 2), 3 * (i / 2) + 1 + i % 2, 3 * (i / 2) + 2 - i % 2].map(|v| (v % vertices) as u16),
                _ => std::array::from_fn(|_| r.below(vertices) as u16),
            });
        }
        f
    };
    let mut s = Scratch::default();
    let mut most = 0;
    for (vertices, triangles, kind) in [
        (17_000, 32_000, 0),
        (60_000, 20_000, 1),
        (48_000, 32_000, 2),
        (30_000, 32_000, 3),
        (2_000, 32_000, 3),
    ] {
        let f = face(vertices, triangles, kind);
        let mut v = crate::vertices::vertices(&f, None, &mut Vec3::MAX.clone(), &mut Vec3::MIN.clone()).expect("a face");
        let _ = generate(&f, &mut v, None, &mut s);
        most = most.max(s.held());
        s.trim(&f);
        assert!(s.held() <= Scratch::KEPT, "{kind}: {}", s.held());
    }
    assert!(most > 2 * Scratch::KEPT, "{most}");
    let f = face(600, 900, 0);
    let mut v = crate::vertices::vertices(&f, None, &mut Vec3::MAX.clone(), &mut Vec3::MIN.clone()).expect("a face");
    let _ = generate(&f, &mut v, None, &mut s);
    let before = s.held();
    s.trim(&f);
    assert_eq!(s.held(), before);
}
