// Follows the rules of MikkTSpace, Copyright (C) 2011 Morten S. Mikkelsen (zlib) and (c) 2017 The mikktspace Library Developers (MIT):
// notices in ../tangents.rs and NOTICE.md.

//! The points that are not one ordinary ring: their fans, found and summed one point at a time by the full rules.
use super::kernels::{self, FAIL_S, FAIL_T, NO_FAN, Pack};
use super::last::Last;
use super::small::Weighed;
use super::{Face, Frame, NONE, PointId, Vertex, bit, filled, grown, pick};
use crate::cpu::Path;

/// Comparisons of two corners allowed to a face, some 1 ms of them with AVX, 3 or so without: a fan of 2,048 corners that all need them,
/// or many smaller ones. Past that the face has no tangents of its own. The most that one of 25,797 real faces asked for is 9,750, and a
/// level can hold 255 faces made to ask for them all.
const MOST_PAIRS: u64 = 1 << 22;

#[derive(Default)]
pub struct Fans {
    /// Rank + 1 of the listed points, 0 for the others.
    rank: Vec<u32>,
    marked: Vec<u8>,
    /// The corners at listed points, by number.
    found: Vec<u32>,
    /// Where each listed point starts in the lists below (by point, then by corner number).
    starts: Vec<u32>,
    corners: Vec<u32>,
    next: Vec<u32>,
    prev: Vec<u32>,
    /// The neighbours across the edges to the next and to the previous point.
    link_next: Vec<u32>,
    link_prev: Vec<u32>,
    /// The place of each `found` corner in the lists by point.
    place: Vec<u32>,
    queues: Vec<[u32; 4]>,
    chain: Vec<[u32; 2]>,
    /// The hand each unmapped triangle was given: 0 none yet, 1 or 2.
    given: Vec<u8>,
    stack: Vec<u32>,
    /// The sum each corner takes.
    sum_of: Vec<u32>,
    sums: Vec<[f32; 4]>,
    marks: Vec<u32>,
    /// When a fan needs the angular test: the first member of each fan, and the one after each corner.
    members: Vec<u32>,
    after: Vec<u32>,
    weighed: Weighed,
    /// One code to compute per pair (vertex, sum).
    job_of: Vec<u32>,
    last_job: Vec<u32>,
    jobs: Vec<(u16, u32)>,
    job_sums: Vec<Quad>,
    job_normals: Vec<u32>,
    job_codes: Vec<i8>,
    doubtful: Vec<u32>,
    /// The corners of collapsed triangles at listed points, with their job.
    copies: Vec<(u32, u32)>,
    /// The next variant of a vertex split in several codes.
    variants: Vec<u32>,
    cone: Cone,
}
#[derive(Clone, Copy, Default)]
#[repr(C, align(16))]
pub struct Quad(pub [f32; 4]);

/// The members of a fan that needs the angular test pair by pair, one list per component: tangent, bitangent, weighted tangent.
#[derive(Default)]
struct Cone {
    members: Vec<u32>,
    axes: [Vec<f32>; 9],
}

/// What the vertices end up with.
pub struct Codes<'a> {
    /// By vertex, then by variant: the numbers past the vertices are copies with another code.
    pub code: &'a mut Vec<i8>,
    /// The source vertex of each variant.
    pub source: &'a mut Vec<u16>,
    /// The corners that take a variant.
    pub moved: &'a mut Vec<(u32, u32)>,
    /// One `NONE` per vertex, given back as it was.
    pub first: &'a mut [u32],
}

pub fn dot(a: [f32; 4], b: [f32; 4]) -> f32 {
    (a[0] * b[0] + a[1] * b[1]) + a[2] * b[2]
}

held!(Fans:
    rank marked found starts corners next prev link_next link_prev place queues chain given stack sum_of sums marks members after job_of
    last_job jobs job_sums job_normals job_codes doubtful copies variants;
    weighed cone;
);

impl Cone {
    fn held(&self) -> usize {
        let Self { members, axes } = self;
        super::room(members) + axes.iter().map(super::room).sum::<usize>()
    }
}

