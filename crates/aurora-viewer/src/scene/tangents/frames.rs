//! Generate packed tangent frames directly for Aurora's indexed triangle stream.
//! Matching shading attributes share derivatives. Each original source still
//! keeps its own skin weights. The GPU representation is one signed byte.
mod edges;
mod grid;
mod packed;

use super::{Layout, Vertex, Welded, emit, pack_tangent, pack_volume_tangents};
use aurora_assets::MeshFace;
use edges::{partners, tail_edges};
use glam::{Mat4, Vec3};

// Zero means the shader has no tangent. All other codes have an
// absolute value between one and 127.
const UNSET: i8 = i8::MIN;
const NONE: u32 = u32::MAX;

/// Comparisons of two corners allowed to a face, on top of a few for each of
/// its corners: some 50 ms of them. Their number grows with the square of
/// the corners that meet at a point with different directions, so a face
/// without a limit could hold its worker for minutes. A single point of
/// 8,000 such corners stays below it, where the most that one of 25,797
/// faces met on the grid asks for is 9,750 comparisons. Past it the face has
/// the tangents of its vertices, like one whose seams do not fit.
const MOST_PAIRS: u64 = 1 << 26;
const EACH_CORNER: u64 = 64;

/// What is left of these comparisons.
struct Work(u64);

impl Work {
    fn of(corners: usize) -> Self {
        Self(MOST_PAIRS + EACH_CORNER * corners as u64)
    }

    /// None once there is not enough left for `steps`.
    fn take(&mut self, steps: usize) -> Option<()> {
        self.0 = self.0.checked_sub(steps as u64)?;
        Some(())
    }
}

#[derive(Clone, Copy)]
struct Point {
    xyz: Vec3,
    n: Vec3,
    uv: [f32; 2],
}

impl Point {
    #[inline]
    fn read(face: &MeshFace, i: usize, scale: Vec3) -> Option<Self> {
        let xyz = Vec3::from_array(face.positions[i]) * scale;
        let normal = Vec3::from_array(face.normals[i]);
        let uv = face.uvs[i];
        if !(xyz.is_finite() && normal.is_finite() && uv[0].is_finite() && uv[1].is_finite()) {
            return None;
        }
        let n = if scale == Vec3::ONE { normal } else { normal / scale };
        Some(Self {
            xyz,
            n: n.normalize_or_zero(),
            uv,
        })
    }

    #[inline]
    fn tuple(self) -> [u32; 8] {
        let [a, b, c] = self.xyz.to_array();
        let [u, v, w] = self.n.to_array();
        [a, b, c, self.uv[0], self.uv[1], u, v, w].map(|f| (f + 0.0).to_bits())
    }
    #[inline]
    fn same(&self, b: &Self) -> bool {
        self.xyz == b.xyz && self.uv == b.uv && self.n == b.n
    }
}

// Use a fixed-width table for the common case and spill only dense
// buckets into an ordered index. Duplicate attributes with distinct
// source indices are common after splitting the skin streams.
fn points(face: &MeshFace, scale: Vec3) -> Option<(Vec<Point>, Vec<u16>)> {
    let count = face.positions.len().min(65536);
    let mut pts = Vec::with_capacity(count);
    let mut id = Vec::with_capacity(count);
    let width = (count * 2).next_power_of_two();
    // With at most 65536 source vertices the reserved value can occur
    // only for the final insertion. No later lookup can observe it.
    let mut table = vec![u16::MAX; width];
    let mut overflow = std::collections::BTreeMap::new();
    for i in 0..count {
        let pt = Point::read(face, i, scale)?;
        let [x, y, z, s, t, a, b, c] = pt.tuple();
        let raw = x.wrapping_mul(0x9e3779b1)
            ^ y.wrapping_mul(0xc2b2ae3d)
            ^ z.wrapping_mul(0x165667b1)
            ^ s.wrapping_mul(0x27d4eb2f)
            ^ t.wrapping_mul(0x85ebca77);
        let tag = raw ^ (raw >> 16);
        let mut slot = tag as usize & (width - 1);
        let mut fresh = pts.len() as u16;
        let mut probes = 0;
        loop {
            let item = table[slot];
            if item == u16::MAX {
                table[slot] = fresh;
                break;
            }
            if pt.same(&pts[item as usize]) {
                fresh = item;
                break;
            }
            if probes == 12 {
                fresh = *overflow.entry(pt.tuple()).or_insert(fresh);
                break;
            }
            let dn = a.wrapping_mul(0x6eed0e9d) ^ b.wrapping_mul(0x846ca68b) ^ c.wrapping_mul(0xd1b54a33);
            slot = (slot + (((tag >> 16) ^ dn ^ (dn >> 16)) as usize | 1)) & (width - 1);
            probes += 1;
        }
        if fresh as usize == pts.len() {
            pts.push(pt)
        }
        id.push(fresh);
    }
    Some((pts, id))
}

