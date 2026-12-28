//! Portable four-wide math in the original triangle order. On x86-64
//! AVX also lets a group of four double-precision angles fit a register.

use super::{Basis, Mesh, NONE, Sample, Triangle, UNSET, next, plane, prev, unit};
use glam::{Mat4, Vec3, Vec4};

#[derive(Clone, Copy)]
pub(super) struct Bundle {
    pub(super) x: Vec4,
    pub(super) y: Vec4,
    pub(super) z: Vec4,
}
impl Bundle {
    // Load both texture coordinates and both vectors together.
    // This keeps UV gathers out of the three per-corner projections.
    #[inline(always)]
    pub(super) fn read(points: &[super::Point], [a, b, c, d]: [usize; 4], offset: usize) -> (Bundle, Bundle, Vec4, Vec4) {
        let [a, b, c, d] = [points[a + offset], points[b + offset], points[c + offset], points[d + offset]];
        let uv = |k: usize| Vec4::new(a.uv[k], b.uv[k], c.uv[k], d.uv[k]);
        (
            Bundle::gather([a.xyz, b.xyz, c.xyz, d.xyz]),
            Bundle::gather([a.n, b.n, c.n, d.n]),
            uv(0),
            uv(1),
        )
    }

    // Four bits per signed component, one for each triangle. A fan
    // can use the common sum when each tangent has the same signed
    // component above D, and likewise for the bitangents. Two such
    // vectors of squared length <= 1.00001 have dot >= 2*D² - 1.00001,
    // leaving a wide margin above -1 even after f32 rounding. Normalizing
    // the projected bitangent also preserves that margin. When this
    // sufficient condition fails, compare the actual directions instead.
    #[inline(always)]
    fn signs(v: Self) -> u32 {
        const D: f32 = 1.0 / 64.0;
        v.x.cmpgt(Vec4::splat(D)).bitmask()
            | (v.x.cmplt(Vec4::splat(-D)).bitmask() << 4)
            | (v.y.cmpgt(Vec4::splat(D)).bitmask() << 8)
            | (v.y.cmplt(Vec4::splat(-D)).bitmask() << 12)
            | (v.z.cmpgt(Vec4::splat(D)).bitmask() << 16)
            | (v.z.cmplt(Vec4::splat(-D)).bitmask() << 20)
    }
    #[inline(always)]
    pub(super) fn gather([a, b, c, d]: [Vec3; 4]) -> Self {
        Self {
            x: Vec4::new(a.x, b.x, c.x, d.x),
            y: Vec4::new(a.y, b.y, c.y, d.y),
            z: Vec4::new(a.z, b.z, c.z, d.z),
        }
    }
    #[inline(always)]
    pub(super) fn get(self, i: usize) -> Vec3 {
        Vec3::new(self.x[i], self.y[i], self.z[i])
    }
    #[inline(always)]
    pub(super) fn dot(self, b: Self) -> Vec4 {
        self.x * b.x + self.y * b.y + self.z * b.z
    }
    #[inline(always)]
    pub(super) fn diff(self, b: Self) -> Self {
        Self {
            x: self.x - b.x,
            y: self.y - b.y,
            z: self.z - b.z,
        }
    }
    #[inline(always)]
    pub(super) fn scaled(self, b: Vec4) -> Self {
        Self {
            x: self.x * b,
            y: self.y * b,
            z: self.z * b,
        }
    }
    #[inline(always)]
    pub(super) fn add(self, b: Self) -> Self {
        Self {
            x: self.x + b.x,
            y: self.y + b.y,
            z: self.z + b.z,
        }
    }
    #[inline(always)]
    pub(super) fn project(self, n: Self) -> Self {
        self.diff(n.scaled(self.dot(n)))
    }
    #[inline(always)]
    pub(super) fn normalized(self) -> Self {
        let l = self.dot(self);
        if !l.cmpge(Vec4::splat(f32::MIN_POSITIVE)).all() {
            return Self::gather(std::array::from_fn(|i| unit(self.get(i))));
        }
        self.scaled(Vec4::ONE / Vec4::from_array(l.to_array().map(f32::sqrt)))
    }
}

