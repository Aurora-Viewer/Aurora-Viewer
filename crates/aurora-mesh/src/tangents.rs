// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] llmath/llvolume.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/app_settings/shaders/class1/avatar/avatarSkinV.glsl,
//     newview/app_settings/shaders/class1/avatar/objectSkinV.glsl,
//     newview/app_settings/shaders/class1/deferred/materialV.glsl
//     Copyright (C) 2007, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from October
// 2026 on (dates in the Git history). LGPL 2.1 code is distributed here under
// GPL-3.0-or-later.
// See NOTICE.md.
//
// The rules of these tangents are those of MikkTSpace, which this module and its folder follow to the last bit with code of their own: it
// is an altered version, not the original software. The notices of the reference and of Bevy MikkTSpace 1.0.0, also in NOTICE.md:
/*
Copyright (C) 2011 by Morten S. Mikkelsen

This software is provided 'as-is', without any express or implied
warranty.  In no event will the authors be held liable for any damages
arising from the use of this software.

Permission is granted to anyone to use this software for any purpose,
including commercial applications, and to alter it and redistribute it
freely, subject to the following restrictions:

1. The origin of this software must not be misrepresented; you must not
   claim that you wrote the original software. If you use this software
   in a product, an acknowledgment in the product documentation would be
   appreciated but is not required.
2. Altered source versions must be plainly marked as such, and must not be
   misrepresented as being the original software.
3. This notice may not be removed or altered from any source distribution.

Copyright (c) 2017 The mikktspace Library Developers

Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
*/

//! Tangents of a mesh face, one byte per vertex, with the vertices whose corners disagree split: exactly the bytes of the generator
//! this one replaces, in one pass over the triangles and one over the vertices.
//!
//! Each triangle is poured into its three points: a weighted tangent added to the point's sum, and one slot that names the two
//! neighbouring points. A point whose slots link up into one ring, open or closed, with one hand and tangents all on one side of
//! some axis, is finished: its sum is its tangent. The others (seams, mirrors, edges of more than two triangles) have their fans
//! worked out alone, as sets of bits up to 32 corners (`small`), by the full rules beyond, or where the order of the whole face counts
//! (`fans`). Whether it does for the last point of the face is seen from its last few points (`last`).
//!
//! The fast path bounds triangles per face, angular comparisons in a fan,
//! and the work of replaying the final sort. A budget exit is explicit so
//! the viewer can still compute every seam with its general solver.

/// `held`: the bytes of memory that a set of vectors holds. Every field is named, so that a new one cannot be left out: vectors; sets of
/// vectors; what counts for nothing.
macro_rules! held {
    ($t:ty: $($v:ident)*; $($set:ident)*; $($not:ident)*) => {
        impl $t {
            pub(super) fn held(&self) -> usize {
                let Self { $($v,)* $($set,)* $($not: _,)* } = self;
                0 $(+ crate::tangents::room($v))* $(+ $set.held())*
            }
        }
    };
}

#[cfg(target_arch = "x86_64")]
mod avx;
#[cfg(target_arch = "x86_64")]
mod avx2;
mod exact;
mod fans;
mod kernels;
mod lanes;
mod last;
mod near;
mod small;
#[cfg(test)]
mod tests;

use crate::MeshFace;
use crate::cpu;
use crate::vertex::Vertex;
pub use exact::volume;
use fans::{Codes, Fans};
use glam::{Mat4, Vec3};
use kernels::{Load, MINUS, PLUS, Pack, Point, Record, Seats, Triangles};
use last::Last;
use near::Batch;
use small::Small;

/// The vertices of a face once split, its indices into them, and the vertex each one comes from.
#[derive(Debug, Default, Clone)]
pub struct Welded {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u16>,
    pub sources: Vec<u16>,
}

