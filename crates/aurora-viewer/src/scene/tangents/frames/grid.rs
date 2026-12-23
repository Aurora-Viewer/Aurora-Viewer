//! A regular panel has implicit adjacency, unique UVs and at most
//! six incident triangles per vertex. Validate all three properties
//! before evaluating four columns (or four rows of a ribbon) together.

use super::edges::{direction, partition};
use super::packed::{Bundle, Record, angles, encode4};
use super::{Basis, MeshFace, NONE, Point, Triangle, Vertex, Welded, next, pack_tangent, plane, prev, unit};
use glam::{Mat4, Vec3, Vec4};

// A face can contain several disconnected rectangular grids. Only
// use their implicit adjacency when the original vertex and triangle
// streams have exactly this form, with no gaps or wraparound.
pub(super) struct Patch {
    start: usize,
    end: usize,
    first: usize,
    past: usize,
    width: usize,
    flipped: bool,
    alternate: bool,
}

pub(super) fn patches(f: &MeshFace) -> Option<Vec<Patch>> {
    let n = f.positions.len();
    let ix = &f.indices;
    if !(12..=65536).contains(&n) || !ix.len().is_multiple_of(6) {
        return None;
    }
    let mut list = Vec::new();
    let mut first = 0;
    let mut start = 0;
    while start < n {
        let flipped = usize::from(*ix.get(first + 1)?) != start + 1;
        // Either diagonal can occur in the first cell. With the usual
        // winding the lower-left vertex is the smaller of corners 2 and 5.
        let quad = ix.get(first..first + 6)?;
        let lower = if flipped { quad[4] } else { quad[2].min(quad[5]) };
        let w = usize::from(lower).checked_sub(start)?;
        if flipped && w != 2 {
            return None;
        }
        if w < 2 || start + 3 * w > n {
            return None;
        }
        let mut row = start;
        let mut past = first;
        let mut alternate = false;
        let step = 6 * (w - 1);
        while row + 2 * w <= n && ix.get(past).copied() == Some(row as u16) {
            for (col, &quad) in ix.get(past..past + step)?.as_chunks::<6>().0.iter().enumerate() {
                let a = (row + col) as u16;
                let b = a + w as u16;
                let order = if flipped {
                    [a, b + 1, a + 1, a, b, b + 1]
                } else {
                    [a, a + 1, b + 1, a, b + 1, b]
                };
                if quad != order {
                    if flipped || quad != [a, a + 1, b, b, a + 1, b + 1] {
                        return None;
                    }
                    alternate = true;
                }
            }
            row += w;
            past += step;
        }
        let end = row + w;
        if end - start < 3 * w || (w == 3 && !alternate) || (alternate && (start != 0 || end != n)) {
            return None;
        }
        let mut low = f32::NEG_INFINITY;
        for data in f.uvs[start..end].chunks_exact(w) {
            if !data[0][1].is_finite() || data[0][1] <= low {
                return None;
            }
            low = data[0][1];
            let mut last = f32::NEG_INFINITY;
            for &[x, y] in data {
                if !(x > last && y == low) {
                    return None;
                }
                last = x;
            }
        }
        list.push(Patch {
            start,
            end,
            first,
            past,
            width: w,
            flipped,
            alternate,
        });
        first = past;
        start = end;
    }
    (first == ix.len()).then_some(list)
}

// For a single validated grid with unique UVs every interior edge
// has exactly one opposite. Join the diagonal, the cell above and
// the cell to the left, retaining the original corner numbers.
pub(super) fn alternate_partners(patches: &[Patch], ix: &[u16], triangles: &[Triangle]) -> Option<Vec<u32>> {
    let [patch] = patches else { return None };
    if !patch.alternate {
        return None;
    }
    let stride = 6 * (patch.width - 1);
    let mut mates = vec![NONE; ix.len()];
    let mut pair = |i: usize, j: usize| {
        if !triangles[i / 3].flat && !triangles[j / 3].flat {
            mates[i] = j as u32;
            mates[j] = i as u32;
        }
    };
    let split = |i: usize| usize::from(ix[i] != ix[i + 3]);
    for row in (0..ix.len()).step_by(stride) {
        for i in (row..row + stride).step_by(6) {
            let other = split(i);
            pair(i + 2 - other, i + 3);
            if row != 0 {
                let above = i - stride;
                pair(i, above + 4 + split(above));
            }
            if i != row {
                let left = i - 6;
                pair(i + 5 - 3 * other, left + 1 + 3 * split(left));
            }
        }
    }
    Some(mates)
}

