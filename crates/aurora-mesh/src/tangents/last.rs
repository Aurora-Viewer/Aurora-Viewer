// Follows the rules of MikkTSpace, Copyright (C) 2011 Morten S. Mikkelsen (zlib) and (c) 2017 The mikktspace Library Developers (MIT):
// notices in ../tangents.rs and NOTICE.md.

//! The names of the points and the accident of the last one: the edges whose lower name is the
//! greatest of all lower names are paired by the order a certain unstable sort leaves them in. Almost always that changes
//! nothing, and [`Last::search`] sees it from the last few triangles; otherwise the sort is replayed.
use super::kernels::{self, MINUS, PLUS, Point, SLICES, Seats, UNMAPPED};
use super::{Face, NONE, PointId, Record, bit, grown};
use crate::cpu::Path;
use glam::Vec3;

/// A corner on its way through the halvings.
#[derive(Clone, Copy, Default)]
#[repr(C)]
struct Item {
    at: [f32; 3],
    corner: u32,
}

/// One edge of the last point: its triangle, the point at its other end, and its neighbour's triangle (or `NONE`).
#[derive(Clone, Copy, Debug)]
pub struct TailEdge {
    pub triangle: u32,
    pub upper: u32,
    pub partner: u32,
    /// From the last point to `upper`.
    out: bool,
}

#[derive(Default)]
pub struct Last {
    /// The last point when its edges are not paired like the others, and those edges by triangle number.
    pub point: Option<u32>,
    pub edges: Vec<TailEdge>,
    items: Vec<Item>,
    sorted: Vec<Item>,
    blocks: Vec<(u32, u32)>,
    names: Vec<u32>,
    keys: Vec<(u32, u32)>,
    zone: Vec<Met>,
    /// The slice of each vertex.
    slices: Vec<u16>,
    /// The vertices of the slice being cut, the number of the position of each, and the corners there in line.
    found: Vec<u32>,
    near: Vec<u8>,
    line: Vec<u32>,
    /// A set of corners, empty between two uses: puts them in order.
    set: Vec<u64>,
    /// The corners of the collapsed triangles, by slice, then by number; and how many each point has, if there are any.
    gone: Vec<(u16, u32)>,
    more: Vec<u32>,
    moves: Vec<u32>,
}
/// A point of the zone. Its name is one of its corners' numbers.
#[derive(Clone, Copy)]
struct Met {
    point: u32,
    /// The last one of them.
    last: u32,
    /// The name once it is known; until then a number it is not below: the first corner, or 0 as long as they are not all met.
    low: u32,
    known: bool,
}

/// A slice being cut.
#[derive(Clone, Copy, Default)]
struct Cut {
    /// A vertex for each distinct position, the first `many`; more than `FEW` when there are more.
    places: [u16; FEW],
    many: usize,
    /// The positions (bits) with a corner, and those of the points that ask for a name.
    held: u32,
    asked: u32,
}
/// The most positions of a slice that is cut in two by sets of positions.
const FEW: usize = 7;
/// Where the number of the position stands in a corner on its way through these cuts: corners are below 2^19 there.
const PLACE: u32 = 29;
const CORNER: u32 = (1 << PLACE) - 1;

/// The mark of an item whose block is wanted: corners are below 2^31 (there are at most 2^17 triangles where it is used).
const OWN: u32 = 1 << 31;

/// The slice of one vertex, as [`kernels::run_slices`] does: axis, least position, side of the box.
fn slice_of(at: [f32; 3], (axis, low, side): (usize, f32, f32)) -> usize {
    let q = (at[axis] - low) / side;
    // A NaN goes to slice 0 (the cast), like a null side.
    ((q.clamp(0.0, 1.0) * SLICES as f32) as usize).min(SLICES - 1)
}

/// How many points the search starts with: the last point is nearly always one of the last ones met.
const ZONE: usize = 24;
/// How many are looked at for their names at first.
const FIRST: usize = 12;

/// What is left to do for the last point.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Doubt {
    /// Nothing: no candidate, or none that matters once the names are known.
    None,
    Named,
    /// The order of its edges decides.
    Order,
}