// Accumulate compatible incident corners in input order. For a single
// connected fan this sum is already the complete answer.
#[derive(Copy, Clone, Default)]
pub(super) struct Record {
    pub(super) sum: Vec3,
    missing_s: u32,
    missing_t: u32,
    start: u32,
    count: u32,
    winding: u8,
    normal: [i8; 3],
}

// A mixed orientation, invalid projection or pair of unequal packed
// normals needs the full fan traversal. Bits accumulate monotonically.
const POSITIVE: u8 = 1;
const NEGATIVE: u8 = 2;
const COMPLEX: u8 = POSITIVE | NEGATIVE;
impl Record {
    #[inline]
    fn compatible(&self) -> bool {
        // Shifted groups retain the selected lane in each low bit.
        const LANE: u32 = 0x11_1111;
        !self.missing_s & LANE != 0 && !self.missing_t & LANE != 0
    }

    pub(super) fn positive_fan(&self) -> bool {
        self.winding == POSITIVE && self.compatible()
    }

    #[inline]
    fn sign(&self) -> i8 {
        if self.winding == POSITIVE { 1 } else { -1 }
    }

    #[inline(always)]
    fn include(&mut self, idx: usize, hand: i8, signs_s: u32, signs_t: u32) {
        // Any incident corner can seed the two-way connectivity walk.
        self.start = idx as u32;
        self.winding |= if hand < 0 { NEGATIVE } else { POSITIVE };
        self.missing_s |= !signs_s;
        self.missing_t |= !signs_t;
    }

    #[inline]
    pub(super) fn push(&mut self, c: usize, axis: &Basis, n: Vec3, from: Vec3, to: Vec3) {
        if self.winding == COMPLEX {
            return;
        }
        if !axis.valid {
            self.winding = COMPLEX;
            return;
        }
        let tangent = unit(plane(axis.s, n));
        let across = plane(axis.t, n);
        self.include(
            c,
            axis.flip,
            Bundle::signs(Bundle::gather([tangent; 4])),
            Bundle::signs(Bundle::gather([across; 4])),
        );
        if !(tangent.length_squared() <= 1.00001 && across.length_squared() <= 1.00001) {
            self.winding = COMPLEX;
            return;
        }
        let x = unit(plane(from, n));
        let y = unit(plane(to, n));
        let w = f64::from(x.dot(y).clamp(-1., 1.)).acos() as f32;
        self.sum += tangent * w;
        self.count += 1;
    }
    #[inline]
    fn connected(&self, mates: &[u32]) -> bool {
        if self.winding == COMPLEX || self.winding == 0 || !self.compatible() {
            return false;
        }
        let mut left = self.count - 1;
        if left == 0 {
            return true;
        }
        let mut point = self.start as usize;
        while left > 0 {
            let other = mates[point];
            if other == NONE {
                break;
            }
            point = next(other as usize);
            if point == self.start as usize {
                return false;
            }
            left -= 1;
        }
        point = self.start as usize;
        while left > 0 {
            let other = mates[prev(point)];
            if other == NONE {
                return false;
            }
            point = other as usize;
            left -= 1;
        }
        true
    }
}
impl Mesh<'_> {
    pub(super) fn accumulate(&self) -> (Vec<Triangle>, Vec<Record>) {
        let mut data = Vec::with_capacity(self.points.len());
        for (&idx, vertex) in self.map.iter().zip(self.base) {
            let [x, y, z, _] = vertex.normal;
            let normal = [x, y, z];
            if idx as usize == data.len() {
                data.push(Record {
                    normal,
                    ..Record::default()
                });
            } else {
                let r = &mut data[idx as usize];
                if r.normal != normal {
                    r.winding = COMPLEX;
                }
            }
        }
        let mut triangles = Vec::with_capacity(self.corners.len() / 3);
        self.compute(&mut triangles, &mut data);
        (triangles, data)
    }
    pub(super) fn simple_codes(&self, data: &[Record], mates: &[u32]) -> Vec<i8> {
        let mut out = Vec::with_capacity(data.len());
        let ordinary = |d: &Record, smooth: bool| {
            if smooth {
                self.pack(d.start as usize, unit(d.sum), d.sign())
            } else {
                UNSET
            }
        };
        let (blocks, tail) = data.as_chunks::<4>();
        for r in blocks {
            let smooth = r.each_ref().map(|d| d.connected(mates));
            if smooth.iter().all(|&x| x)
                && let Some(packed) = encode4(
                    Bundle::gather(r.each_ref().map(|d| d.sum)),
                    r.each_ref().map(|d| {
                        let [x, y, z] = d.normal;
                        [x, y, z, 0]
                    }),
                    self.scale,
                    self.bind,
                )
            {
                for i in 0..4 {
                    out.push(packed[i] * r[i].sign());
                }
            } else {
                for i in 0..4 {
                    let d = &r[i];
                    out.push(ordinary(d, smooth[i]));
                }
            }
        }
        out.extend(tail.iter().map(|d| ordinary(d, d.connected(mates))));
        out
    }
}