#[inline]
fn next(c: usize) -> usize {
    if c % 3 == 2 { c - 2 } else { c + 1 }
}

#[inline]
fn prev(c: usize) -> usize {
    if c.is_multiple_of(3) { c + 2 } else { c - 1 }
}

#[inline]
fn unit(v: Vec3) -> Vec3 {
    if v.abs().max_element() > f32::MIN_POSITIVE {
        v * v.length().recip()
    } else {
        v
    }
}
#[inline]
fn plane(v: Vec3, n: Vec3) -> Vec3 {
    v - n * v.dot(n)
}

#[derive(Clone, Copy, Default)]
struct Basis {
    s: Vec3,
    t: Vec3,
    flip: i8,
    valid: bool,
    flat: bool,
}

// During accumulation the two derivatives are live only for one
// block. Adjacency and fan traversal need three bytes per triangle.
// Recreate the directions only for unresolved corners.
#[derive(Clone, Copy)]
struct Triangle {
    flip: i8,
    valid: bool,
    flat: bool,
}

impl Basis {
    #[inline]
    fn of(a: Point, b: Point, c: Point) -> Self {
        if a.xyz == b.xyz || b.xyz == c.xyz || a.xyz == c.xyz {
            return Self {
                flat: true,
                ..Self::default()
            };
        }
        let du = b.uv[0] - a.uv[0];
        let dv = b.uv[1] - a.uv[1];
        let ru = c.uv[0] - a.uv[0];
        let rv = c.uv[1] - a.uv[1];
        let det = du * rv - dv * ru;
        if det.abs() <= f32::MIN_POSITIVE {
            return Self::default();
        }
        let u = b.xyz - a.xyz;
        let v = c.xyz - a.xyz;
        let dx = u * rv - v * dv;
        let dy = v * du - u * ru;
        let k = dx.length();
        let l = dy.length();
        if !(k / det.abs() > f32::MIN_POSITIVE && l / det.abs() > f32::MIN_POSITIVE) {
            return Self::default();
        }
        let flip = if det > 0.0 { 1 } else { -1 };
        Self {
            s: dx * (flip as f32 / k),
            t: dy * (flip as f32 / l),
            flip,
            valid: true,
            flat: false,
        }
    }
}

#[derive(Clone, Copy)]
struct Sample {
    id: u32,
    along: Vec3,
    across: Vec3,
    term: Vec3,
    active: bool,
}

impl Sample {
    #[inline]
    fn at(i: usize, pts: &[Point], ix: &[u16]) -> Self {
        let start = i - i % 3;
        let [a, b, c] = std::array::from_fn(|j| pts[ix[start + j] as usize]);
        let basis = Basis::of(a, b, c);
        let center = pts[ix[i] as usize];
        let n = center.n;
        let along = unit(plane(basis.s, n));
        let across = unit(plane(basis.t, n));
        let a = unit(plane(pts[ix[prev(i)] as usize].xyz - center.xyz, n));
        let b = unit(plane(pts[ix[next(i)] as usize].xyz - center.xyz, n));
        let w = (f64::from(a.dot(b).clamp(-1., 1.))).acos() as f32;
        Self {
            id: i as u32,
            along,
            across,
            term: along * w,
            active: basis.valid,
        }
    }
    #[inline]
    fn includes(&self, q: &Self) -> bool {
        !q.active || !self.active || self.id == q.id || (self.along.dot(q.along) > -1.0 && self.across.dot(q.across) > -1.0)
    }
}

struct Mesh<'a> {
    points: &'a [Point],
    corners: &'a [u16],
    map: &'a [u16],
    face: &'a MeshFace,
    base: &'a [Vertex],
    scale: Vec3,
    bind: Option<Mat4>,
}