/// The axis of the longest side.
fn long_axis(d: Vec3) -> usize {
    if d.y > d.x && d.y > d.z {
        1
    } else if d.z > d.x {
        2
    } else {
        0
    }
}

held!(Last:
    edges items sorted blocks names keys zone slices found near line set gone more moves;;
    point
);

impl Last {
    /// Whether the rule of the last point can change anything, from the slots of the points and the last triangles.
    ///
    /// The name of a point is one of its corners' numbers, and the last point's is the greatest of the lower names of the edges. Going back
    /// from the last corner, the first edge found between two points whose every corner has been met gives a floor for it: only the points
    /// met on the way (the zone) can reach it. The rule needs three triangles whose middle name is the last point's, two of them back to
    /// back along an edge. Where that can be, the names are looked at closer.
    pub fn search(&mut self, path: Path, face: &Face, of: &[u16], points: &mut [Point], seats: Seats) -> Doubt {
        if face.count - face.collapsed_list.len() < 3 {
            return Doubt::None;
        }
        self.more.clear();
        if !face.collapsed_list.is_empty() {
            // The corners of collapsed triangles are not in the slots, but they can name a point.
            self.more.resize(points.len(), 0);
            for &t in face.collapsed_list {
                for k in 0..3 {
                    self.more[of[3 * t as usize + k].index()] += 1;
                }
            }
        }
        self.zone.clear();
        // `met`: the corners from here on are those of the zone, whose points are all there.
        let (mut met, mut floor) = (3 * face.count, 0);
        self.back(of, points, &mut met, &mut floor, ZONE);
        let settled = met <= floor as usize && self.zone.iter().all(|z| self.harmless(points, floor, z));
        let doubt = if settled {
            Doubt::None
        } else {
            self.names(path, face, of, points, seats, met, floor)
        };
        for z in &self.zone {
            points[z.point as usize].seen = 0;
        }
        doubt
    }

    /// Goes back from corner `met` until no point outside of the zone can be named above the `floor`, or until the zone has `most` points.
    fn back(&mut self, of: &[u16], points: &mut [Point], met: &mut usize, floor: &mut u32, most: usize) {
        let more = &self.more;
        let total = |p: &Point, i: usize| p.count() + more.get(i).copied().unwrap_or(0);
        while *met > *floor as usize && self.zone.len() < most {
            *met -= 1;
            let c = *met;
            let i = of[c].index();
            let p = &mut points[i];
            if p.seen == 0 {
                p.zone = self.zone.len() as u32;
                self.zone.push(Met {
                    point: i as u32,
                    last: c as u32,
                    low: 0,
                    known: false,
                });
            }
            p.seen += 1;
            if p.seen == total(p, i) {
                let p = *p;
                let z = &mut self.zone[p.zone as usize];
                z.low = z.low.max(c as u32);
                let n = p.count() as usize;
                let whole = |x: u32| {
                    let q = &points[x as usize];
                    q.seen == total(q, x as usize)
                };
                if p.slots[..n.min(8)].iter().any(|s| whole(s & 0xffff) || whole(s >> 16)) {
                    *floor = c as u32;
                }
            }
        }
    }

    /// Whether the order cannot count if `z` is the last point, whose name is at least `floor`; outside of the zone, the names are below
    /// that. Nothing is named yet.
    #[inline(always)]
    fn harmless(&self, points: &[Point], floor: u32, z: &Met) -> bool {
        let p = &points[z.point as usize];
        let n = p.count();
        if n < 3 || z.last < floor {
            return true;
        }
        if n > 8 {
            return false;
        }
        let slots = &p.slots[..n as usize];
        let low = z.low.max(floor);
        // An edge towards `a` belongs to the last point when `a` can have a greater name, and `b` a smaller one.
        let above = |i: u32| {
            let p = &points[i as usize];
            p.seen != 0 && self.zone[p.zone as usize].last > low
        };
        let below = |i: u32| self.low(points, i) < z.last;
        let tail = |a: u32, b: u32| above(a) && below(b);
        let (mut edges, mut both) = (0, 0);
        for s in slots {
            let (a, b) = (s & 0xffff, s >> 16);
            let (out, back) = (tail(a, b), tail(b, a));
            edges += u32::from(out || back);
            if out && slots.iter().any(|r| r >> 16 == a && tail(a, r & 0xffff)) {
                both += 1 + u32::from(!closed(&points[a as usize]));
            }
        }
        // A closed ring that loses one link is still one fan, for the last point and for the other end.
        edges < 3 || both == 0 || both == 1 && closed(p)
    }