#[derive(Copy, Clone)]
struct Contributions {
    signs_s: u32,
    signs_t: u32,
    weighted: Bundle,
    valid: u32,
}

impl Contributions {
    #[inline(always)]
    fn make(s: Bundle, t: Bundle, n: Bundle, p: Bundle, q: Bundle) -> Self {
        let tangent = s.project(n).normalized();
        let across = t.project(n);
        let edge_a = p.project(n).normalized();
        let edge_b = q.project(n).normalized();
        Self {
            signs_s: Bundle::signs(tangent),
            signs_t: Bundle::signs(across),
            weighted: tangent.scaled(angles(edge_a.dot(edge_b))),
            valid: (tangent.dot(tangent).cmple(Vec4::splat(1.00001)) & across.dot(across).cmple(Vec4::splat(1.00001))).bitmask(),
        }
    }
    #[inline(always)]
    fn append(self, i: usize, idx: usize, record: &mut Record, hand: i8) {
        if self.valid & (1 << i) == 0 {
            record.winding = COMPLEX;
            return;
        }
        record.include(idx, hand, self.signs_s >> i, self.signs_t >> i);
        record.count += 1;
        record.sum += self.weighted.get(i);
    }
}
impl Mesh<'_> {
    #[inline(always)]
    fn block(&self, first: usize, triangles: &mut Vec<Triangle>, data: &mut [Record]) -> bool {
        let edges = &self.corners[first..first + 12];
        let ids = |j: usize| std::array::from_fn::<_, 4, _>(|i| edges[3 * i + j] as usize);
        let a = ids(0);
        let b = ids(1);
        let c = ids(2);
        let (x, p, us, vs) = Bundle::read(self.points, a, 0);
        let (y, q, ut, vt) = Bundle::read(self.points, b, 0);
        let (z, r, uw, vw) = Bundle::read(self.points, c, 0);
        let u = y.diff(x);
        let v = z.diff(x);
        let w = z.diff(y);
        let du = ut - us;
        let dv = vt - vs;
        let ru = uw - us;
        let rv = vw - vs;
        let det = du * rv - dv * ru;
        let area = det.abs();
        let dx = u.scaled(rv).diff(v.scaled(dv));
        let dy = v.scaled(du).diff(u.scaled(ru));
        let k = Vec4::from_array(dx.dot(dx).to_array().map(f32::sqrt));
        let l = Vec4::from_array(dy.dot(dy).to_array().map(f32::sqrt));
        let tiny = Vec4::splat(f32::MIN_POSITIVE);
        // A collapsed edge, subnormal length or singular set of UVs
        // is classified separately before advancing the window.
        let distinct = u.dot(u).cmpgt(Vec4::ZERO) & v.dot(v).cmpgt(Vec4::ZERO) & w.dot(w).cmpgt(Vec4::ZERO);
        if !(distinct & area.cmpgt(tiny) & (k / area).cmpgt(tiny) & (l / area).cmpgt(tiny)).all() {
            return false;
        }
        let sign = Vec4::select(det.cmpgt(Vec4::ZERO), Vec4::ONE, Vec4::NEG_ONE);
        let s = dx.scaled(sign / k);
        let t = dy.scaled(sign / l);
        let hand = sign.to_array().map(|x| x as i8);
        triangles.extend(hand.map(|flip| Triangle {
            flip,
            valid: true,
            flat: false,
        }));

        let wa = Contributions::make(s, t, p, z.diff(x), y.diff(x));
        let wb = Contributions::make(s, t, q, x.diff(y), z.diff(y));
        let wc = Contributions::make(s, t, r, y.diff(z), x.diff(z));
        for i in 0..4 {
            let j = first + i * 3;
            let hand = hand[i];
            wa.append(i, j, &mut data[a[i]], hand);
            wb.append(i, j + 1, &mut data[b[i]], hand);
            wc.append(i, j + 2, &mut data[c[i]], hand);
        }
        true
    }

    #[inline(always)]
    fn integrate(&self, triangles: &mut Vec<Triangle>, data: &mut [Record]) {
        let n = self.corners.len();
        let mut at = 0;
        while at < n {
            if at + 12 <= n && self.block(at, triangles, data) {
                at += 12;
                continue;
            }
            let [u, v, w] = std::array::from_fn(|j| self.corners[at + j] as usize);
            let [a, b, c] = [self.points[u], self.points[v], self.points[w]];
            let axis = Basis::of(a, b, c);
            triangles.push(Triangle {
                flip: axis.flip,
                valid: axis.valid,
                flat: axis.flat,
            });
            let corner = at;
            at += 3;
            if axis.flat {
                continue;
            }
            let ab = b.xyz - a.xyz;
            let bc = c.xyz - b.xyz;
            let ac = c.xyz - a.xyz;
            data[u].push(corner, &axis, a.n, ac, ab);
            data[v].push(corner + 1, &axis, b.n, -ab, bc);
            data[w].push(corner + 2, &axis, c.n, -bc, -ac);
        }
    }
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx")]
    unsafe fn integrate_avx(&self, triangles: &mut Vec<Triangle>, data: &mut [Record]) {
        self.integrate(triangles, data)
    }
    fn compute(&self, triangles: &mut Vec<Triangle>, data: &mut [Record]) {
        #[cfg(target_arch = "x86_64")]
        if std::is_x86_feature_detected!("avx") {
            // SAFETY: the AVX variant is called only after runtime detection.
            return unsafe { self.integrate_avx(triangles, data) };
        }
        self.integrate(triangles, data)
    }
}