const NONE: u32 = u32::MAX;
/// The most vertices 16-bit indices can name.
const MOST_VERTICES: usize = 1 << 16;
/// The most triangles of a face that has tangents of its own, which take some 0.6 KB of memory each. The largest face seen has 84,200.
const MOST_FACE: usize = 1 << 20;

/// The number of a point, per corner.
trait PointId: Copy {
    fn index(self) -> usize;
}
impl PointId for u16 {
    #[inline(always)]
    fn index(self) -> usize {
        usize::from(self)
    }
}
impl PointId for u32 {
    #[inline(always)]
    fn index(self) -> usize {
        self as usize
    }
}

#[inline(always)]
fn bit(set: &[u8], i: usize) -> bool {
    set[i / 8] >> (i % 8) & 1 != 0
}

/// A face as the slow parts read it.
struct Face<'a> {
    records: &'a [Record],
    indices: &'a [u16],
    /// Triangles.
    count: usize,
    mirrored: &'a [u8],
    unmapped: &'a [u8],
    collapsed: &'a [u8],
    unmapped_list: &'a [u32],
    collapsed_list: &'a [u32],
    /// The box of the corners' positions, when the kernels know it.
    extent: Option<(Vec3, Vec3)>,
}

/// From a tangent of the working space to a code.
struct Frame<'a> {
    scale: Vec3,
    bind: Option<&'a Mat4>,
}
impl Frame<'_> {
    fn code(&self, normal: [i8; 4], sum: [f32; 4]) -> i8 {
        exact::code(normal, Vec3::new(sum[0], sum[1], sum[2]), sum[3] < 0.0, self.scale, self.bind)
    }
}

/// The working memory of [`generate`], kept from one face to the next. One per thread.
#[derive(Default)]
pub struct Scratch {
    batch: Option<Box<Batch>>,
    records: Vec<Record>,
    points: Vec<Point>,
    hashes: Vec<u32>,
    table: Vec<u16>,
    links: Vec<u16>,
    suspects: Vec<u32>,
    /// The first of the vertices equal to each one, and the indices through it.
    same: Vec<u16>,
    merged: Vec<u16>,
    split: Vec<u32>,
    mirrored: Vec<u8>,
    unmapped: Vec<u8>,
    collapsed: Vec<u8>,
    unmapped_list: Vec<u32>,
    collapsed_list: Vec<u32>,
    seats: Vec<[u32; 8]>,
    more: Vec<(u32, u32)>,
    listed: Vec<u32>,
    extras: Vec<(u32, u32)>,
    doubtful: Vec<u32>,
    code: Vec<i8>,
    source: Vec<u16>,
    moved: Vec<(u32, u32)>,
    first: Vec<u32>,
    narrow: Vec<u16>,
    wide: Vec<u32>,
    order: Vec<u32>,
    last: Last,
    fans: Fans,
    small: Small,
    after: Vec<u64>,
    /// Points to add to `listed`.
    unlisted: Vec<u32>,
}

held!(Scratch:
    records points hashes table links suspects same merged split mirrored unmapped collapsed unmapped_list collapsed_list seats more
    listed extras doubtful code source moved first narrow wide order after unlisted;
    last fans small;
    batch
);

impl Scratch {
    /// The memory a thread keeps from one face to the next: what a welded face of 32,768 triangles needs. Each kind of large face makes
    /// other tables grow, up to some 50 MB for one thread that has seen them all.
    const KEPT: usize = 4 << 20;

    /// To call after a face: gives the memory back when it is past what is kept. A small face adds too little to look at each time.
    pub fn trim(&mut self, face: &MeshFace) {
        if (face.indices.len() > 3 * 1024 || face.positions.len() > 4096) && self.held() > Self::KEPT {
            *self = Self::default();
        }
    }
}

fn room<T>(v: &Vec<T>) -> usize {
    v.capacity() * size_of::<T>()
}

fn grown<T: Clone + Default>(v: &mut Vec<T>, n: usize) -> &mut [T] {
    if v.len() < n {
        v.resize(n, T::default());
    }
    &mut v[..n]
}