#[test]
fn every_diagonal_pattern_pairs_the_same_live_edges() {
    let mut f = MeshFace {
        positions: vec![[0.; 3]; 12],
        uvs: (0..12).map(|i| [(i % 4) as f32, (i / 4) as f32]).collect(),
        ..Default::default()
    };
    // Six cells, including all four combinations of adjacent diagonals.
    for mask in 1..64 {
        f.indices.clear();
        for (i, a) in [0, 1, 2, 4, 5, 6].into_iter().enumerate() {
            let b = a + 4;
            f.indices.extend(if mask & (1 << i) == 0 {
                [a, a + 1, b + 1, a, b + 1, b]
            } else {
                [a, a + 1, b, b, a + 1, b + 1]
            });
        }
        let layout = patches(&f).unwrap();
        for flat in 0..=12 {
            let triangles: [Triangle; 12] = std::array::from_fn(|i| Triangle {
                flip: 1,
                valid: i != flat,
                flat: i == flat,
            });
            let direct = alternate_partners(&layout, &f.indices, &triangles).unwrap();
            assert_eq!(direct, super::partners(&f.indices, &triangles, 12), "mask {mask}, flat {flat}");
        }
    }
}

fn lattice_corners(i: usize, w: usize, n: usize, mut push: impl FnMut(usize)) {
    let x = i % w;
    let y = i / w;
    if y != 0 {
        let start = 6 * ((y - 1) * (w - 1) + x);
        if x != 0 {
            push(start - 4);
            push(start - 2);
        }
        if x + 1 < w {
            push(start + 5);
        }
    }
    if i + w < n {
        let start = 6 * (y * (w - 1) + x);
        if x != 0 {
            push(start - 5);
        }
        if x + 1 < w {
            push(start);
            push(start + 3);
        }
    }
}

// One endpoint in the bottom-right square first occurs ten corners
// before the end. Any final tie must lie within its six neighbours.
fn lattice_tie(points: &[Point], ix: &[u16], w: usize, single: bool) -> bool {
    let n = points.len();
    let check = [n - w - 3, n - w - 2, n - w - 1, n - 3, n - 2, n - 1];
    let mut lo = points[0].xyz;
    let mut hi = lo;
    for p in points {
        lo = lo.min(p.xyz);
        hi = hi.max(p.xyz);
    }
    let d = direction(hi - lo);
    let cell = |v: usize| ((((points[v].xyz[d] - lo[d]) / (hi[d] - lo[d])) * 2048.0) as u16).min(2047) as usize;
    let cells = check.map(cell);
    let mut buckets = [u8::MAX; 2048];
    let mut bars: [Vec<u32>; 6] = Default::default();
    for (slot, &c) in cells.iter().enumerate() {
        buckets[c] = slot as u8;
    }
    if single {
        for v in 0..n {
            let slot = buckets[cell(v)];
            if slot != u8::MAX {
                lattice_corners(v, w, n, |j| bars[slot as usize].push(j as u32));
            }
        }
    } else {
        let slots: Vec<_> = (0..n).map(|i| buckets[cell(i)]).collect();
        for (c, &v) in ix.iter().enumerate() {
            let slot = slots[v as usize];
            if slot != u8::MAX {
                bars[slot as usize].push(c as u32);
            }
        }
    }
    let mut tag = [0u32; 6];
    let mut work = Vec::new();
    for bin in &mut bars {
        if bin.is_empty() {
            continue;
        }
        if single {
            bin.sort_unstable();
        }
        let pos = |c: u32| points[ix[c as usize] as usize].xyz;
        partition(bin, &pos, &mut work);
    }
    for i in 0..6 {
        let bin = &bars[buckets[cells[i]] as usize];
        tag[i] = *bin.iter().find(|&&c| ix[c as usize] as usize == check[i]).unwrap();
    }
    let mut highest = 0;
    let mut uses = 0;
    for (i, j) in [
        (0, 1),
        (1, 4),
        (4, 0),
        (0, 4),
        (4, 3),
        (3, 0),
        (1, 2),
        (2, 5),
        (5, 1),
        (1, 5),
        (5, 4),
        (4, 1),
        (0, 3),
        (1, 0),
        (2, 1),
    ] {
        let k = tag[i].min(tag[j]);
        if k > highest {
            highest = k;
            uses = 0
        }
        uses += usize::from(k == highest);
    }
    uses >= 3
}