    /// The least the name of a point can be; its name when it is known.
    #[inline(always)]
    fn low(&self, points: &[Point], i: u32) -> u32 {
        let p = &points[i as usize];
        if p.seen == 0 { 0 } else { self.zone[p.zone as usize].low }
    }

    /// The greatest lower name of the edges of `z`, as far as the names are known, with its point.
    #[inline(always)]
    fn last_at(&self, of: &[u16], points: &[Point], seats: Seats, z: &Met) -> (u32, u32) {
        let mut last = (0, NONE);
        for (_, a, b) in around(of, points, seats, z.point) {
            for i in [a, b] {
                let low = self.low(points, i);
                if low.min(z.low) >= last.0 {
                    last = if low < z.low { (low, i) } else { (z.low, z.point) };
                }
            }
        }
        last
    }

    /// The names of the zone's points, the last met first, until the others cannot be the last point: does the order of its edges matter?
    fn names(&mut self, path: Path, face: &Face, of: &[u16], points: &mut [Point], seats: Seats, mut met: usize, floor: u32) -> Doubt {
        let records = face.records;
        let gone = || face.collapsed_list.iter().flat_map(|&t| [3 * t, 3 * t + 1, 3 * t + 2]);
        let (low, high) = face.extent.unwrap_or_else(|| {
            // Equal vertices have equal positions: the points are enough.
            let whole = points.iter().zip(records).filter(|p| p.0.count() != 0).map(|p| p.1);
            let none = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
            whole
                .chain(gone().map(|c| &records[of[c as usize].index()]))
                .map(|r| super::exact::place(&r.0))
                .fold(none, |(l, h), p| (l.min(p), h.max(p)))
        });
        let side = high - low;
        let axis = long_axis(side);
        let slices = grown(&mut self.slices, records.len().next_multiple_of(32));
        // SAFETY: `slices` has at least the length of the records rounded up to 8.
        unsafe { kernels::run_slices(path, records, (axis, low[axis], side[axis]), slices.as_mut_ptr()) };
        // (no slice has this number)
        slices[records.len()..].fill(u16::MAX);
        self.gone.clear();
        self.gone.extend(gone().map(|c| (slices[of[c as usize].index()], c)));
        self.gone.sort_unstable();
        // The greatest lower name of an edge so far. `floor` alone names no point: it is met again from the names.
        let mut last = (floor, NONE);
        let mut most = FIRST;
        loop {
            if self.zone.len() < most {
                self.back(of, points, &mut met, &mut last.0, most);
            }
            most = most.min(self.zone.len());
            let mut k = 0;
            while k < most && self.zone[k].last >= last.0 {
                if !self.zone[k].known {
                    self.name(path, face, of, points, seats, k);
                }
                let here = self.last_at(of, points, seats, &self.zone[k]);
                if here.0 >= last.0 {
                    last = here;
                }
                k += 1;
            }
            if k < most || most == self.zone.len() && met <= last.0 as usize {
                break;
            }
            most *= 4;
        }
        self.judge(face, of, points, seats, last)
    }