impl Mesh<'_> {
    #[inline]
    fn pack(&self, corner: usize, tangent: Vec3, hand: i8) -> i8 {
        let mut t = (tangent * self.scale).normalize_or(Vec3::X);
        if let Some(matrix) = self.bind {
            t = matrix.transform_vector3(t).normalize_or(Vec3::X);
        }
        let source = self.face.indices[corner] as usize;
        pack_tangent(self.base[source].normal, t.to_array(), hand as f32)
    }

    /// None when comparing its corners two by two is too much `work`.
    fn shade(&self, members: &mut [Sample], flip: i8, codes: &mut [i8], work: &mut Work) -> Option<()> {
        members.sort_unstable_by_key(|s| s.id);
        let mut sum = Vec3::ZERO;
        let mut shared = true;
        let lead = members[0];
        let normal = self.base[self.face.indices[lead.id as usize] as usize].normal;
        let mut single_normal = true;
        for q in &*members {
            if q.active {
                sum += q.term;
                shared = shared
                    && q.along.dot(lead.along) > 0.01
                    && q.across.dot(lead.across) > 0.01
                    && q.along.length_squared() <= 1.00001
                    && q.across.length_squared() <= 1.00001;
            }
            single_normal &= self.base[self.face.indices[q.id as usize] as usize].normal == normal;
        }
        let t = unit(sum);
        let code = self.pack(lead.id as usize, t, flip);
        if shared && !single_normal {
            for m in members {
                codes[m.id as usize] = self.pack(m.id as usize, t, flip);
            }
            return Some(());
        }
        if shared && single_normal {
            for m in members {
                codes[m.id as usize] = code;
            }
            return Some(());
        }
        work.take(members.len().saturating_mul(members.len()))?;
        if members.len() >= 96
            && members
                .iter()
                .all(|q| !q.active || (q.along.length_squared() <= 1.00001 && q.across.length_squared() <= 1.00001))
        {
            self.large_fan(members, flip, t, codes);
            return Some(());
        }
        for item in &*members {
            if single_normal && members.iter().all(|q| item.includes(q)) {
                codes[item.id as usize] = code;
            } else {
                let mut part = Vec3::ZERO;
                for q in &*members {
                    if q.active && item.includes(q) {
                        part += q.term;
                    }
                }
                codes[item.id as usize] = self.pack(item.id as usize, unit(part), flip);
            }
        }
        Some(())
    }

    /// A collapsed corner inherits the first live tangent at its point.
    /// Different GPU normals can weld after scaling into upload space.
    /// Only those points need the direction before it is packed.
    fn collapsed_sources(&self, triangles: &[Triangle]) -> (Vec<u32>, std::collections::BTreeMap<u32, (Vec3, i8)>) {
        let mut directions = std::collections::BTreeMap::new();
        if !triangles.iter().any(|a| a.flat) {
            return (Vec::new(), directions);
        }
        let mut live = vec![NONE; self.points.len()];
        for (c, &slot) in self.corners.iter().enumerate() {
            if !triangles[c / 3].flat && live[slot as usize] == NONE {
                live[slot as usize] = c as u32;
            }
        }
        if self.points.len() < self.base.len() {
            let normal = |i: usize| self.base[self.face.indices[i] as usize].normal;
            for (c, &slot) in self.corners.iter().enumerate() {
                let from = live[slot as usize];
                if triangles[c / 3].flat && from != NONE && normal(c) != normal(from as usize) {
                    directions.insert(from, (Vec3::X, -1));
                }
            }
        }
        (live, directions)
    }

    /// None past the `Work` allowed to the face.
    fn generate(&self, patches: Option<&[grid::Patch]>) -> Option<Vec<i8>> {
        let mut work = Work::of(self.corners.len());
        let (mut triangles, records) = self.accumulate();
        let mut mates = patches
            .and_then(|p| grid::alternate_partners(p, self.corners, &triangles))
            .unwrap_or_else(|| partners(self.corners, &triangles, self.points.len()));
        tail_edges(self, &triangles, &mut mates, &mut work)?;
        let simple = self.simple_codes(&records, &mates);
        drop(records);
        let mut codes: Vec<_> = self.corners.iter().map(|&v| simple[v as usize]).collect();
        if !simple.contains(&UNSET) {
            return Some(codes);
        }
        let (live, mut directions) = self.collapsed_sources(&triangles);
        // Walk unresolved fans iteratively. A corner belongs to a single
        // oriented component. Invalid UVs inherit the first incident orientation.
        let mut to_visit = Vec::with_capacity(16);
        let mut batch = Vec::with_capacity(16);
        for f in 0..triangles.len() {
            let basis = triangles[f];
            if !basis.valid {
                continue;
            }
            for start in 3 * f..3 * f + 3 {
                if codes[start] != UNSET {
                    continue;
                }
                batch.clear();
                to_visit.push(start);
                while let Some(c) = to_visit.pop() {
                    if codes[c] != UNSET {
                        continue;
                    }
                    let tri = &mut triangles[c / 3];
                    if tri.flip == 0 {
                        tri.flip = basis.flip
                    }
                    if tri.flip != basis.flip {
                        continue;
                    }
                    codes[c] = 0;
                    batch.push(Sample::at(c, self.points, self.corners));
                    let right = mates[c];
                    let left = mates[prev(c)];
                    if right != NONE {
                        to_visit.push(next(right as usize));
                    }
                    if left != NONE {
                        to_visit.push(left as usize);
                    }
                }
                self.shade(&mut batch, basis.flip, &mut codes, &mut work)?;
                // Mixed normals always take this path. shade sorted the
                // fan in corner order, so only its lead can be a source.
                if !directions.is_empty()
                    && let Some(direction) = directions.get_mut(&batch[0].id)
                {
                    let mut sum = Vec3::ZERO;
                    for q in &batch {
                        if q.active && batch[0].includes(q) {
                            sum += q.term;
                        }
                    }
                    *direction = (unit(sum), basis.flip);
                }
            }
        }
        if live.is_empty() {
            if codes.contains(&UNSET) {
                for (i, c) in codes.iter_mut().enumerate() {
                    if *c == UNSET {
                        *c = self.pack(i, Vec3::X, -1)
                    }
                }
            }
            return Some(codes);
        }
        for (c, code) in codes.iter_mut().enumerate() {
            if *code == UNSET && !triangles[c / 3].flat {
                *code = self.pack(c, Vec3::X, -1);
            }
        }
        for (c, &slot) in self.corners.iter().enumerate() {
            if triangles[c / 3].flat {
                let from = live[slot as usize];
                codes[c] = if let Some(&(t, flip)) = directions.get(&from) {
                    self.pack(c, t, flip)
                } else if from != NONE {
                    codes[from as usize]
                } else {
                    self.pack(c, Vec3::X, -1)
                };
            }
        }
        Some(codes)
    }
}