impl Fans {
    /// Codes for all the corners at the `listed` points. `None`: more pairs to compare than allowed.
    pub fn run<T: PointId>(
        &mut self,
        path: Path,
        face: &Face,
        of: &[T],
        points: usize,
        listed: &[u32],
        last: &Last,
        frame: &Frame,
        vertices: &[Vertex],
        out: &mut Codes,
    ) -> Option<()> {
        self.gather(face, of, points, listed);
        self.link(points, listed, last);
        self.spread(face);
        self.weighed.run(path, face, &self.corners);
        self.add_up(path, face)?;
        self.pack(path, face, of, listed.len(), frame, vertices, out);
        Some(())
    }

    /// The corners at the listed points, grouped by point.
    fn gather<T: PointId>(&mut self, face: &Face, of: &[T], points: usize, listed: &[u32]) {
        let rank = filled(&mut self.rank, points, 0);
        let marks = filled(&mut self.marked, points, 0u8);
        for (j, &p) in listed.iter().enumerate() {
            rank[p as usize] = j as u32 + 1;
            marks[p as usize] = 1;
        }
        let of = &of[..3 * face.count];
        pick(of, marks, listed.len(), &mut self.found);
        if !face.collapsed_list.is_empty() {
            self.found.retain(|&c| !bit(face.collapsed, c as usize / 3));
        }
        let starts = filled(&mut self.starts, listed.len() + 2, 0);
        for &c in &self.found {
            starts[rank[of[c as usize].index()] as usize + 1] += 1;
        }
        // starts[j + 1]: where point j begins, moved to its end by the filling; so starts[j] is its beginning in the end.
        for j in 0..=listed.len() {
            starts[j + 1] += starts[j];
        }
        let n = self.found.len();
        let corners = filled(&mut self.corners, n, 0);
        let (next, prev) = (filled(&mut self.next, n, 0), filled(&mut self.prev, n, 0));
        let place = filled(&mut self.place, n, 0);
        for (&c, place) in self.found.iter().zip(place) {
            let at = &mut starts[rank[of[c as usize].index()] as usize];
            let (t, k) = (c as usize / 3 * 3, c as usize % 3);
            let i = *at as usize;
            *at += 1;
            corners[i] = c;
            next[i] = of[t + (k + 1) % 3].index() as u32;
            prev[i] = of[t + (k + 2) % 3].index() as u32;
            *place = i as u32;
        }
    }

    /// The neighbours of each corner around its point: on each edge the oldest waiting triangle takes the first that runs it the other way.
    fn link(&mut self, points: usize, listed: &[u32], last: &Last) {
        let n = self.corners.len();
        filled(&mut self.link_next, n, NONE);
        filled(&mut self.link_prev, n, NONE);
        for (j, &p) in listed.iter().enumerate() {
            let range = self.starts[j] as usize..self.starts[j + 1] as usize;
            if let Some(h) = last.point {
                self.link_last(range.clone(), p, h, last);
            }
            let (from, len) = (range.start, range.len());
            let (next, prev) = (&self.next[range.clone()], &self.prev[range.clone()]);
            let (link_next, link_prev) = (&mut self.link_next[range.clone()], &mut self.link_prev[range]);
            if len <= 32 {
                for i in 0..len {
                    let (a, b) = (next[i], prev[i]);
                    if let Some(w) = (0..i).find(|&w| prev[w] == a && link_prev[w] == NONE) {
                        (link_next[i], link_prev[w]) = ((from + w) as u32, (from + i) as u32);
                    }
                    if let Some(w) = (0..i).find(|&w| next[w] == b && link_next[w] == NONE) {
                        (link_prev[i], link_next[w]) = ((from + w) as u32, (from + i) as u32);
                    }
                }
                continue;
            }
            // Many corners: a queue per point at the other end, for each direction (first and last waiting).
            if self.queues.len() < points {
                self.queues.resize(points, [NONE; 4]);
            }
            let chain = grown(&mut self.chain, len);
            // The numbers past the points are the edges `link_last` has settled.
            let queues = &mut self.queues;
            for i in 0..len {
                for (side, x) in [next[i], prev[i]].into_iter().enumerate() {
                    let Some(q) = queues.get_mut(x as usize) else { continue };
                    let w = q[2 * (side ^ 1)];
                    if w != NONE {
                        q[2 * (side ^ 1)] = chain[w as usize][side ^ 1];
                        let (mine, theirs) = if side == 0 {
                            (&mut link_next[i], &mut link_prev[w as usize])
                        } else {
                            (&mut link_prev[i], &mut link_next[w as usize])
                        };
                        (*mine, *theirs) = (from as u32 + w, (from + i) as u32);
                    } else {
                        chain[i][side] = NONE;
                        if q[2 * side] == NONE {
                            q[2 * side] = i as u32;
                        } else {
                            chain[q[2 * side + 1] as usize][side] = i as u32;
                        }
                        q[2 * side + 1] = i as u32;
                    }
                }
            }
            for &x in next.iter().chain(prev) {
                if let Some(q) = queues.get_mut(x as usize) {
                    *q = [NONE; 4];
                }
            }
        }
    }