    /// Cuts the slice of point `k` of the zone: it and the others of the zone there have their names.
    fn name(&mut self, path: Path, face: &Face, of: &[u16], points: &[Point], seats: Seats, k: usize) {
        let records = face.records;
        let slice = self.slices[self.zone[k].point as usize];
        self.found.clear();
        let list = &self.slices[..records.len().next_multiple_of(32)];
        // SAFETY: `path` is what the processor has.
        unsafe { kernels::run_find(path, list, slice, &mut self.found) };
        let gone = &self.gone[self.gone.partition_point(|g| g.0 < slice)..];
        let gone = &gone[..gone.partition_point(|g| g.0 == slice)];
        let place = |i: usize| super::exact::place(&records[i].0);
        let near = grown(&mut self.near, records.len());
        let mut cut = Cut::default();
        let (mut corners, mut left) = (gone.len(), 0);
        for &i in &self.found {
            let i = i as usize;
            let p = &points[i];
            let own = p.count() as usize;
            if own == 0 && self.more.get(i).is_none_or(|&m| m == 0) {
                // No corner at all.
                continue;
            }
            let at = place(i);
            let many = cut.many.min(FEW);
            let mut known = 0;
            while known < many && place(usize::from(cut.places[known])) != at {
                known += 1;
            }
            if known == many && cut.many <= FEW {
                if let Some(p) = cut.places.get_mut(many) {
                    *p = i as u16;
                }
                cut.many += 1;
            }
            near[i] = known as u8;
            corners += own;
            cut.held |= 1 << known;
            if p.seen != 0 && !self.zone[p.zone as usize].known {
                left += 1;
                cut.asked |= 1 << known;
            }
        }
        if cut.many == 1 && gone.is_empty() {
            // Corners at one position never move: a point is named by its first one.
            for &i in &self.found {
                let p = &points[i as usize];
                if p.seen != 0 {
                    let z = &mut self.zone[p.zone as usize];
                    (z.low, z.known) = (seats.first[i as usize][0], true);
                }
            }
            return;
        }
        // Its corners by number, then those of the collapsed triangles.
        let set = grown(&mut self.set, (3 * face.count).div_ceil(64));
        let (mut from, mut to) = (set.len(), 0);
        for &i in &self.found {
            for c in seats.at(i, points[i as usize].count()) {
                let w = c as usize / 64;
                set[w] |= 1 << (c % 64);
                (from, to) = (from.min(w), to.max(w + 1));
            }
        }
        self.line.clear();
        self.line.reserve(corners);
        for (w, set) in set[from.min(to)..to].iter_mut().enumerate() {
            while *set != 0 {
                self.line.push((64 * (from + w)) as u32 + set.trailing_zeros());
                *set &= *set - 1;
            }
        }
        self.line.extend(gone.iter().map(|g| g.1));
        let point = |c: u32| usize::from(of[c as usize]);
        let zone = &mut self.zone;
        let few = cut.many <= FEW && self.line.len() <= 64;
        self.sorted.clear();
        if !few {
            let asks = |p: &Point| p.seen != 0 && !zone[p.zone as usize].known;
            self.sorted.extend(self.line.iter().map(|&c| {
                let r = &records[point(c)].0;
                Item {
                    at: [r[0], r[1], r[2]],
                    corner: c | u32::from(asks(&points[point(c)])) << 31,
                }
            }));
        }
        // Whether some are left.
        let mut name = |c: u32| {
            let p = &points[point(c)];
            if p.seen != 0 {
                let z = &mut zone[p.zone as usize];
                if !z.known {
                    (z.low, z.known) = (c, true);
                    left -= 1;
                }
            }
            left != 0
        };
        if few {
            self.line.iter_mut().for_each(|c| *c |= u32::from(near[point(*c)]) << PLACE);
            halve_few(&mut self.line, &cut, records, name);
        } else {
            halve::<true>(&mut self.sorted, &mut self.blocks, &mut self.moves, |items, _| {
                items.iter().all(|i| name(i.corner & !OWN))
            });
        }
    }