struct Grid<'a> {
    pts: &'a [Point],
    axes: &'a [[Frame4; 2]],
    width: usize,
    flipped: bool,
    base: &'a [Vertex],
    scale: Vec3,
    bind: Option<Mat4>,
    ix: &'a [u16],
}

impl Grid<'_> {
    #[inline]
    fn border(&self, v: usize) -> Option<i8> {
        let mut record = Record::default();
        let center = self.pts[v];
        lattice_corners(v, self.width, self.pts.len(), |i| {
            let i = if self.flipped {
                match i % 3 {
                    1 => i + 1,
                    2 => i - 1,
                    _ => i,
                }
            } else {
                i
            };
            record.push(
                i,
                &self.axis(i / 3),
                center.n,
                self.pts[(self.ix[prev(i)] - self.ix[0]) as usize].xyz - center.xyz,
                self.pts[(self.ix[next(i)] - self.ix[0]) as usize].xyz - center.xyz,
            );
        });
        if !record.positive_fan() {
            return None;
        }
        Some(self.encode(v, record.sum))
    }
    #[inline]
    fn encode(&self, v: usize, sum: Vec3) -> i8 {
        let mut tangent = (unit(sum) * self.scale).normalize_or(Vec3::X);
        if let Some(matrix) = self.bind {
            tangent = matrix.transform_vector3(tangent).normalize_or(Vec3::X);
        }
        pack_tangent(self.base[v].normal, tangent.to_array(), 1.)
    }
    #[inline]
    fn column(&self, v: usize, cell: usize) -> Option<i8> {
        let w = self.width;
        let center = self.pts[v];
        let n = center.n;
        let project = |j: usize| unit(plane(self.pts[j].xyz - center.xyz, n));
        let nw = project(v - w - 1);
        let n0 = project(v - w);
        let west = project(v - 1);
        let east = project(v + 1);
        let s0 = project(v + w);
        let se = project(v + w + 1);
        let k = 2 * (cell - w);
        let axis = [k, k + 1, k + 3, 2 * cell - 2, 2 * cell, 2 * cell + 1];
        let angles = [nw.dot(n0), nw.dot(west), n0.dot(east), west.dot(s0), east.dot(se), se.dot(s0)];
        let reference = unit(plane(self.axis(k).s, n));
        let across = plane(self.axis(k).t, n);
        let mut sum = Vec3::ZERO;
        let mut good = true;
        for (&idx, dot) in axis.iter().zip(angles) {
            let frame = &self.axis(idx);
            let ds = unit(plane(frame.s, n));
            let dt = plane(frame.t, n);
            good &= ds.dot(reference) > 0.02 && dt.dot(across) > 0.02 && ds.length_squared() <= 1.00001 && dt.length_squared() <= 1.00001;
            sum += ds * (f64::from(dot.clamp(-1., 1.)).acos() as f32);
        }
        good.then(|| self.encode(v, sum))
    }
}