pub(super) fn build(face: &MeshFace, base: &mut [Vertex], bind: Option<Mat4>) -> Option<Layout> {
    let len = face.positions.len();
    let ix = &face.indices;
    if face.normals.len() != len
        || face.uvs.len() != len
        || base.len() != len
        || ix.len() < 3
        || !ix.len().is_multiple_of(3)
        || ix.len() >= NONE as usize
        || ix.iter().copied().max().is_some_and(|v| usize::from(v) >= len)
    {
        return None;
    }
    let mut scale = Vec3::from_array(face.normalized_scale.unwrap_or([1.0; 3]));
    if !scale.is_finite() || scale.min_element() <= 0.0 {
        scale = Vec3::ONE;
    }
    // A single rectangular grid has unique UVs. Across several
    // patches we must still detect shared endpoints. Keep those
    // normalized points even when a collapsed triangle, a tie or a
    // mirrored UV prevents using implicit grid adjacency.
    let layout = grid::patches(face);
    let (pts, mut map) = if layout.as_ref().is_some_and(|p| p.len() == 1) {
        let mut pts = Vec::with_capacity(len);
        for i in 0..len {
            pts.push(Point::read(face, i, scale)?);
        }
        (pts, Vec::new())
    } else {
        points(face, scale)?
    };
    if pts.len() == len
        && let Some(patches) = layout.as_deref()
        && let Some(data) = grid::regular(face, base, scale, bind, patches, &pts)
    {
        return Some(Layout::Indexed(data));
    }
    if map.is_empty() {
        map.extend((0..len).map(|p| p as u16))
    }
    // When no shading vertices were merged, the original u16
    // stream is already the adjacency stream.
    let remapped: Vec<u16>;
    let corners = if pts.len() == map.len() {
        ix.as_slice()
    } else {
        remapped = ix.iter().map(|&v| map[v as usize]).collect();
        &remapped
    };
    let mesh = Mesh {
        face,
        base,
        map: &map,
        points: &pts,
        corners,
        scale,
        bind,
    };
    let bytes = mesh.generate(layout.as_deref());
    Some(if let Some(welded) = bytes.and_then(|bytes| emit(base, ix, bytes.into_iter())) {
        Layout::Indexed(welded)
    } else {
        pack_volume_tangents(base, ix);
        Layout::Original
    })
}