fn filled<T: Clone>(v: &mut Vec<T>, n: usize, x: T) -> &mut [T] {
    v.clear();
    v.resize(n, x);
    v
}

/// The tangents of `face` on its base `vertices` (one per position, whose bind matrix is `bind`), in the fourth byte of the normals.
///
/// `None` when the face has no tangents: unusable data, and `vertices` is untouched; or more than 65,536 vertices once split (or an
/// index past `vertices`, or a face past the limits of the module's head), and `vertices` has the simpler volume tangents, unsplit.
pub fn generate(face: &MeshFace, vertices: &mut [Vertex], bind: Option<Mat4>, scratch: &mut Scratch) -> Option<Welded> {
    match prepare(face, vertices, bind, scratch) {
        Ok(welded) => welded,
        Err(_) => {
            exact::volume(vertices, &face.indices);
            None
        }
    }
}

/// A split outside the 16-bit index range needs unsplit volume tangents.
/// Exceeding the work budget of a fast kernel is a different condition:
/// the viewer can still compute every seam using the general algorithm.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Limit {
    Split,
    Work,
}

/// Compute the welded geometry without changing the input vertices. Missing
/// or invalid attributes give no tangent. Never approximate a difficult fan.
pub fn prepare(face: &MeshFace, vertices: &[Vertex], bind: Option<Mat4>, scratch: &mut Scratch) -> Result<Option<Welded>, Limit> {
    let n = face.positions.len();
    if face.normals.len() != n || face.uvs.len() != n {
        return Ok(None);
    }
    let s = scratch;
    let path = cpu::path();
    let (indices, left) = face.indices.as_chunks::<3>();
    let (count, indices) = (indices.len(), indices.as_flattened());
    // SAFETY: the processor has the instructions of `path`, here and below.
    let (top, in_order) = unsafe { kernels::run_scan(path, indices) };
    // One or two indices left at the end count for nothing else.
    if count > 0 && usize::from(top) >= n || left.iter().any(|&i| usize::from(i) >= n) {
        return Ok(None);
    }
    let scale = face.normalized_scale.map_or(Vec3::ONE, Vec3::from_array);
    let scale = if scale.is_finite() && scale.cmpgt(Vec3::ZERO).all() {
        scale
    } else {
        Vec3::ONE
    };
    // The vertices the triangles can name; those after are only checked.
    let used = if count == 0 { 0 } else { usize::from(top) + 1 };
    let room = used.next_multiple_of(8);
    let load = Load {
        positions: &face.positions[..used],
        normals: &face.normals[..used],
        uvs: &face.uvs[..used],
        scale,
        records: grown(&mut s.records, room).as_mut_ptr(),
        // The search of equal vertices reads the hash of any 16-bit number.
        hashes: grown(&mut s.hashes, MOST_VERTICES).as_mut_ptr(),
    };
    // SAFETY: the slices have one length and the outputs its next multiple of 8, aligned by their types.
    let seen = unsafe { kernels::run_load(path, &load) };
    // (products only where there is a scale: those of subnormal numbers are a hundred times slower)
    let scaled = |p: Vec3| if scale == Vec3::ONE { p } else { p * scale };
    let rest = |i: usize| {
        scaled(Vec3::from_array(face.positions[i])).is_finite()
            && Vec3::from_array(face.normals[i]).is_finite()
            && glam::Vec2::from_array(face.uvs[i]).is_finite()
    };
    if !seen.finite || !(used..n).all(rest) {
        return Ok(None);
    }
    if count == 0 {
        return Ok(Some(Welded::default()));
    }
    // The scan above already found the maximum over complete triangles.
    if count > MOST_FACE || usize::from(top) >= vertices.len() {
        return Err(Limit::Work);
    }

    let peak = seen.low.abs().max(seen.high.abs()).max_element();
    let merged = merge(
        &s.records[..used],
        &s.hashes,
        &mut s.table,
        &mut s.links,
        &mut s.suspects,
        &mut s.same,
    );
    if merged {
        s.merged.clear();
        s.merged.extend(indices.iter().map(|&i| s.same[usize::from(i)]));
    }
    let of: &[u16] = if merged { &s.merged } else { indices };

    let bytes = count / 8 + 1;
    s.unmapped_list.clear();
    s.collapsed_list.clear();
    s.more.clear();
    let mut triangles = Triangles {
        records: s.records.as_ptr(),
        points: grown(&mut s.points, room).as_mut_ptr(),
        used,
        seats: grown(&mut s.seats, used).as_mut_ptr(),
        more: &mut s.more,
        corners: of.as_ptr(),
        count,
        mirrored: grown(&mut s.mirrored, bytes).as_mut_ptr(),
        unmapped: grown(&mut s.unmapped, bytes).as_mut_ptr(),
        collapsed: grown(&mut s.collapsed, bytes).as_mut_ptr(),
        batch: s.batch.get_or_insert_default(),
        unmapped_list: &mut s.unmapped_list,
        collapsed_list: &mut s.collapsed_list,
    };
    // SAFETY: `of` holds 3 * count numbers below `used`, the length of the records and points; the bit sets have the room.
    unsafe { kernels::run_triangles(path, &mut triangles) };
    s.more.sort_unstable();
    for own in s.more.chunk_by(|a, b| a.0 == b.0) {
        s.points[own[0].0 as usize].many = 8 + own.len() as u32;
    }
    let seats = Seats {
        first: &s.seats[..used],
        more: &s.more,
    };

    let mut part = Face {
        records: &s.records[..used],
        indices,
        count,
        mirrored: &s.mirrored[..bytes],
        unmapped: &s.unmapped[..bytes],
        collapsed: &s.collapsed[..bytes],
        unmapped_list: &s.unmapped_list,
        collapsed_list: &s.collapsed_list,
        // Without holes in the numbering, every vertex loaded is at some corner.
        extent: in_order.then_some((seen.low, seen.high)),
    };
    let frame = Frame {
        scale,
        bind: bind.as_ref(),
    };
    s.code.clear();
    s.code.resize(room, 0);
    s.source.clear();
    s.moved.clear();
    s.first.clear();
    s.first.resize(used, NONE);
    // Beyond 2^24, and with normals that are not of unit length, the kernels' bounds do not hold; beyond 2^126 the points themselves are
    // special; and a point's count has 17 bits.
    if peak < (1u64 << 24) as f32 && !seen.faint && count <= kernels::MOST_TRIANGLES {
        let points = &mut s.points[..used];
        // An unmapped triangle takes the hand of the first fan that meets it: settled when its points know one hand only.
        for &t in part.unmapped_list {
            let at = [0, 1, 2].map(|k| usize::from(of[3 * t as usize + k]));
            let hands = at.iter().fold(0, |h, &i| h | points[i].state) & (PLUS | MINUS);
            if hands == PLUS | MINUS {
                at.iter().for_each(|&i| {
                    points[i].state |= kernels::FAIL_S;
                    points[i].spare = small::HARD;
                });
            }
        }
        let listed = grown(&mut s.listed, used);
        let after = grown(&mut s.after, used);
        // SAFETY: `points` was filled by `run_triangles` for these triangles; `listed` and `after` have one place per point.
        let (mut n, all) = unsafe { kernels::run_rings(path, points.as_mut_ptr(), used, listed.as_mut_ptr(), after.as_mut_ptr()) };
        if all {
            // Every vertex loaded is at some corner.
            part.extent = Some((seen.low, seen.high));
        }
        s.last.point = None;
        let doubt = s.last.search(path, &part, of, points, seats);
        if doubt == last::Doubt::Order {
            if !s.last.replay(&part, of, used, false) {
                return Err(Limit::Work);
            }
            if let Some(h) = s.last.point {
                // Not ordinary rings, nor the points at the other ends.
                s.unlisted.clear();
                s.unlisted.extend(s.last.edges.iter().map(|e| e.upper).chain([h]));
                s.unlisted.iter().for_each(|&i| points[i as usize].spare = small::HARD);
                s.unlisted
                    .retain(|&i| points[i as usize].state & (PLUS | MINUS) != 0 && listed[..n].binary_search(&i).is_err());
                s.unlisted.sort_unstable();
                s.unlisted.dedup();
                // The two lists into one, from the end.
                let (mut from, mut to) = (n, n + s.unlisted.len());
                n = to;
                while let Some(&i) = s.unlisted.last() {
                    to -= 1;
                    if from > 0 && listed[from - 1] > i {
                        from -= 1;
                        (listed[to], after[to]) = (listed[from], after[from]);
                    } else {
                        (listed[to], after[to]) = (i, u64::MAX);
                        s.unlisted.pop();
                    }
                }
            }
        }
        if merged {
            for i in 0..used {
                let of = points[usize::from(s.same[i])];
                (points[i].sum, points[i].state) = (of.sum, of.state);
            }
        }
        let pack = Pack {
            sums: s.points.as_ptr().cast(),
            sum_stride: size_of::<Point>(),
            normals: vertices.as_ptr().cast::<u8>().wrapping_add(std::mem::offset_of!(Vertex, normal)),
            normal_stride: size_of::<Vertex>(),
            count: used,
            scale,
            bind: bind.as_ref(),
            codes: s.code.as_mut_ptr(),
        };
        s.doubtful.clear();
        // SAFETY: every index is below `vertices.len()`, so are `used` vertices; `points` and `code` have the length rounded up to 8.
        unsafe { kernels::run_near_pack(path, &pack, &mut s.doubtful) };
        // Those too near the edge of a code are summed again, by the rule.
        let mut more = n;
        for &i in &s.doubtful {
            let p = if merged { u32::from(s.same[i as usize]) } else { i };
            if s.points[p as usize].state & (PLUS | MINUS) == 0 {
                s.code[i as usize] = frame.code(vertices[i as usize].normal, kernels::NO_FAN);
            } else if s.points[p as usize].spare & small::AGAIN == 0 && s.listed[..n].binary_search(&p).is_err() {
                s.points[p as usize].spare |= small::AGAIN;
                (s.listed[more], s.after[more]) = (p, small::WHOLE);
                more += 1;
            }
        }
        let (listed, after) = (&s.listed[..more], &s.after[..more]);
        s.code.truncate(used);
        if !listed.is_empty() {
            let mut codes = Codes {
                code: &mut s.code,
                source: &mut s.source,
                moved: &mut s.moved,
                first: &mut s.first,
            };
            // A collapsed triangle copies the first corner of its points: those are not for the short way.
            for &t in part.collapsed_list {
                (0..3).for_each(|k| s.points[usize::from(of[3 * t as usize + k])].spare = small::HARD);
            }
            s.small.run(
                path,
                &part,
                of,
                &s.points[..used],
                seats,
                listed,
                after,
                merged,
                &frame,
                vertices,
                &mut codes,
            );
            let hard = &s.small.hard;
            if !hard.is_empty()
                && s.fans
                    .run(path, &part, of, used, hard, &s.last, &frame, vertices, &mut codes)
                    .is_none()
            {
                return Err(Limit::Work);
            }
        }
    } else {
        // Every point through the full rules.
        s.code.truncate(used);
        let mut codes = Codes {
            code: &mut s.code,
            source: &mut s.source,
            moved: &mut s.moved,
            first: &mut s.first,
        };
        let done = if peak < (1u128 << 126) as f32 {
            if !s.last.replay(&part, of, used, false) {
                return Err(Limit::Work);
            }
            s.listed.clear();
            s.listed.extend(0..used as u32);
            s.fans.run(path, &part, of, used, &s.listed, &s.last, &frame, vertices, &mut codes)
        } else {
            s.last.split(&part, of, &mut s.split);
            if !s.last.replay(&part, &s.split, 3 * count, true) {
                return Err(Limit::Work);
            }
            s.listed.clear();
            s.listed.extend(0..3 * count as u32);
            s.fans
                .run(path, &part, &s.split, 3 * count, &s.listed, &s.last, &frame, vertices, &mut codes)
        };
        if done.is_none() {
            return Err(Limit::Work);
        }
    }

    // Numbers by first use.
    let ids = used + s.source.len();
    // (many short runs of vertices would cost more to insert than numbering everything again)
    let inserted = if in_order && !s.moved.is_empty() && ids <= MOST_VERTICES && s.source.len() * 64 <= used {
        insert(indices, used, &s.source, &s.moved, &s.code, vertices, &mut s.extras, &mut s.narrow)
    } else {
        None
    };
    let out = if inserted.is_some() {
        inserted
    } else if in_order && s.moved.is_empty() {
        let code = &s.code[..used];
        Some(Welded {
            vertices: vertices[..used].iter().zip(code).map(|(v, &c)| coded(v, c)).collect(),
            indices: indices.to_vec(),
            sources: (0..used).map(|i| i as u16).collect(),
        })
    } else if s.moved.is_empty() {
        weld(indices, ids, used, &s.source, &s.code, vertices, &mut s.first, &mut s.order)
    } else if ids <= MOST_VERTICES {
        s.narrow.clear();
        s.narrow.extend_from_slice(indices);
        s.moved.iter().for_each(|&(c, v)| s.narrow[c as usize] = v as u16);
        weld(&s.narrow, ids, used, &s.source, &s.code, vertices, &mut s.first, &mut s.order)
    } else {
        s.wide.clear();
        s.wide.extend(indices.iter().map(|&i| u32::from(i)));
        s.moved.iter().for_each(|&(c, v)| s.wide[c as usize] = v);
        weld(&s.wide, ids, used, &s.source, &s.code, vertices, &mut s.first, &mut s.order)
    };
    out.map(Some).ok_or(Limit::Split)
}