pub(super) fn regular(f: &MeshFace, base: &[Vertex], scale: Vec3, bind: Option<Mat4>, patches: &[Patch], pts: &[Point]) -> Option<Welded> {
    let n = base.len();
    let patch = patches.last()?;
    // Alternate diagonals can have eight incident triangles. They use
    // the ordinary fan evaluator, including its final edge tie handling.
    if patch.alternate {
        return None;
    }
    // A ribbon's two newest vertices occur only in the final quad.
    // In either winding at most two edges can tie for the highest rank.
    if patch.width != 2 && lattice_tie(pts, &f.indices, patch.width, patches.len() == 1) {
        return None;
    }
    let mut codes = vec![0i8; n];
    for &Patch {
        start,
        end,
        first,
        past,
        width,
        flipped,
        ..
    } in patches
    {
        let vertices = &pts[start..end];
        let axes = grid_axes(vertices, width)?;
        let plan = Grid {
            pts: vertices,
            axes: &axes,
            width,
            flipped,
            base: &base[start..end],
            scale,
            bind,
            ix: &f.indices[first..past],
        };
        plan.fill(&mut codes[start..end])?;
        // Reversing both triangle windings leaves the derivatives and
        // their input order unchanged. Only the handedness reverses.
        if flipped {
            for code in &mut codes[start..end] {
                *code = -*code;
            }
        }
    }
    let mut out = Welded {
        vertices: Vec::with_capacity(n),
        sources: Vec::with_capacity(n),
        indices: Vec::with_capacity(f.indices.len()),
    };
    let mut order = vec![NONE; n];
    for &source in &f.indices {
        let v = source as usize;
        if order[v] == NONE {
            let mut x = base[v];
            x.normal[3] = codes[v];
            order[v] = out.vertices.len() as u32;
            out.vertices.push(x);
            out.sources.push(source);
        }
        out.indices.push(order[v] as u16);
    }
    Some(out)
}

#[derive(Copy, Clone)]
struct Frame4 {
    u: Bundle,
    v: Bundle,
}

impl Frame4 {
    #[inline(always)]
    fn shift(self, r: Self) -> Self {
        Self {
            u: self.u.slide(r.u),
            v: self.v.slide(r.v),
        }
    }
    #[inline(always)]
    fn unpack(self, i: usize) -> Basis {
        Basis {
            s: self.u.get(i),
            t: self.v.get(i),
            flip: 1,
            valid: true,
            flat: false,
        }
    }
}
impl Bundle {
    #[inline(always)]
    fn slide(self, r: Self) -> Self {
        let shift = |a: Vec4, b: Vec4| Vec4::new(a.y, a.z, a.w, b.x);
        Self {
            x: shift(self.x, r.x),
            y: shift(self.y, r.y),
            z: shift(self.z, r.z),
        }
    }
}