    /// Whether the order of the edges of the last point, now known, can change a fan.
    fn judge(&mut self, face: &Face, of: &[u16], points: &[Point], seats: Seats, last: (u32, u32)) -> Doubt {
        // Always there: some triangle has three points, all named by now. The replay is right whatever happens.
        if last.1 == NONE {
            return Doubt::Order;
        }
        let mut edges = core::mem::take(&mut self.edges);
        edges.clear();
        edges.extend(around(of, points, seats, last.1).filter_map(|(c, a, b)| {
            let (out, back) = (self.low(points, a) > last.0, self.low(points, b) > last.0);
            (out != back).then_some(TailEdge {
                triangle: c / 3,
                upper: if out { a } else { b },
                partner: NONE,
                out,
            })
        }));
        self.edges = edges;
        if self.edges.len() < 3 {
            return Doubt::Named;
        }
        if self.edges.len() > 64 {
            // Each would go through all the others.
            return Doubt::Order;
        }
        // The pairs that hold in one order and not in another: harmless between two hands, or in closed rings that lose no more than one.
        let mut lost = 0;
        for (i, e) in self.edges.iter().enumerate() {
            let same = |d: &&TailEdge| d.upper == e.upper;
            if !e.out {
                continue;
            }
            let others = self.edges.iter().filter(same).count();
            let Some(back) = self.edges.iter().filter(same).find(|d| !d.out) else {
                continue;
            };
            if others > 2 || i > 0 && self.edges[..i].iter().any(|d| d.upper == e.upper && d.out) {
                return Doubt::Order;
            }
            let (s, t) = (e.triangle as usize, back.triangle as usize);
            if !bit(face.unmapped, s) && !bit(face.unmapped, t) && bit(face.mirrored, s) != bit(face.mirrored, t) {
                continue;
            }
            lost += 1;
            if !closed(&points[e.upper as usize]) {
                return Doubt::Order;
            }
        }
        if lost == 0 || lost == 1 && closed(&points[last.1 as usize]) {
            Doubt::Named
        } else {
            Doubt::Order
        }
    }

    /// The rearrangement that names the points: `block(corners, overflow)` for each final block, in its final order.
    fn arrange(&mut self, face: &Face, mut block: impl FnMut(&[Item], bool)) {
        let mut block = |items: &[Item], overflow: bool| {
            block(items, overflow);
            true
        };
        let count = 3 * face.count;
        let place = |c: usize| {
            let r = &face.records[usize::from(face.indices[c])].0;
            [r[0], r[1], r[2]]
        };
        self.items.clear();
        self.items.extend((0..count).filter(|c| !bit(face.collapsed, c / 3)).map(|c| Item {
            at: place(c),
            corner: c as u32,
        }));
        for &t in face.collapsed_list {
            self.items.extend((0..3).map(|k| 3 * t as usize + k).map(|c| Item {
                at: place(c),
                corner: c as u32,
            }));
        }
        let Some((lo, hi, _)) = extent(&self.items) else { return };
        let d = hi - lo;
        let axis = long_axis(d);
        let slice = |i: &Item| slice_of(i.at, (axis, lo[axis], d[axis]));
        let mut starts = [0u32; SLICES + 1];
        for i in &self.items {
            starts[slice(i) + 1] += 1;
        }
        for s in 0..SLICES {
            starts[s + 1] += starts[s];
        }
        let mut next = starts;
        self.sorted.clear();
        self.sorted.resize(count, Item::default());
        for i in &self.items {
            let n = &mut next[slice(i)];
            self.sorted[*n as usize] = *i;
            *n += 1;
        }
        for s in starts.windows(2) {
            if s[0] == s[1] {
                continue;
            }
            halve::<false>(
                &mut self.sorted[s[0] as usize..s[1] as usize],
                &mut self.blocks,
                &mut self.moves,
                &mut block,
            );
        }
    }

    /// Huge coordinates: the point of each corner, named by its corner. `class` tells the equal vertices (one number per corner).
    pub fn split(&mut self, face: &Face, class: &[u16], of: &mut Vec<u32>) {
        of.clear();
        of.resize(3 * face.count, 0);
        let mut names = core::mem::take(&mut self.names);
        names.clear();
        names.resize(1 << 16, NONE);
        self.arrange(face, |items, overflow| {
            for i in items {
                let name = &mut names[usize::from(class[i.corner as usize])];
                if overflow {
                    of[i.corner as usize] = i.corner;
                } else {
                    if *name == NONE {
                        *name = i.corner;
                    }
                    of[i.corner as usize] = *name;
                }
            }
            // The corners of a point are all in one block, or each alone.
        });
        self.names = names;
    }

