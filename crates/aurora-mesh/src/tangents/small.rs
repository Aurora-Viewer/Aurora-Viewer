// Follows the rules of MikkTSpace, Copyright (C) 2011 Morten S. Mikkelsen (zlib) and (c) 2017 The mikktspace Library Developers (MIT):
// notices in ../tangents.rs and NOTICE.md.

//! The points that are not one ring, or whose code is not certain, up to 32 corners: their fans, as sets of bits, summed by the rule
//! itself. What needs the order of the whole face (an unmapped triangle between two hands, the last point) is left to [`super::fans`].
use super::fans::{Codes, Quad, dot};
use super::kernels::{self, Corners, FAIL_S, FAIL_T, MINUS, NO_FAN, PLUS, Pack, Point, Seats, UNMAPPED};
use super::{Face, Frame, NONE, Vertex, bit, grown};
use crate::cpu::Path;

/// The most corners of a point treated here.
const MOST: u32 = 32;
const NOBODY: u8 = 32;
/// The mark (in `spare`) of a point that only the full rules can treat.
pub const HARD: u32 = 1;
/// The mark of a point listed because one of its codes is not certain.
pub const AGAIN: u32 = 2;
/// The order of the corners of a point (see [`Group::after`]) that is known to be one ring.
pub const WHOLE: u64 = u64::MAX - 1;

#[derive(Default)]
pub struct Small {
    /// The points left to the full rules.
    pub hard: Vec<u32>,
    groups: Vec<Group>,
    corners: Vec<u32>,
    pub weighed: Weighed,
    fans: Vec<Fan>,
    sums: Vec<Quad>,
    normals: Vec<u32>,
    codes: Vec<i8>,
    doubtful: Vec<u32>,
}
/// What `run_corners` says of each corner.
#[derive(Default)]
pub struct Weighed {
    pub tangents: Vec<Quad>,
    pub bitangents: Vec<Quad>,
    pub weights: Vec<Quad>,
    pub marks: Vec<u32>,
}
impl Weighed {
    pub fn run(&mut self, path: Path, face: &Face, list: &[u32]) {
        let room = list.len().next_multiple_of(8);
        let corners = Corners {
            records: face.records.as_ptr(),
            indices: face.indices.as_ptr(),
            mirrored: face.mirrored.as_ptr(),
            unmapped: face.unmapped.as_ptr(),
            list,
            tangents: grown(&mut self.tangents, room).as_mut_ptr().cast(),
            bitangents: grown(&mut self.bitangents, room).as_mut_ptr().cast(),
            weights: grown(&mut self.weights, room).as_mut_ptr().cast(),
            marks: grown(&mut self.marks, room).as_mut_ptr(),
        };
        // SAFETY: the callers' corners are below 3 * count, whose indices are below the records; the outputs have the room.
        unsafe { kernels::run_corners(path, &corners) };
    }
}
impl Weighed {
    /// Whether all the `members` of the point whose corners start at `from` are clearly on the side of the first: any two are then less
    /// than 178.9 degrees apart.
    fn agree(&self, from: usize, members: u32) -> bool {
        let first = from + members.trailing_zeros() as usize;
        let clear = |a: [f32; 4], b: [f32; 4]| dot(a, b) > 0.01 && dot(a, a) <= 1.00001;
        each(members).all(|i| {
            clear(self.tangents[from + i].0, self.tangents[first].0) && clear(self.bitangents[from + i].0, self.bitangents[first].0)
        })
    }