impl Mesh<'_> {
    #[inline(always)]
    // Each lane accumulates a different member of the same fan.
    // This keeps the original addition order even for opposite triangles.
    fn fan_sums(&self, members: &[Sample], hand: i8, all: Vec3, codes: &mut [i8]) {
        let active: Vec<_> = members.iter().copied().filter(|s| s.active).collect();
        for s in members.iter().filter(|s| !s.active) {
            codes[s.id as usize] = self.pack(s.id as usize, all, hand);
        }
        for block in active.chunks(4) {
            let rows = std::array::from_fn::<_, 4, _>(|i| block[i.min(block.len() - 1)]);
            let u = Bundle::gather(rows.map(|s| s.along));
            let v = Bundle::gather(rows.map(|s| s.across));
            let mut sum = Bundle {
                x: Vec4::ZERO,
                y: Vec4::ZERO,
                z: Vec4::ZERO,
            };
            for s in &active {
                let ok = u.with(s.along).cmpgt(Vec4::NEG_ONE) & v.with(s.across).cmpgt(Vec4::NEG_ONE);
                let plus = |a: Vec4, b: f32| a + Vec4::select(ok, Vec4::splat(b), Vec4::ZERO);
                sum.x = plus(sum.x, s.term.x);
                sum.y = plus(sum.y, s.term.y);
                sum.z = plus(sum.z, s.term.z);
            }
            for (i, s) in block.iter().enumerate() {
                codes[s.id as usize] = self.pack(s.id as usize, unit(sum.get(i)), hand);
            }
        }
    }

    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx")]
    unsafe fn batch_fan(&self, members: &[Sample], hand: i8, all: Vec3, codes: &mut [i8]) {
        self.fan_sums(members, hand, all, codes)
    }
    pub(super) fn large_fan(&self, members: &[Sample], hand: i8, all: Vec3, codes: &mut [i8]) {
        #[cfg(target_arch = "x86_64")]
        if std::is_x86_feature_detected!("avx") {
            // SAFETY: this branch requires hardware and OS support for AVX.
            return unsafe { self.batch_fan(members, hand, all, codes) };
        }
        self.fan_sums(members, hand, all, codes)
    }
}
impl Bundle {
    #[inline(always)]
    fn with(self, v: Vec3) -> Vec4 {
        self.x * v.x + self.y * v.y + self.z * v.z
    }
}