    /// Replays everything. `named`: the points are already their own names.
    pub fn replay<T: PointId>(&mut self, face: &Face, of: &[T], count: usize, named: bool) -> bool {
        let mut names = core::mem::take(&mut self.names);
        names.clear();
        names.resize(count, NONE);
        if named {
            names.iter_mut().enumerate().for_each(|(i, n)| *n = i as u32);
        } else {
            self.arrange(face, |items, _| {
                for i in items {
                    let name = &mut names[of[i.corner as usize].index()];
                    if *name == NONE {
                        *name = i.corner;
                    }
                }
            });
        }
        self.keys.clear();
        let mut last = 0;
        for t in (0..face.count).filter(|&t| !bit(face.collapsed, t)) {
            let n = [0, 1, 2].map(|k| names[of[3 * t + k].index()]);
            for k in 0..3 {
                let key = n[k].min(n[(k + 1) % 3]);
                last = last.max(key);
                self.keys.push((key, (3 * t + k) as u32));
            }
        }
        // The edges of the last point, by triangle number, paired like any others.
        self.edges.clear();
        self.point = None;
        let edge = |e: u32| {
            let (t, k) = (e as usize / 3, e as usize % 3);
            let (a, b) = (of[e as usize].index(), of[3 * t + (k + 1) % 3].index());
            let out = names[a] == last;
            TailEdge {
                triangle: t as u32,
                upper: if out { b } else { a } as u32,
                partner: NONE,
                out,
            }
        };
        self.edges.extend(self.keys.iter().filter(|k| k.0 == last).map(|k| edge(k.1)));
        if self.edges.len() >= 3 {
            let mut usual = self.edges.clone();
            usual.sort_by_key(|e| (e.upper, e.triangle));
            usual.chunk_by_mut(|a, b| a.upper == b.upper).for_each(pair);
            if usual.iter().any(|e| e.partner != NONE) {
                if !replay_sort(&mut self.keys, last) {
                    self.names = names;
                    return false;
                }
                let tail = self.edges.len();
                let mut runs: Vec<TailEdge> = self.keys[self.keys.len() - tail..].iter().map(|k| edge(k.1)).collect();
                let mut from = 0;
                while from < tail {
                    let to = from + runs[from..].iter().take_while(|e| e.upper == runs[from].upper).count();
                    if to < tail {
                        runs[from..to].sort_by_key(|e| e.triangle);
                    }
                    pair(&mut runs[from..to]);
                    from = to;
                }
                usual.sort_by_key(|e| e.triangle);
                runs.sort_by_key(|e| e.triangle);
                if usual.iter().zip(&runs).any(|(a, b)| a.partner != b.partner) {
                    self.point = names.iter().position(|&n| n == last).map(|p| p as u32);
                    self.edges = runs;
                }
            }
        }
        self.names = names;
        true
    }
}

/// Cuts a slice in two at the middle of its long axis, then each part, down to blocks that hold together: `block(items, overflow)`, as long
/// as it answers yes. `MARKED`: only the blocks with a marked item are followed. The positions of an asset have 16 bits per axis, which
/// some 50 cuts tell apart.
#[allow(clippy::neg_cmp_op_on_partial_ord)]
fn halve<const MARKED: bool>(
    all: &mut [Item],
    blocks: &mut Vec<(u32, u32)>,
    moves: &mut Vec<u32>,
    mut block: impl FnMut(&[Item], bool) -> bool,
) {
    blocks.clear();
    blocks.push((0, all.len() as u32));
    while let Some((from, to)) = blocks.pop() {
        let items = &mut all[from as usize..to as usize];
        let Some((lo, hi, marked)) = extent(items) else { continue };
        if MARKED && !marked {
            continue;
        }
        let axis = long_axis(hi - lo);
        let m = 0.5 * (hi[axis] + lo[axis]);
        if items.len() < 2 || m.is_infinite() || !(lo[axis] < m && m < hi[axis]) {
            if !block(items, m.is_infinite() && items.len() > 1) {
                return;
            }
            continue;
        }
        // Without a branch on the items, whose sides follow no pattern. A NaN goes to the second half.
        let front = items.iter().filter(|i| i.at[axis] < m).count();
        let (leave, join) = grown(moves, items.len() + 2).split_at_mut(front + 1);
        let mut many = 0;
        for (i, x) in items[..front].iter().enumerate() {
            leave[many] = i as u32;
            many += usize::from(!(x.at[axis] < m));
        }
        // Those that take their places, as many, from the last one on.
        let mut found = 0;
        for (j, x) in items.iter().enumerate().skip(front).rev() {
            join[found] = j as u32;
            found += usize::from(x.at[axis] < m);
        }
        for (&i, &j) in leave[..many].iter().zip(&join[..found]) {
            items.swap(i as usize, j as usize);
        }
        blocks.push((from + front as u32, to));
        blocks.push((from, from + front as u32));
    }
}