    /// For each of the `members`, those that fail the angular test with it (a NaN fails).
    #[allow(clippy::neg_cmp_op_on_partial_ord)]
    fn apart(&self, from: usize, members: u32) -> [u32; 32] {
        let mut apart = [0; 32];
        for a in each(members) {
            let (s, u) = (self.tangents[from + a].0, self.bitangents[from + a].0);
            for b in each(members & ((1 << a) - 1)) {
                if !(dot(s, self.tangents[from + b].0) > -1.0) | !(dot(u, self.bitangents[from + b].0) > -1.0) {
                    apart[a] |= 1 << b;
                    apart[b] |= 1 << a;
                }
            }
        }
        apart
    }
}
/// The numbers of the bits of a set.
fn each(mut set: u32) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let i = set.trailing_zeros();
        set &= set.wrapping_sub(1);
        (i < 32).then_some(i as usize)
    })
}
fn plus(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

#[derive(Clone, Copy)]
struct Group {
    point: u32,
    /// The first of its corners in `corners`.
    from: u32,
    /// For each corner, the one after it around the point (8: none), one byte each; `u64::MAX`: to be found; or [`WHOLE`].
    after: u64,
}
#[derive(Clone, Copy)]
struct Fan {
    point: u32,
    /// The part of a fan at one vertex (a point can be several equal ones).
    vertex: u16,
    /// Its corners among those of the point, which start at `from`.
    members: u32,
    from: u32,
    /// What its corners take: the vertex or a variant.
    id: u32,
}

held!(Small: hard groups corners fans sums normals codes doubtful; weighed;);
held!(Weighed: tangents bitangents weights marks;;);

impl Small {
    /// Codes for the corners of the `listed` points, except those left in `hard`. `after`: what the rings' kernel saw at each.
    pub fn run(
        &mut self,
        path: Path,
        face: &Face,
        of: &[u16],
        points: &[Point],
        seats: Seats,
        listed: &[u32],
        after: &[u64],
        merged: bool,
        frame: &Frame,
        vertices: &[Vertex],
        out: &mut Codes,
    ) {
        self.hard.clear();
        self.groups.clear();
        self.corners.clear();
        for (&i, &after) in listed.iter().zip(after) {
            let p = &points[i as usize];
            let count = p.count();
            if count > MOST || p.spare & HARD != 0 {
                self.hard.push(i);
                continue;
            }
            let from = self.corners.len() as u32;
            self.groups.push(Group { point: i, from, after });
            self.corners.extend(seats.at(i, count));
        }
        if self.groups.is_empty() {
            return;
        }
        self.weighed.run(path, face, &self.corners);

        self.fans.clear();
        self.sums.clear();
        self.normals.clear();
        let mut vertex = [0u16; 32];
        for k in 0..self.groups.len() {
            let g = self.groups[k];
            let p = &points[g.point as usize];
            let (state, n) = (p.state, p.count() as usize);
            let from = g.from as usize;
            let (corners, weights, marks) = (
                &self.corners[from..from + n],
                &self.weighed.weights[from..from + n],
                &self.weighed.marks[from..from + n],
            );
            let bits = |set: &[u8]| {
                corners
                    .iter()
                    .enumerate()
                    .fold(0u32, |h, (i, &c)| h | u32::from(bit(set, c as usize / 3)) << i)
            };
            // An unmapped triangle that is here knows one hand: the only one of its points.
            let hands = if state & (PLUS | MINUS) == PLUS | MINUS {
                bits(face.mirrored)
            } else if state & MINUS != 0 {
                u32::MAX
            } else {
                0
            };
            let unmapped = if state & UNMAPPED != 0 { bits(face.unmapped) } else { 0 };
            vertex[0] = g.point as u16;
            if merged {
                corners.iter().zip(&mut vertex).for_each(|(&c, v)| *v = face.indices[c as usize]);
            }
            let mut chains = Chains::of(g.after, corners, of, hands);
            // The corners of unmapped triangles that no healthy one reaches.
            let mut lone = 0;
            while let Some(members) = chains.next() {
                let healthy = members & !unmapped;
                if healthy == 0 {
                    lone |= members;
                    continue;
                }
                let hand = if hands >> healthy.trailing_zeros() & 1 != 0 { -1.0 } else { 1.0 };
                let (mut sum, mut fails) = ([0.0, 0.0, 0.0, hand], 0);
                for i in each(healthy) {
                    sum = plus(sum, weights[i].0);
                    fails |= marks[i];
                }
                let mut whole = members;
                if (fails & FAIL_S == FAIL_S || fails & FAIL_T == FAIL_T) && !self.weighed.agree(from, healthy) {
                    // The angular test: those that do not get along with some of the others take the sum without them.
                    let apart = self.weighed.apart(from, healthy);
                    let mut cut = each(healthy).filter(|&i| apart[i] != 0).fold(0, |m, i| m | 1 << i);
                    whole &= !cut;
                    while cut != 0 {
                        let without = apart[cut.trailing_zeros() as usize];
                        let alike = each(cut).filter(|&b| apart[b] == without).fold(0, |m, b| m | 1 << b);
                        cut &= !alike;
                        let sum = each(healthy & !without).fold([0.0, 0.0, 0.0, hand], |s, i| plus(s, weights[i].0));
                        put(&mut self.fans, &mut self.sums, &vertex, g, merged, alike, sum);
                    }
                }
                put(&mut self.fans, &mut self.sums, &vertex, g, merged, whole, sum);
            }
            put(&mut self.fans, &mut self.sums, &vertex, g, merged, lone, NO_FAN);
        }

        let n = self.fans.len();
        let room = n.next_multiple_of(8);
        self.sums.resize(room, Quad::default());
        self.normals.extend(
            self.fans
                .iter()
                .map(|f| u32::from_le_bytes(vertices[usize::from(f.vertex)].normal.map(|b| b as u8))),
        );
        let codes = grown(&mut self.codes, room);
        self.doubtful.clear();
        let pack = Pack {
            sums: self.sums.as_ptr().cast(),
            sum_stride: size_of::<Quad>(),
            normals: self.normals.as_ptr().cast(),
            normal_stride: 4,
            count: n,
            scale: frame.scale,
            bind: frame.bind,
            codes: codes.as_mut_ptr(),
        };
        // SAFETY: the arrays have the lengths `run_pack` asks for (n, or n rounded up to 8).
        unsafe { kernels::run_pack(path, &pack, &mut self.doubtful) };
        for &i in &self.doubtful {
            codes[i as usize] = frame.code(vertices[usize::from(self.fans[i as usize].vertex)].normal, self.sums[i as usize].0);
        }
        self.share(out);
    }

    /// The codes go to the vertices, or to variants of them.
    fn share(&mut self, out: &mut Codes) {
        let n = self.fans.len();
        let codes = &self.codes[..n];
        // A vertex takes the code of its first corner (see `insert`); each other code makes a variant.
        let mut start = 0;
        for k in 0..n {
            let f = self.fans[k];
            if k == 0 || self.fans[k - 1].point != f.point {
                start = k;
            }
            let of_vertex = self.fans[start..]
                .iter()
                .take_while(|e| e.point == f.point)
                .enumerate()
                .filter(|e| e.1.vertex == f.vertex);
            let (mut owner, mut first, mut id) = (k, 32, NONE);
            for (e, fan) in of_vertex {
                let e = start + e;
                if fan.members.trailing_zeros() < first {
                    (owner, first) = (e, fan.members.trailing_zeros());
                }
                if e < k && codes[e] == codes[k] {
                    id = fan.id;
                }
            }
            if codes[owner] == codes[k] {
                id = u32::from(f.vertex);
                out.code[usize::from(f.vertex)] = codes[k];
            } else if id == NONE {
                id = out.code.len() as u32;
                out.code.push(codes[k]);
                out.source.push(f.vertex);
            }
            self.fans[k].id = id;
            if id != u32::from(f.vertex) {
                let mut rest = f.members;
                while rest != 0 {
                    out.moved.push((self.corners[f.from as usize + rest.trailing_zeros() as usize], id));
                    rest &= rest - 1;
                }
            }
        }
    }
}

/// The corners `members` of a point take `sum`: one entry per vertex. `vertex`: that of each corner, or of all when `merged` is false.
fn put(fans: &mut Vec<Fan>, sums: &mut Vec<Quad>, vertex: &[u16; 32], g: Group, merged: bool, members: u32, sum: [f32; 4]) {
    let mut rest = members;
    while rest != 0 {
        let v = if merged {
            vertex[rest.trailing_zeros() as usize & 31]
        } else {
            vertex[0]
        };
        let here = if merged {
            each(rest).fold(0, |h, i| h | u32::from(vertex[i & 31] == v) << i)
        } else {
            rest
        };
        rest &= !here;
        fans.push(Fan {
            point: g.point,
            vertex: v,
            members: here,
            from: g.from,
            id: 0,
        });
        sums.push(Quad(sum));
    }
}

/// The corners of a point, linked each to the one after it when they have the same hand: open chains and rings.
struct Chains {
    /// A number past the corners is nobody.
    after: [u8; 32],
    corners: usize,
    /// Those not given yet, and among them those that no other one precedes.
    left: u32,
    heads: u32,
    whole: bool,
}
impl Chains {
    /// `known`: the order of the slots when it is clear, or `u64::MAX`. The links are made whatever the hands, then those between two hands
    /// are dropped.
    fn of(known: u64, corners: &[u32], of: &[u16], hands: u32) -> Chains {
        let n = corners.len();
        let mut after = [NOBODY; 32];
        if known == WHOLE {
            return Chains {
                after,
                corners: n,
                left: u32::MAX >> (32 - n),
                heads: 0,
                whole: true,
            };
        }
        after[..8].copy_from_slice(&known.to_le_bytes());
        // Two corners before the same one: the oldest is linked to it.
        let (mut taken, mut clash) = (0u32, known == u64::MAX);
        for &a in &after[..n.min(8)] {
            let bit = 1u32 << (a & 31);
            clash |= taken & bit & 0xff != 0;
            taken |= bit;
        }
        if clash {
            after = queue(corners, of);
        }
        if clash || hands != 0 && hands != u32::MAX {
            taken = 0;
            for (i, a) in after[..n].iter_mut().enumerate() {
                if usize::from(*a) < n {
                    if (hands >> i ^ hands >> *a) & 1 != 0 {
                        *a = NOBODY;
                    } else {
                        taken |= 1 << *a;
                    }
                }
            }
        }
        let left = u32::MAX >> (32 - n);
        Chains {
            after,
            corners: n,
            left,
            heads: left & !taken,
            whole: false,
        }
    }

    /// One more chain or ring, as a set.
    fn next(&mut self) -> Option<u32> {
        if self.whole {
            self.whole = false;
            return Some(core::mem::take(&mut self.left));
        }
        let first = (if self.heads != 0 { self.heads } else { self.left }).trailing_zeros() as usize;
        if first == 32 {
            return None;
        }
        self.heads &= self.heads.wrapping_sub(1);
        let (mut members, mut at) = (0, first);
        loop {
            members |= 1u32 << at;
            at = usize::from(self.after[at]);
            if at >= self.corners || at == first {
                break;
            }
        }
        self.left &= !members;
        Some(members)
    }
}

/// The corner after each one by the full rule: on each edge the oldest waiting triangle takes the first that runs it the other way.
fn queue(corners: &[u32], of: &[u16]) -> [u8; 32] {
    let n = corners.len();
    let mut after = [NOBODY; 32];
    let (mut next, mut prev) = ([0u16; 32], [0u16; 32]);
    for (i, &c) in corners.iter().enumerate() {
        let (t, k) = (c as usize / 3 * 3, c as usize % 3);
        (next[i], prev[i]) = (of[t + (k + 1) % 3], of[t + (k + 2) % 3]);
    }
    // The corners whose edge to the next, or to the previous point, has a neighbour.
    let (mut linked_next, mut linked_prev) = (0u32, 0u32);
    let equal = |list: &[u16; 32], x: u16| {
        list[..n.next_multiple_of(8)]
            .iter()
            .enumerate()
            .fold(0u32, |m, (j, &y)| m | u32::from(x == y) << j)
    };
    for i in 0..n {
        let older = (1u32 << i) - 1;
        let w = (equal(&prev, next[i]) & older & !linked_prev).trailing_zeros() as usize;
        if w < 32 {
            linked_next |= 1 << i;
            linked_prev |= 1 << w;
            after[i] = w as u8;
        }
        let w = (equal(&next, prev[i]) & older & !linked_next).trailing_zeros() as usize;
        if w < 32 {
            linked_next |= 1 << w;
            linked_prev |= 1 << i;
            after[w] = i as u8;
        }
    }
    after
}