/// The corners whose point is marked, by number. `marked`: how many points are, to choose the way.
fn pick<T: PointId>(of: &[T], marks: &[u8], marked: usize, out: &mut Vec<u32>) {
    let mark = |p: T| marks[p.index()] != 0;
    out.clear();
    out.reserve(of.len() + 1);
    if marked * 16 < marks.len() {
        // Few: whole triangles are skipped.
        for (t, [a, b, c]) in of.as_chunks::<3>().0.iter().enumerate() {
            let m = [mark(*a), mark(*b), mark(*c)];
            if m[0] | m[1] | m[2] {
                out.extend((0..3).filter(|&k| m[k]).map(|k| (3 * t + k) as u32));
            }
        }
        return;
    }
    let mut n = 0;
    let to = out.as_mut_ptr();
    for (c, &p) in of.iter().enumerate() {
        // SAFETY: n <= c < of.len(), below the capacity reserved.
        unsafe { to.add(n).write(c as u32) };
        n += usize::from(mark(p));
    }
    // SAFETY: the first n <= of.len() places were written.
    unsafe { out.set_len(n) };
}

#[inline(always)]
fn coded(v: &Vertex, code: i8) -> Vertex {
    let mut v = *v;
    v.normal[3] = code;
    v
}

/// The same as [`weld`] when the corners already use the `used` vertices in order: each variant takes its place among them. `None` when a
/// variant is met before its vertex.
fn insert(
    corners: &[u16],
    used: usize,
    source: &[u16],
    moved: &[(u32, u32)],
    code: &[i8],
    vertices: &[Vertex],
    extras: &mut Vec<(u32, u32)>,
    number: &mut Vec<u16>,
) -> Option<Welded> {
    // The first corner of each variant, then the variants in the order of these.
    extras.clear();
    extras.extend((0..source.len() as u32).map(|e| (NONE, e)));
    for &(c, id) in moved {
        let first = &mut extras[id as usize - used].0;
        *first = c.min(*first);
    }
    extras.sort_unstable();
    let total = used + source.len();
    let mut out = Welded {
        vertices: Vec::with_capacity(total),
        indices: Vec::with_capacity(corners.len()),
        sources: Vec::with_capacity(total),
    };
    number.clear();
    // Copies the vertices from the first one not copied yet to `to`.
    let copy = |out: &mut Welded, number: &mut Vec<u16>, to: usize| {
        let (from, at) = (number.len(), out.vertices.len());
        out.vertices.extend_from_slice(&vertices[from..to]);
        out.vertices[at..]
            .iter_mut()
            .zip(&code[from..to])
            .for_each(|(v, &c)| v.normal[3] = c);
        out.sources.extend((from..to).map(|i| i as u16));
        number.extend((at..at + to - from).map(|i| i as u16));
    };
    let (mut seen, mut met) = (0, 0);
    for x in extras.iter_mut() {
        let v = source[x.1 as usize];
        // How many vertices are met before that corner.
        met = corners[seen..x.0 as usize].iter().fold(met, |m, &i| m.max(i));
        seen = x.0 as usize;
        if v > met || seen == 0 {
            return None;
        }
        copy(&mut out, number, usize::from(met) + 1);
        // From here on, the number of the variant.
        x.0 = out.vertices.len() as u32;
        out.vertices.push(coded(&vertices[usize::from(v)], code[used + x.1 as usize]));
        out.sources.push(v);
    }
    copy(&mut out, number, used);
    out.indices.extend(corners.iter().map(|&i| number[usize::from(i)]));
    extras.sort_unstable_by_key(|x| x.1);
    for &(c, id) in moved {
        out.indices[c as usize] = extras[id as usize - used].0 as u16;
    }
    Some(out)
}