/// The same for a line of at most 64 corners at few positions, cut by sets of positions. `name` is given the corners of the final blocks
/// where a point asks for its name, in their final order, as long as it answers yes.
#[inline(always)]
fn halve_few(line: &mut [u32], cut: &Cut, records: &[Record], mut name: impl FnMut(u32) -> bool) {
    let place = |x: u32| (x >> PLACE) as usize;
    let at = |k: usize| super::exact::place(&records[usize::from(cut.places[k])].0);
    // Each cut leaves two parts with a position each at least: never more waiting than positions.
    let mut blocks = [(0usize, 0usize, 0u32); FEW + 1];
    blocks[0] = (0, line.len(), cut.held);
    let mut waiting = 1;
    while waiting != 0 {
        waiting -= 1;
        let (from, to, set) = blocks[waiting];
        if set & cut.asked == 0 {
            continue;
        }
        let line = &mut line[from..to];
        let mut front = 0;
        let mut rest = set & set.wrapping_sub(1);
        if rest != 0 {
            let first = at(set.trailing_zeros() as usize);
            let (mut lo, mut hi) = (first, first);
            while rest != 0 {
                let p = at(rest.trailing_zeros() as usize);
                (lo, hi) = (lo.min(p), hi.max(p));
                rest &= rest - 1;
            }
            let axis = long_axis(hi - lo);
            let m = 0.5 * (hi[axis] + lo[axis]);
            if lo[axis] < m && m < hi[axis] {
                rest = set;
                while rest != 0 {
                    let k = rest.trailing_zeros();
                    front |= u32::from(at(k as usize)[axis] < m) << k;
                    rest &= rest - 1;
                }
            }
        }
        if front == 0 {
            if !line.iter().all(|x| name(x & CORNER)) {
                return;
            }
            continue;
        }
        // The places held by the corners that go in front.
        let held = line
            .iter()
            .enumerate()
            .fold(0u64, |h, (i, &x)| h | u64::from(front >> place(x) & 1) << i);
        let f = held.count_ones() as usize;
        let first = (1u64 << f) - 1;
        let (mut wrong, mut late) = (!held & first, held & !first);
        while wrong != 0 {
            let (i, j) = (wrong.trailing_zeros() as usize, 63 - late.leading_zeros() as usize);
            line.swap(i, j);
            wrong &= wrong - 1;
            late &= !(1 << j);
        }
        blocks[waiting] = (from + f, to, set & !front);
        blocks[waiting + 1] = (from, from + f, front);
        waiting += 2;
    }
}

/// Whether the corners of a point make one closed ring of healthy triangles of one hand.
fn closed(p: &Point) -> bool {
    let n = p.count() as usize;
    let hands = p.state & (PLUS | MINUS | UNMAPPED);
    if n > 8 || hands != PLUS && hands != MINUS {
        return false;
    }
    let slots = &p.slots[..n];
    // Each corner must have one after it and only one, and the walk must see them all.
    let mut at = 0;
    for step in 0..n {
        let mut after = slots.iter().enumerate().filter(|s| s.1 >> 16 == slots[at] & 0xffff);
        let Some((next, _)) = after.next() else { return false };
        if after.next().is_some() || (next == 0) != (step + 1 == n) {
            return false;
        }
        at = next;
    }
    true
}

/// The corners of the point `i`, each with the points after and before it.
#[inline(always)]
fn around<'a>(of: &'a [u16], points: &'a [Point], seats: Seats<'a>, i: u32) -> impl Iterator<Item = (u32, u32, u32)> + use<'a> {
    let p = &points[i as usize];
    seats.at(i, p.count()).enumerate().map(|(n, c)| {
        if let Some(s) = p.slots.get(n) {
            return (c, s & 0xffff, s >> 16);
        }
        let (t, k) = (c as usize / 3 * 3, c as usize % 3);
        (c, u32::from(of[t + (k + 1) % 3]), u32::from(of[t + (k + 2) % 3]))
    })
}