// acos(x) = sqrt(2(1-x)) * asin(z)/z for z=sqrt((1-x)/2), x>=0.
// A degree-13 Chebyshev expansion of asin(z)/z in 1-2x has a
// tail below 2.1e-13 on [-1,1]. Bound rounding as well, and
// evaluate the original scalar angle when the two f32 bounds differ.
#[inline(always)]
pub(super) fn angles(x: Vec4) -> Vec4 {
    use glam::DVec4 as D;
    // Preserve NaNs from projections too small to normalize. SIMD min/max
    // can select a finite endpoint instead of propagating an unordered value.
    if !x.is_finite() {
        return Vec4::from_array(x.to_array().map(|q| f64::from(q.clamp(-1., 1.)).acos() as f32));
    }
    let x = x.clamp(Vec4::NEG_ONE, Vec4::ONE);
    let real = x.as_dvec4();
    let abs = real.abs();
    let t1 = D::ONE - abs * 2.0;
    let e1_0 = D::splat(1.0471975511967637) + t1 * D::splat(0.0537514935917102);
    let e1_1 = D::splat(0.00779890222287332) + t1 * D::splat(0.0015196685254001835);
    let e1_2 = D::splat(0.00034086397857234713) + t1 * D::splat(0.00008302332968657152);
    let e1_3 = D::splat(0.000021344041869219386) + t1 * D::splat(0.00000570107084615998);
    let e1_4 = D::splat(0.0000015711946318724573) + t1 * D::splat(4.419027245351964e-7);
    let e1_5 = D::splat(1.198378484697106e-7) + t1 * D::splat(3.4336291309412785e-8);
    let e1_6 = D::splat(1.4797063651924083e-8) + t1 * D::splat(4.513109910428005e-9);
    let t2 = t1 * t1;
    let e2_0 = e1_0 + t2 * e1_1;
    let e2_1 = e1_2 + t2 * e1_3;
    let e2_2 = e1_4 + t2 * e1_5;
    let t4 = t2 * t2;
    let e4_0 = e2_0 + t4 * e2_1;
    let e4_1 = e2_2 + t4 * e1_6;
    let t8 = t4 * t4;
    let e8_0 = e4_0 + t8 * e4_1;
    let root = D::from_array(((D::ONE - abs) * 2.0).to_array().map(f64::sqrt));
    let m = root * e8_0;
    let v = D::select(real.cmplt(D::ZERO), D::splat(std::f64::consts::PI) - m, m);
    let err = v * 8.023861e-13;
    let out = (v - err).as_vec4();
    if out == (v + err).as_vec4() {
        out
    } else {
        Vec4::from_array(x.to_array().map(|q| f64::from(q).acos() as f32))
    }
}

// Four directions from the same material can be packed independently.
// Reduce atan to [-tan(pi/8), tan(pi/8)]. The first omitted term is
// bounded by tan(pi/8)^15 / 15. Use the scalar quantizer near a code
// boundary, including the boundary between the last code and the first.
#[inline(always)]
fn quantize(x: Vec4, y: Vec4) -> Option<[i8; 4]> {
    let a = x.abs();
    let b = y.abs();
    let u = a.min(b);
    let v = a.max(b);
    let k = std::f32::consts::SQRT_2 - 1.0;
    let r = (u - v * k) / (v + u * k);
    let q = r * r;
    let p0 = Vec4::ONE - q * (1.0 / 3.);
    let p1 = Vec4::splat(1. / 5.) - q * (1.0 / 7.);
    let p2 = Vec4::splat(1. / 9.) - q * (1.0 / 11.);
    let value = p0 + (p1 + (p2 + q * q * (1. / 13.)) * (q * q)) * (q * q);
    let raw = Vec4::splat(std::f32::consts::FRAC_PI_8) + r * value;
    let arg = Vec4::select(a.cmplt(b), Vec4::splat(std::f32::consts::FRAC_PI_2) - raw, raw);
    let arg = Vec4::select(x.cmplt(Vec4::ZERO), Vec4::splat(std::f32::consts::PI) - arg, arg);
    let arg = Vec4::select(y.cmplt(Vec4::ZERO), Vec4::splat(std::f32::consts::TAU) - arg, arg);
    let z = arg * (127.0 / std::f32::consts::TAU);
    let nearest = (z + 0.5).as_ivec4();
    let good = (z - nearest.as_vec4()).abs().cmplt(Vec4::splat(0.499));
    if !(good & (x * x + y * y).cmpgt(Vec4::splat(1e-12))).all() {
        return None;
    }
    Some(nearest.to_array().map(|j| if j >= 127 { 1 } else { (j + 1) as i8 }))
}