/// The vertices (or variants) in the order the corners first use them. `None`: more than 16-bit indices can name.
fn weld<T: PointId>(
    corners: &[T],
    ids: usize,
    used: usize,
    source: &[u16],
    code: &[i8],
    vertices: &[Vertex],
    first: &mut Vec<u32>,
    order: &mut Vec<u32>,
) -> Option<Welded> {
    // `first` is all NONE up to `used`.
    first.resize(ids, NONE);
    let first = &mut first[..ids];
    let order = grown(order, ids + 1);
    let mut met = 0;
    let mut indices = Vec::with_capacity(corners.len());
    indices.extend(corners.iter().map(|&c| {
        let i = c.index();
        let known = first[i];
        order[met] = i as u32;
        let id = if known == NONE { met as u32 } else { known };
        met += usize::from(known == NONE);
        first[i] = id;
        id as u16
    }));
    if met > MOST_VERTICES {
        return None;
    }
    let order = &order[..met];
    let from = |i: u32| if (i as usize) < used { i as u16 } else { source[i as usize - used] };
    let sources: Vec<u16> = order.iter().map(|&i| from(i)).collect();
    let vertices = order
        .iter()
        .zip(&sources)
        .map(|(&i, &v)| coded(&vertices[usize::from(v)], code[i as usize]))
        .collect();
    Some(Welded {
        vertices,
        indices,
        sources,
    })
}