/// The box of the items, and whether one of them is marked.
#[cfg(target_arch = "x86_64")]
fn extent(items: &[Item]) -> Option<(Vec3, Vec3, bool)> {
    use core::arch::x86_64::*;
    let first = items.first()?;
    let (mut lo, mut hi) = ([0f32; 4], [0f32; 4]);
    // SAFETY: SSE is part of x86-64; an item is 16 bytes without padding, aligned to 4, read unaligned.
    let marks = unsafe {
        let first = _mm_loadu_ps((&raw const *first).cast());
        let (mut l, mut h, mut marks) = (first, first, first);
        for i in &items[1..] {
            let x = _mm_loadu_ps((&raw const *i).cast());
            l = _mm_min_ps(x, l);
            h = _mm_max_ps(x, h);
            marks = _mm_or_ps(marks, x);
        }
        _mm_storeu_ps(lo.as_mut_ptr(), l);
        _mm_storeu_ps(hi.as_mut_ptr(), h);
        _mm_movemask_ps(marks)
    };
    Some((Vec3::new(lo[0], lo[1], lo[2]), Vec3::new(hi[0], hi[1], hi[2]), marks & 8 != 0))
}
/// The box of the items, and whether one of them is marked.
#[cfg(not(target_arch = "x86_64"))]
fn extent(items: &[Item]) -> Option<(Vec3, Vec3, bool)> {
    let first = items.first()?.at;
    let (mut lo, mut hi, mut marks) = (first, first, 0);
    for i in items {
        for k in 0..3 {
            let x = i.at[k];
            lo[k] = if x < lo[k] { x } else { lo[k] };
            hi[k] = if x > hi[k] { x } else { hi[k] };
        }
        marks |= i.corner;
    }
    Some((lo.into(), hi.into(), marks & OWN != 0))
}

/// Pairs the edges of one pair of points, in the order given: the oldest waiting one takes the first of the other direction.
fn pair(edges: &mut [TailEdge]) {
    let mut waiting = std::collections::VecDeque::<usize>::new();
    for i in 0..edges.len() {
        match waiting.front() {
            Some(&w) if edges[w].out != edges[i].out => {
                waiting.pop_front();
                edges[w].partner = edges[i].triangle;
                edges[i].partner = edges[w].triangle;
            }
            _ => waiting.push_back(i),
        }
    }
}

/// The sort by key, followed only where it moves the greatest key `last`. Its pivots can be foreseen, so an order can be made up that takes
/// it a time without measure: past 64 looks at each key, where the made-up faces of the tests stay under 10, it gives up (`false`), so its caller can keep the full ordering rules.
fn replay_sort(keys: &mut [(u32, u32)], last: u32) -> bool {
    let mut looks = 64 * keys.len() + (1 << 20);
    let next = |x: u32| x.wrapping_add(x.rotate_left(x % 32)).wrapping_add(3);
    let mut segments = vec![(0usize, keys.len(), next(39_871_946))];
    while let Some((from, to, seed)) = segments.pop() {
        let n = to - from;
        if n < 2 {
            continue;
        }
        if n == 2 {
            if keys[from].0 > keys[from + 1].0 {
                keys.swap(from, from + 1);
            }
            continue;
        }
        let Some(left) = looks.checked_sub(n) else { return false };
        looks = left;
        let pivot = keys[from + seed as usize % n].0;
        // i: the next place from the front, j: one past the next from the back.
        let (mut i, mut j) = (from, to);
        loop {
            while keys[i].0 < pivot {
                i += 1;
            }
            while keys[j - 1].0 > pivot {
                j -= 1;
            }
            if i < j {
                keys.swap(i, j - 1);
                i += 1;
                j -= 1;
            }
            if i >= j {
                break;
            }
        }
        // Before the pivot's meeting place all the keys are at most the pivot: without the last key, no need to look.
        if pivot == last {
            segments.push((from, j, next(seed)));
        }
        segments.push((i, to, next(seed)));
    }
    true
}