    /// The edges of the last point `h` met around `p`: linked as `last` says, then hidden from the usual rule.
    #[cold]
    fn link_last(&mut self, range: std::ops::Range<usize>, p: u32, h: u32, last: &Last) {
        for i in range.clone() {
            let t = self.corners[i] / 3;
            let Ok(e) = last.edges.binary_search_by_key(&t, |e| e.triangle) else {
                continue;
            };
            let e = last.edges[e];
            let other = if p == h {
                e.upper
            } else if p == e.upper {
                h
            } else {
                continue;
            };
            let partner = if e.partner == NONE {
                NONE
            } else {
                // (a point's corners are listed by number)
                let own = &self.corners[range.clone()];
                let w = own.partition_point(|c| c / 3 < e.partner);
                own.get(w)
                    .filter(|&c| c / 3 == e.partner)
                    .map_or(NONE, |_| (range.start + w) as u32)
            };
            if self.next[i] == other {
                self.next[i] = NONE;
                self.link_next[i] = partner;
            } else {
                self.prev[i] = NONE - 1;
                self.link_prev[i] = partner;
            }
        }
    }

    /// The fans, each a new sum: from the first healthy corner without one, through the links between corners of one hand.
    fn spread(&mut self, face: &Face) {
        let n = self.corners.len();
        filled(&mut self.sum_of, n, 0);
        self.sums.clear();
        // Sum 0: no fan.
        self.sums.push(NO_FAN);
        let mixed = !face.unmapped_list.is_empty();
        if mixed {
            filled(&mut self.given, face.count, 0);
        }
        for i in 0..n {
            // Unmapped triangles take the hand of the first fan that meets them: the fans must start in the order of the corners.
            let i = if mixed { self.place[i] as usize } else { i };
            let t = self.corners[i] as usize / 3;
            if self.sum_of[i] != 0 || bit(face.unmapped, t) {
                continue;
            }
            let hand = bit(face.mirrored, t);
            let fan = self.sums.len() as u32;
            self.sums.push([0.0, 0.0, 0.0, if hand { -1.0 } else { 1.0 }]);
            self.sum_of[i] = fan;
            self.stack.push(i as u32);
            while let Some(m) = self.stack.pop() {
                for w in [self.link_next[m as usize], self.link_prev[m as usize]] {
                    if w == NONE || self.sum_of[w as usize] != 0 {
                        continue;
                    }
                    let t = self.corners[w as usize] as usize / 3;
                    let joins = if mixed && bit(face.unmapped, t) {
                        let g = &mut self.given[t];
                        if *g == 0 {
                            *g = 1 + u8::from(hand);
                        }
                        *g == 1 + u8::from(hand)
                    } else {
                        bit(face.mirrored, t) == hand
                    };
                    if joins {
                        self.sum_of[w as usize] = fan;
                        self.stack.push(w);
                    }
                }
            }
        }
    }