/// Looks for vertices with equal position, normal and uv. Answers whether there are any; `same` then holds the first of each class.
///
/// The table is never cleared: what it says of a slot counts only if it is a vertex already met whose hash leads there.
fn merge(
    records: &[Record],
    hashes: &[u32],
    table: &mut Vec<u16>,
    links: &mut Vec<u16>,
    suspects: &mut Vec<u32>,
    same: &mut Vec<u16>,
) -> bool {
    let n = records.len();
    let bits = (2 * n).next_power_of_two().trailing_zeros();
    let shift = 32 - bits;
    let hashes = &hashes[..n];
    let table = &mut grown(table, 1 << bits)[..1 << bits];
    let slot = |v: usize| (hashes[v] >> shift) as usize;
    let equal = |a: usize, b: usize| records[a].0 == records[b].0;
    if !twins(hashes, table, shift, suspects, equal) {
        return false;
    }
    let links = grown(links, n);
    let suspects = grown(suspects, n + 1);
    let mut found = 0;
    for (v, link) in links.iter_mut().enumerate() {
        let s = slot(v);
        let before = usize::from(table[s]).min(v);
        table[s] = v as u16;
        *link = before as u16;
        suspects[found] = v as u32;
        found += usize::from(before != v && slot(before) == s);
    }
    let mut any = false;
    let mut steps = 16 * n + 1024;
    for &v in &suspects[..found] {
        let v = v as usize;
        let s = slot(v);
        let mut at = usize::from(links[v]);
        loop {
            if hashes[at] == hashes[v] && equal(at, v) {
                if !any {
                    any = true;
                    same.clear();
                    same.extend((0..n).map(|i| i as u16));
                }
                same[v] = same[at];
                break;
            }
            let next = usize::from(links[at]);
            if next >= at || slot(next) != s {
                break;
            }
            at = next;
            steps -= 1;
            if steps == 0 {
                return merge_sorted(records, same);
            }
        }
    }
    any
}