fn grid_axes(pts: &[Point], w: usize) -> Option<Vec<[Frame4; 2]>> {
    let height = pts.len() / w;
    let (rows, cells, stride) = if w == 2 { (1, height - 1, 2) } else { (height - 1, w - 1, 1) };
    let blocks = cells.div_ceil(4);
    let mut out = Vec::with_capacity(rows * blocks);
    for row in 0..rows {
        for offset in (0..cells).step_by(4) {
            let ids = [0usize, 1, 2, 3].map(|i| row * w + stride * (offset + i).min(cells - 1));
            let (nw, _, s0, t0) = Bundle::read(pts, ids, 0);
            let (ne, _, s1, _) = Bundle::read(pts, ids, 1);
            let (se, _, s2, _) = Bundle::read(pts, ids, w + 1);
            let (sw, _, s3, t3) = Bundle::read(pts, ids, w);
            let edge1 = ne.diff(nw);
            let edge2 = se.diff(nw);
            let edge3 = sw.diff(nw);
            let x = s1 - s0;
            let y = s2 - s0;
            let z = s3 - s0;
            let h = t3 - t0;
            let produce = |ds: Bundle, dt: Bundle, area: Vec4| {
                let ll = Vec4::from_array(ds.dot(ds).to_array().map(f32::sqrt));
                let lt = Vec4::from_array(dt.dot(dt).to_array().map(f32::sqrt));
                let tiny = Vec4::splat(f32::MIN_POSITIVE);
                let good = area.cmpgt(tiny) & (ll / area).cmpgt(tiny) & (lt / area).cmpgt(tiny);
                good.all().then(|| Frame4 {
                    u: ds.scaled(Vec4::ONE / ll),
                    v: dt.scaled(Vec4::ONE / lt),
                })
            };
            let nonzero = |u: Bundle| u.dot(u).cmpgt(Vec4::ZERO);
            if !(nonzero(edge1) & nonzero(edge2) & nonzero(edge3) & nonzero(edge2.diff(edge1)) & nonzero(edge2.diff(edge3))).all() {
                return None;
            }
            let a = produce(
                edge1.scaled(h).diff(edge2.scaled(Vec4::ZERO)),
                edge2.scaled(x).diff(edge1.scaled(y)),
                x * h - y * Vec4::ZERO,
            )?;
            let b = produce(
                edge2.scaled(h).diff(edge3.scaled(h)),
                edge3.scaled(y).diff(edge2.scaled(z)),
                y * h - h * z,
            )?;
            out.push([a, b]);
        }
    }
    Some(out)
}
impl Grid<'_> {
    #[inline(always)]
    fn axis(&self, k: usize) -> Basis {
        if self.width == 2 {
            return self.axes[k / 8][k % 2].unpack((k / 2) % 4);
        }
        let w = self.width - 1;
        let y = (k / 2) / w;
        let x = (k / 2) % w;
        self.axes[y * w.div_ceil(4) + x / 4][k % 2].unpack(x % 4)
    }
}