    /// The sum of each fan, and those of the corners that do not get along with all of theirs.
    fn add_up(&mut self, path: Path, face: &Face) -> Option<()> {
        let fans = self.sums.len();
        filled(&mut self.marks, fans, 0);
        let mapped = face.unmapped_list.is_empty();
        for (i, &fan) in self.sum_of.iter().enumerate() {
            if fan == 0 || !(mapped || !bit(face.unmapped, self.corners[i] as usize / 3)) {
                continue;
            }
            let w = self.weighed.weights[i].0;
            let sum = &mut self.sums[fan as usize];
            *sum = [sum[0] + w[0], sum[1] + w[1], sum[2] + w[2], sum[3]];
            self.marks[fan as usize] |= self.weighed.marks[i];
        }
        let fails = |m: u32| m & FAIL_S == FAIL_S || m & FAIL_T == FAIL_T;
        if !self.marks.iter().any(|&m| fails(m)) {
            return Some(());
        }
        // A point can have as many fans as corners: each finds its members by a chain, not among all of them.
        let members = filled(&mut self.members, fans, NONE);
        let after = filled(&mut self.after, self.sum_of.len(), NONE);
        for (i, &fan) in self.sum_of.iter().enumerate().rev() {
            after[i] = std::mem::replace(&mut members[fan as usize], i as u32);
        }
        let mut pairs = 0;
        for i in 0..self.sum_of.len() {
            // (past `fans`: the sums of the corners that do not get along with theirs)
            let fan = self.sum_of[i] as usize;
            if fan == 0 || fan >= fans || !fails(self.marks[fan]) {
                continue;
            }
            self.marks[fan] = 0;
            self.cut(path, face, fan as u32, &mut pairs)?;
        }
        Some(())
    }

    /// The angular test on one fan.
    fn cut(&mut self, path: Path, face: &Face, fan: u32, pairs: &mut u64) -> Option<()> {
        let cone = &mut self.cone;
        cone.members.clear();
        let mut i = self.members[fan as usize];
        while i != NONE {
            if !bit(face.unmapped, self.corners[i as usize] as usize / 3) {
                cone.members.push(i);
            }
            i = self.after[i as usize];
        }
        let vectors = |m: u32| (self.weighed.tangents[m as usize].0, self.weighed.bitangents[m as usize].0);
        // All clearly on the side of the first: any two are less than 178.9 degrees apart, none fails.
        let (s0, u0) = vectors(cone.members[0]);
        let clear = |a: [f32; 4], b: [f32; 4]| dot(a, b) > 0.01 && dot(a, a) <= 1.00001;
        if cone.members.iter().all(|&m| clear(vectors(m).0, s0) && clear(vectors(m).1, u0)) {
            return Some(());
        }
        let n = cone.members.len();
        *pairs += (n * n) as u64;
        if *pairs > MOST_PAIRS {
            return None;
        }
        for (k, axis) in cone.axes.iter_mut().enumerate() {
            axis.clear();
            axis.extend(cone.members.iter().map(|&m| match k / 3 {
                0 => vectors(m).0[k],
                1 => vectors(m).1[k - 3],
                _ => self.weighed.weights[m as usize].0[k - 6],
            }));
            axis.resize(n.next_multiple_of(8), 0.0);
        }
        let hand = self.sums[fan as usize][3];
        let axes = cone.axes.each_ref().map(|a| a.as_ptr());
        for (from, eight) in (0..n).step_by(8).zip(cone.members.chunks(8)) {
            let mut sums = [[0.0; 8]; 3];
            // SAFETY: the nine lists have `n` numbers and room up to a multiple of 8; `from` is one below `n`.
            let fails = unsafe { kernels::run_cone(path, &axes, n, from, &mut sums) };
            for (l, &m) in eight.iter().enumerate().filter(|m| fails >> m.0 & 1 != 0) {
                self.sum_of[m as usize] = self.sums.len() as u32;
                self.sums.push([sums[0][l], sums[1][l], sums[2][l], hand]);
            }
        }
        Some(())
    }