#[inline(always)]
pub(super) fn encode4(sum: Bundle, normal: [[i8; 4]; 4], scale: Vec3, bind: Option<Mat4>) -> Option<[i8; 4]> {
    let n = Bundle::gather(normal.map(|[x, y, z, _]| (Vec3::new(x as f32, y as f32, z as f32) / 127.).max(Vec3::splat(-1.))));
    if !n.dot(n).cmpgt(Vec4::ZERO).all() {
        return None;
    }
    let n = n.normalized();
    let dir = sum.normalized();
    let scaled = Bundle {
        x: dir.x * scale.x,
        y: dir.y * scale.y,
        z: dir.z * scale.z,
    };
    let lengths = scaled.dot(scaled);
    if !lengths.is_finite() || !lengths.cmpge(Vec4::splat(f32::MIN_POSITIVE)).all() {
        return None;
    }
    let mut t = scaled.normalized();
    if let Some(m) = bind {
        t = Bundle::gather(std::array::from_fn(|i| m.transform_vector3(t.get(i)))).normalized();
    }
    let sign = Vec4::select(n.z.cmpge(Vec4::ZERO), Vec4::ONE, Vec4::NEG_ONE);
    let q = -Vec4::ONE / (sign + n.z);
    let h = n.x * n.y * q;
    let bx = Bundle {
        x: Vec4::ONE + sign * n.x * n.x * q,
        y: sign * h,
        z: -sign * n.x,
    };
    let by = Bundle {
        x: h,
        y: sign + n.y * n.y * q,
        z: -n.y,
    };
    quantize(t.dot(bx), t.dot(by))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_render::pack_tangent;

    #[test]
    fn angles_round_like_the_scalar_for_both_sides_of_a_quadrant() {
        for i in 0..=16384 {
            let v = i as f32 / 16384.;
            for lanes in [
                Vec4::new(v, -v, v.next_up(), -v.next_up()),
                Vec4::new(v.next_down(), -v.next_down(), 1. - v, v - 1.),
            ] {
                assert_eq!(
                    angles(lanes).to_array(),
                    lanes.to_array().map(|x| f64::from(x.clamp(-1., 1.)).acos() as f32)
                );
            }
        }
        let underflow = angles(Vec4::new(f32::NAN, -1., 0., 1.));
        assert!(underflow.x.is_nan());
        assert_eq!(underflow.w, 0.);
    }

    #[test]
    fn packing_is_unambiguous_or_uses_the_scalar_at_every_half_step() {
        let n = [0, 0, 127, 0];
        for step in 0..127 {
            let a = (step as f32 + 0.5) * (std::f32::consts::TAU / 127.);
            for spread in [0.0000002, 0.00006, 0.001] {
                let dirs = [-spread, -2. * spread, spread, 2. * spread].map(|d| {
                    let (y, x) = (a + d).sin_cos();
                    Vec3::new(x, y, 0.)
                });
                let packed = encode4(Bundle::gather(dirs), [n; 4], Vec3::ONE, None);
                if spread < 1e-6 {
                    assert!(packed.is_none());
                }
                if spread > 1e-4 {
                    assert!(packed.is_some());
                }
                if let Some(codes) = packed {
                    for (d, c) in dirs.into_iter().zip(codes) {
                        let t = unit(d).normalize_or(Vec3::X);
                        assert_eq!(c, pack_tangent(n, t.to_array(), 1.));
                    }
                }
            }
        }
    }
}