impl Grid<'_> {
    #[inline(always)]
    fn quad<const STRIDE: usize>(&self, j: usize) -> Bundle {
        let p = &self.pts[j..j + 3 * STRIDE + 1];
        Bundle::gather([p[0].xyz, p[STRIDE].xyz, p[2 * STRIDE].xyz, p[3 * STRIDE].xyz])
    }

    #[inline(always)]
    fn edge<const STRIDE: usize>(&self, j: usize, center: Bundle, n: Bundle) -> Bundle {
        self.quad::<STRIDE>(j).diff(center).project(n).normalized()
    }

    #[inline(always)]
    fn wide(&self, v: usize, dst: &mut [i8]) -> Option<()> {
        let w = self.width;
        let center = self.quad::<1>(v);
        let n = Bundle::gather(std::array::from_fn(|i| self.pts[v + i].n));

        let nw = self.edge::<1>(v - w - 1, center, n);
        let above = self.edge::<1>(v - w, center, n);
        let west = self.edge::<1>(v - 1, center, n);
        let east = self.edge::<1>(v + 1, center, n);
        let below = self.edge::<1>(v + w, center, n);
        let se = self.edge::<1>(v + w + 1, center, n);
        let step = (w - 1).div_ceil(4);
        let y = v / w;
        let at = (y - 1) * step + (v % w - 1) / 4;
        let now = at + step;
        let [a, b] = self.axes[at];
        let [c, d] = self.axes[now];
        let axis = [
            a,
            b,
            b.shift(self.axes[at + 1][1]),
            c,
            c.shift(self.axes[now + 1][0]),
            d.shift(self.axes[now + 1][1]),
        ];
        let cosines = [
            nw.dot(above),
            nw.dot(west),
            above.dot(east),
            west.dot(below),
            east.dot(se),
            se.dot(below),
        ];
        dst.copy_from_slice(&self.fan(v, 1, n, axis, cosines)?);
        Some(())
    }
    // Two-column strips have three incident triangles per interior
    // vertex. Batch four rows of one side and keep the triangle order.
    #[inline(always)]
    fn ribbons(&self, codes: &mut [i8]) -> Option<()> {
        codes[0] = self.border(0)?;
        codes[1] = self.border(1)?;
        let mut v = 2;
        while v + 10 <= codes.len() {
            let index = (v - 2) / 8;
            let [a, b] = self.axes[index];
            let [c, d] = self.axes[index + 1];
            let south_a = a.shift(c);
            let south_b = b.shift(d);
            for side in 0..2 {
                let left = side == 0;
                let here = v + side;
                let across = v + 1 - side;
                let n = Bundle::gather(std::array::from_fn(|i| self.pts[here + 2 * i].n));
                let pos = self.quad::<2>(here);
                let top = self.edge::<2>(here - 2, pos, n);
                let bottom = self.edge::<2>(here + 2, pos, n);
                let other = self.edge::<2>(across, pos, n);
                let diag = self.edge::<2>(if left { across + 2 } else { across - 2 }, pos, n);
                let axis = if left { [b, south_a, south_b] } else { [a, b, south_a] };
                let (p, q) = if left { (other, diag) } else { (diag, other) };
                let dots = [top.dot(p), p.dot(q), q.dot(bottom)];
                let values = self.fan(here, 2, n, axis, dots)?;
                for i in 0..4 {
                    codes[here + i * 2] = values[i];
                }
            }
            v += 8;
        }
        for (j, code) in codes.iter_mut().enumerate().skip(v) {
            *code = self.border(j)?;
        }
        Some(())
    }

    #[inline(always)]
    fn fan<const K: usize>(&self, v: usize, stride: usize, n: Bundle, axis: [Frame4; K], cosines: [Vec4; K]) -> Option<[i8; 4]> {
        let a = axis[0];
        let s = |f: Frame4| f.u.project(n).normalized();
        let t = |f: Frame4| f.v.project(n);
        let first = s(a);
        let initial = t(a);
        let mut sum = first.scaled(angles(cosines[0]));
        let pass = |a: Bundle, b: Bundle| {
            let lower = Vec4::splat(0.02);
            let upper = Vec4::splat(1.00001);
            a.dot(first).cmpgt(lower) & b.dot(initial).cmpgt(lower) & a.dot(a).cmple(upper) & b.dot(b).cmple(upper)
        };
        let mut valid = pass(first, initial);
        for i in 1..K {
            let u = s(axis[i]);
            let across = t(axis[i]);
            valid &= pass(u, across);
            sum = sum.add(u.scaled(angles(cosines[i])));
        }
        if !valid.all() {
            return None;
        }

        Some(
            encode4(
                sum,
                std::array::from_fn(|i| self.base[v + i * stride].normal),
                self.scale,
                self.bind,
            )
            .unwrap_or_else(|| std::array::from_fn(|i| self.encode(v + i * stride, sum.get(i)))),
        )
    }
    #[inline(always)]
    fn rows(&self, codes: &mut [i8]) -> Option<()> {
        let w = self.width;
        if w == 2 {
            return self.ribbons(codes);
        }
        let h = self.pts.len() / w;
        for row in 0..h {
            let lo = row * w;
            let end = lo + w;
            if row == 0 || row + 1 == h {
                for (v, code) in codes.iter_mut().enumerate().take(end).skip(lo) {
                    *code = self.border(v)?;
                }
                continue;
            }
            codes[lo] = self.border(lo)?;
            let mut j = lo + 1;
            while j + 4 < end {
                self.wide(j, &mut codes[j..j + 4])?;
                j += 4;
            }
            for (v, code) in codes.iter_mut().enumerate().take(end - 1).skip(j) {
                *code = self.column(v, v - row)?;
            }
            codes[end - 1] = self.border(end - 1)?;
        }
        Some(())
    }
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx")]
    unsafe fn wide_rows(&self, codes: &mut [i8]) -> Option<()> {
        self.rows(codes)
    }
    fn fill(&self, codes: &mut [i8]) -> Option<()> {
        #[cfg(target_arch = "x86_64")]
        if std::is_x86_feature_detected!("avx") {
            // SAFETY: this is the only call to the AVX specialization.
            return unsafe { self.wide_rows(codes) };
        }
        self.rows(codes)
    }
}