    /// One code per (vertex, sum), then the variants of the vertices whose corners do not agree.
    fn pack<T: PointId>(&mut self, path: Path, face: &Face, of: &[T], listed: usize, frame: &Frame, vertices: &[Vertex], out: &mut Codes) {
        self.jobs.clear();
        filled(&mut self.last_job, self.sums.len(), NONE);
        filled(&mut self.job_of, self.corners.len(), 0);
        let job = |jobs: &mut Vec<(u16, u32)>, last_job: &mut [u32], v: u16, sum: u32| {
            let last = &mut last_job[sum as usize];
            if *last == NONE || jobs[*last as usize].0 != v {
                *last = jobs.len() as u32;
                jobs.push((v, sum));
            }
            *last
        };
        for i in 0..self.corners.len() {
            self.job_of[i] = job(
                &mut self.jobs,
                &mut self.last_job,
                face.indices[self.corners[i] as usize],
                self.sum_of[i],
            );
        }
        // A corner of a collapsed triangle copies the first corner of its point that is not.
        let copies = &mut self.copies;
        copies.clear();
        for &t in face.collapsed_list {
            for c in 3 * t as usize..3 * t as usize + 3 {
                let rank = self.rank[of[c].index()] as usize;
                if rank != 0 {
                    let (from, to) = (self.starts[rank - 1], self.starts[rank]);
                    let sum = if from < to { self.sum_of[from as usize] } else { 0 };
                    copies.push((c as u32, job(&mut self.jobs, &mut self.last_job, face.indices[c], sum)));
                }
            }
        }
        debug_assert!(self.starts.len() > listed);
        let n = self.jobs.len();
        let room = n.next_multiple_of(8);
        let sums = filled(&mut self.job_sums, room, Quad::default());
        let normals = filled(&mut self.job_normals, n, 0);
        for (i, &(v, sum)) in self.jobs.iter().enumerate() {
            sums[i].0 = self.sums[sum as usize];
            normals[i] = u32::from_le_bytes(vertices[usize::from(v)].normal.map(|b| b as u8));
        }
        let codes = filled(&mut self.job_codes, room, 0);
        let pack = Pack {
            sums: sums.as_ptr().cast(),
            sum_stride: size_of::<Quad>(),
            normals: normals.as_ptr().cast(),
            normal_stride: 4,
            count: n,
            scale: frame.scale,
            bind: frame.bind,
            codes: codes.as_mut_ptr(),
        };
        self.doubtful.clear();
        // SAFETY: the arrays have the lengths `run_pack` asks for (n, or n rounded up to 8).
        unsafe { kernels::run_pack(path, &pack, &mut self.doubtful) };
        for &i in &self.doubtful {
            let (v, sum) = self.jobs[i as usize];
            codes[i as usize] = frame.code(vertices[usize::from(v)].normal, self.sums[sum as usize]);
        }
        // The first number of a variant: the easy points may have made some already.
        let vertices = out.code.len();
        let variants = &mut self.variants;
        variants.clear();
        let own = |c: u32, job: u32| (c, codes[job as usize]);
        let all = || {
            self.corners
                .iter()
                .zip(&self.job_of)
                .map(|(&c, &j)| own(c, j))
                .chain(copies.iter().map(|&(c, j)| own(c, j)))
        };
        for (c, code) in all() {
            let v = usize::from(face.indices[c as usize]);
            // `first`: NONE until the vertex has a code, then the head of its list of variants (its own number: none).
            let first = &mut out.first[v];
            if *first == NONE {
                *first = v as u32;
                out.code[v] = code;
                continue;
            }
            if out.code[v] == code {
                continue;
            }
            let mut at = *first;
            while at as usize != v && out.code[at as usize] != code {
                at = variants[at as usize - vertices];
            }
            if at as usize == v {
                at = (vertices + variants.len()) as u32;
                variants.push(*first);
                *first = at;
                out.code.push(code);
                out.source.push(v as u16);
            }
            out.moved.push((c, at));
        }
        for (c, _) in all() {
            out.first[usize::from(face.indices[c as usize])] = NONE;
        }
    }
}