/// Whether two vertices may be equal; if not, none are. Each signs its place in the table, then looks at the signature there: another one
/// is maybe its twin, or that of a twin. Those that find another start again among themselves with other bits of the hash. No step waits
/// for the one before.
fn twins(hashes: &[u32], table: &mut [u16], shift: u32, others: &mut Vec<u32>, equal: impl Fn(usize, usize) -> bool) -> bool {
    let n = hashes.len();
    let others = grown(others, n + 1);
    for (v, h) in hashes.iter().enumerate() {
        table[(h >> shift) as usize] = v as u16;
    }
    let mut left = 0;
    for (v, h) in hashes.iter().enumerate() {
        others[left] = v as u32;
        left += usize::from(table[(h >> shift) as usize] != v as u16);
    }
    for turn in [0, 16, 5] {
        let place = |v: u32| (hashes[v as usize].rotate_left(turn) >> shift) as usize;
        if turn != 0 {
            for &v in &others[..left] {
                table[place(v)] = v as u16;
            }
        }
        let mut still = 0;
        for k in 0..left {
            let v = others[k];
            let w = usize::from(table[place(v)]);
            if w != v as usize && hashes[w] == hashes[v as usize] && equal(w, v as usize) {
                return true;
            }
            others[still] = v;
            still += usize::from(w != v as usize);
        }
        left = still;
        if left < 2 {
            return false;
        }
    }
    let others = &mut others[..left];
    others.sort_unstable_by_key(|&v| hashes[v as usize]);
    others.windows(2).any(|w| hashes[w[0] as usize] == hashes[w[1] as usize])
}

/// The same by sorting, for vertices made to share their hashes.
#[cold]
fn merge_sorted(records: &[Record], same: &mut Vec<u16>) -> bool {
    let key = |i: u16| records[usize::from(i)].0.map(|x| (x + 0.0).to_bits());
    let mut order: Vec<u16> = (0..records.len()).map(|i| i as u16).collect();
    order.sort_unstable_by_key(|&i| (key(i), i));
    same.clear();
    same.resize(records.len(), 0);
    let mut any = false;
    for class in order.chunk_by(|&a, &b| key(a) == key(b)) {
        any |= class.len() > 1;
        class.iter().for_each(|&i| same[usize::from(i)] = class[0]);
    }
    any
}
