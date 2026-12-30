//! The layers of a mesh: two surfaces laid one on the other without
//! touching (the stripe of a pair of trousers over its cloth, a pocket, a
//! button half sunk in the cloth).
//!
//! A level of detail moves each surface by less than its error, which does
//! not show on one surface alone. Between two layers closer than that, it
//! decides which one is in front: the cloth comes out through the stripe and
//! hides it (issue #7476: the stripes of a pair of trousers gone from 2.5 m).
//!
//! Points spread over the mesh as uploaded, each where nothing covers it,
//! tell what must stay in sight. Once a level is made, a point's surface and
//! the one of another piece that covers it there are moved apart, by moves of
//! the same size as those of the level. (No order holds for two whole pieces:
//! a button is over the cloth in its middle and under it at its rim. And
//! holding every surface to a share of the gap instead would keep triangles
//! that the level is there to take away.)

use super::{Pos, V3, cross, dot, find, sub};
use std::collections::HashSet;
use std::ops::Range;

/// Two surfaces face the same way: the cosine of the angle between them, from
/// which one can lie on the other rather than cross it or line it.
const ALONG: f32 = 0.5;
/// How far under a point another layer is looked for, and how far a surface
/// moves at most, in errors of the level.
const FAR: f32 = 3.0;
/// What is farther over a point may come nearer in the level: how far what
/// covers it is looked for, in errors too.
const OVER: f32 = 6.0;
/// The gap left between two layers, in errors.
const GAP: f32 = 0.25;
/// Moves smaller than this, in errors, are not worth another round.
const CLOSE: f32 = 0.0125;
/// Rounds of moves: more of them bring no more back into sight on worn
/// meshes, and move more.
const ROUNDS: usize = 3;
/// The error is counted as this one past it, a fraction of the mesh's largest
/// dimension: a mesh so small on screen has no details left.
const COARSEST: f32 = 0.05;
/// Triangles that have a point, about: a share of those of a denser mesh.
const POINTS: usize = 4096;
/// Those of one piece that have a point, at least: all of them in a smaller
/// piece (the stripe of a dense pair of trousers has few triangles).
const SMALL: u32 = 256;
/// Points of one piece closer than this, in errors, tell the same.
const APART: f32 = 0.7;
/// Triangles looked at before each of the two searches stops, for each point
/// on average, as if there were `POINTS` of them at most: what a mesh costs
/// stays bounded, whatever it is made of.
const LOOKS: usize = 1024;
/// Surfaces of the level kept at all the points together, at most, for the
/// same reason (24 MB).
const MEETINGS: usize = 1 << 20;
/// Cells of the grid along the mesh's largest dimension, at most.
const CELLS: f32 = 64.0;
/// Entries of the grid, at most, for each triangle: a mesh of long triangles
/// gets larger cells.
const ENTRIES: usize = 12;
/// A cell with triangles of several pieces.
const MIXED: u32 = u32::MAX;
/// What rounding may take from a coordinate, in the unit box.
const ROUND: f32 = 1e-5;

fn unit(n: V3) -> V3 {
    let len = dot(n, n).sqrt();
    if len > 0.0 { n.map(|v| v / len) } else { [0.0; 3] }
}

/// The axis a direction is closest to.
fn main_axis(n: V3) -> usize {
    (1..3).fold(0, |m, k| if n[k].abs() > n[m].abs() { k } else { m })
}

/// A point of the mesh as uploaded.
struct Point {
    at: V3,
    /// Which way the surface faces.
    n: V3,
    piece: u32,
}

/// The plane of a triangle: which way it faces, and how far along that.
struct Plane {
    n: V3,
    d: f32,
    piece: u32,
}

/// The triangles by cells of a grid over the unit box.
struct Grid<'a> {
    pos: &'a [Pos],
    tris: &'a [[u32; 3]],
    planes: Vec<Plane>,
    /// Cells for a length of 1.
    scale: f32,
    side: usize,
    /// The cells that the box of each triangle touches, on each axis.
    spans: Vec<[[u8; 2]; 3]>,
    starts: Vec<u32>,
    /// The triangles of each cell, with their pieces.
    list: Vec<[u32; 2]>,
    /// The piece that all the triangles of a cell belong to, or `MIXED`.
    only: Vec<u32>,
}

impl<'a> Grid<'a> {
    fn new(pos: &'a [Pos], tris: &'a [[u32; 3]], piece: &[u32]) -> Self {
        let planes = tris
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|p| pos[p as usize].p);
                let n = unit(cross(sub(b, a), sub(c, a)));
                Plane {
                    n,
                    d: dot(n, a),
                    piece: piece[t[0] as usize],
                }
            })
            .collect();
        let mut grid = Self {
            pos,
            tris,
            planes,
            scale: ((tris.len() as f32).sqrt() * 0.5).clamp(4.0, CELLS),
            side: 0,
            spans: Vec::new(),
            starts: Vec::new(),
            list: Vec::new(),
            only: Vec::new(),
        };
        loop {
            grid.spans = tris.iter().map(|t| grid.span(t)).collect();
            let entries = |s: &[[u8; 2]; 3]| s.iter().map(|[lo, hi]| usize::from(hi - lo) + 1).product::<usize>();
            if grid.scale <= 1.0 || grid.spans.iter().map(entries).sum::<usize>() <= tris.len() * ENTRIES + 4096 {
                break;
            }
            grid.scale *= 0.7;
        }
        grid.side = grid.line(0.5) + 1;
        let cells = grid.side.pow(3);
        let (mut starts, mut only) = (vec![0u32; cells + 1], vec![0u32; cells]);
        for t in 0..tris.len() {
            let own = grid.planes[t].piece;
            grid.each(t, |c| {
                only[c] = if starts[c] == 0 || only[c] == own { own } else { MIXED };
                starts[c] += 1;
            });
        }
        // (the end of each cell, that goes back to its start as it fills)
        for c in 1..=cells {
            starts[c] += starts[c - 1];
        }
        let mut list = vec![[0u32; 2]; starts[cells] as usize];
        for t in 0..tris.len() {
            let entry = [t as u32, grid.planes[t].piece];
            grid.each(t, |c| {
                starts[c] -= 1;
                list[starts[c] as usize] = entry;
            });
        }
        (grid.starts, grid.list, grid.only) = (starts, list, only);
        grid
    }

    fn line(&self, v: f32) -> usize {
        ((v.min(0.5) + 0.5) * self.scale).max(0.0) as usize
    }

    fn span(&self, t: &[u32; 3]) -> [[u8; 2]; 3] {
        let c = t.map(|p| self.pos[p as usize].p);
        std::array::from_fn(|k| {
            let (lo, hi) = (c[0][k].min(c[1][k]).min(c[2][k]), c[0][k].max(c[1][k]).max(c[2][k]));
            [self.line(lo - ROUND) as u8, self.line(hi + ROUND) as u8]
        })
    }

    fn each(&self, t: usize, mut put: impl FnMut(usize)) {
        let [x, y, z] = self.spans[t].map(|s| s.map(usize::from));
        for cz in z[0]..=z[1] {
            for cy in y[0]..=y[1] {
                for cx in x[0]..=x[1] {
                    put((cz * self.side + cy) * self.side + cx);
                }
            }
        }
    }

    /// The cells on the line through a point along the way it faces, from one
    /// height over it to another, as long as `on` goes on.
    fn walk(&self, p: &Point, [from, to]: [f32; 2], mut on: impl FnMut(usize) -> bool) {
        let main = main_axis(p.n);
        let (one, two) = ((main + 1) % 3, (main + 2) % 3);
        let stride = [1, self.side, self.side * self.side];
        let (start, end) = (p.at[main] + p.n[main] * from, p.at[main] + p.n[main] * to);
        let (lo, hi) = (start.min(end), start.max(end));
        let (first, last) = (self.line(lo - ROUND), self.line(hi + ROUND));
        for i in 0..=last - first {
            // (from the point on: what covers it is often near)
            let c = if end > start { first + i } else { last - i };
            // the part of the line in this slice of the grid
            let part = [(c as f32 / self.scale - 0.5).max(lo), ((c + 1) as f32 / self.scale - 0.5).min(hi)];
            let part = part.map(|v| (v - p.at[main]) / p.n[main]);
            let cells = |k: usize| {
                let [a, b] = part.map(|h| p.at[k] + p.n[k] * h);
                self.line(a.min(b) - ROUND)..=self.line(a.max(b) + ROUND)
            };
            for u in cells(one) {
                for v in cells(two) {
                    if !on(c * stride[main] + u * stride[one] + v * stride[two]) {
                        return;
                    }
                }
            }
        }
    }

    /// Whether another piece may be near the line.
    fn beside(&self, p: &Point, heights: [f32; 2]) -> bool {
        let mut other = false;
        self.walk(p, heights, |c| {
            other = self.starts[c] < self.starts[c + 1] && self.only[c] != p.piece;
            !other
        });
        other
    }

    /// The triangles straight over or under a point, from one height to
    /// another, as long as `found(triangle, height, shares of its corners)`
    /// goes on; those of its own piece only when `own`. One that lies in
    /// several cells may come several times.
    fn meet(&self, p: &Point, heights: [f32; 2], own: bool, looks: &mut usize, mut found: impl FnMut(usize, f32, [f32; 3]) -> bool) {
        let (lo, hi) = (heights[0].min(heights[1]), heights[0].max(heights[1]));
        self.walk(p, heights, |c| {
            if !own && self.only[c] == p.piece {
                return true;
            }
            let near = &self.list[self.starts[c] as usize..self.starts[c + 1] as usize];
            *looks = looks.saturating_sub(near.len());
            if *looks == 0 {
                return false;
            }
            for &[t, piece] in near {
                if !own && piece == p.piece {
                    continue;
                }
                let plane = &self.planes[t as usize];
                let along = dot(plane.n, p.n);
                if along < ALONG {
                    continue;
                }
                let height = (plane.d - dot(plane.n, p.at)) / along;
                if height < lo || height > hi {
                    continue;
                }
                let hit: V3 = std::array::from_fn(|k| p.at[k] + p.n[k] * height);
                let c = self.tris[t as usize].map(|p| self.pos[p as usize].p);
                let whole = cross(sub(c[1], c[0]), sub(c[2], c[0]));
                let share = |a: V3, b: V3| dot(cross(sub(b, a), sub(hit, a)), whole) / dot(whole, whole);
                let shares = [share(c[1], c[2]), share(c[2], c[0]), share(c[0], c[1])];
                if shares.iter().all(|s| *s >= -1e-4) && !found(t as usize, height, shares) {
                    return false;
                }
            }
            true
        });
    }
}

fn join(of: &mut [u32], a: u32, b: u32) {
    let (a, b) = (find(of, a), find(of, b));
    of[a.max(b) as usize] = a.min(b);
}

/// The piece of the mesh that each position belongs to: a layer shares no
/// point with the one under it. None when all is in one piece.
fn pieces(pos: &[Pos], tris: &[[u32; 3]]) -> Option<Vec<u32>> {
    let mut piece: Vec<u32> = (0..pos.len() as u32).collect();
    for t in tris {
        for k in 1..3 {
            join(&mut piece, t[0], t[k]);
        }
    }
    for p in 0..pos.len() as u32 {
        piece[p as usize] = find(&mut piece, p);
    }
    let first = piece[tris.first()?[0] as usize];
    tris.iter().any(|t| piece[t[0] as usize] != first).then_some(piece)
}

/// The points in sight, in the mesh as uploaded, that have another piece
/// close under them.
fn in_sight(pos: &[Pos], tris: &[[u32; 3]], piece: &[u32], error: f32) -> Vec<Point> {
    let grid = Grid::new(pos, tris, piece);
    let mut count = vec![0u32; pos.len()];
    for plane in &grid.planes {
        count[plane.piece as usize] += 1;
    }
    let every = (tris.len() / POINTS).max(1) as u32;
    let mut looks = tris.len().min(POINTS) * LOOKS;
    let mut taken = HashSet::new();
    let mut points = Vec::new();
    for (i, (t, plane)) in tris.iter().zip(&grid.planes).enumerate() {
        // (the share is picked by numbers mixed up: the triangles of a
        // regular surface come in rows)
        let every = every.min(count[plane.piece as usize].div_ceil(SMALL));
        let picked = (i as u32).wrapping_mul(0x9E37_79B1).rotate_left(12).is_multiple_of(every);
        if plane.n == [0.0; 3] || !picked {
            continue;
        }
        let c = t.map(|p| pos[p as usize].p);
        let p = Point {
            at: std::array::from_fn(|k| (c[0][k] + c[1][k] + c[2][k]) / 3.0),
            n: plane.n,
            piece: plane.piece,
        };
        let axis = main_axis(p.n);
        let spot = p.at.map(|v| (v / (APART * error)) as i32);
        if !taken.insert((spot, p.piece, axis, p.n[axis] > 0.0)) || !grid.beside(&p, [0.0, -FAR * error]) {
            continue;
        }
        let mut other = |to: f32| {
            let mut met = false;
            grid.meet(&p, [0.0, to], false, &mut looks, |_, _, _| {
                met = true;
                false
            });
            met
        };
        // (at the very same height, none is over the other; a search that
        // stopped has seen nothing over the point, and tells nothing)
        if other(-FAR * error) && !other(OVER * error) && looks > 0 {
            points.push(p);
        }
    }
    points
}

/// A surface of the level at a point.
struct Meeting {
    triangle: u32,
    height: f32,
    /// How much a move of each corner raises it there.
    lifts: [f32; 3],
    own: bool,
}

/// The highest surface of the point's piece there, and of the others: how
/// high, and which.
fn tops<'a>(met: &'a [Meeting], tris: &[[u32; 3]], lift: &[f32]) -> Option<[(f32, &'a Meeting); 2]> {
    let mut tops = [None; 2];
    for m in met {
        let corners = tris[m.triangle as usize];
        let height = m.height + (0..3).map(|k| m.lifts[k] * lift[corners[k] as usize]).sum::<f32>();
        let top: &mut Option<(f32, &Meeting)> = &mut tops[usize::from(!m.own)];
        if top.is_none_or(|t| height > t.0) {
            *top = Some((height, m));
        }
    }
    let [own, other] = tops;
    own.zip(other).map(<[_; 2]>::from)
}

/// How far each position moves in `made`, a level of this error (a fraction of
/// the unit box) of the mesh `tris`, for what was in sight to be so again.
/// Empty when nothing moves.
pub(super) fn moves(pos: &[Pos], tris: &[[u32; 3]], made: &[[u32; 3]], error: f32) -> Vec<V3> {
    if error.is_nan() || error <= 0.0 || made.is_empty() {
        return Vec::new();
    }
    let error = error.min(COARSEST);
    let Some(piece) = pieces(pos, tris) else {
        return Vec::new();
    };
    let points = in_sight(pos, tris, &piece, error);
    if points.is_empty() {
        return Vec::new();
    }

    // which way the surface faces at each position
    let mut facing = vec![[0f32; 3]; pos.len()];
    for t in tris {
        let [a, b, c] = t.map(|p| pos[p as usize].p);
        let n = cross(sub(b, a), sub(c, a));
        for &p in t {
            for k in 0..3 {
                facing[p as usize][k] += n[k];
            }
        }
    }
    for n in &mut facing {
        *n = unit(*n);
    }

    let grid = Grid::new(pos, made, &piece);
    let mut looks = points.len().min(POINTS) * LOOKS;
    let mut met: Vec<Meeting> = Vec::new();
    let mut places: Vec<Range<usize>> = Vec::new();
    for p in &points {
        let from = met.len();
        let heights = [-FAR * error, FAR * error];
        if grid.beside(p, heights) {
            grid.meet(p, heights, true, &mut looks, |t, height, shares| {
                let plane = &grid.planes[t];
                let along = dot(plane.n, p.n);
                met.push(Meeting {
                    triangle: t as u32,
                    height,
                    lifts: std::array::from_fn(|k| shares[k].max(0.0) * dot(facing[made[t][k] as usize], plane.n) / along),
                    own: plane.piece == p.piece,
                });
                met.len() < MEETINGS
            });
        }
        if met[from..].iter().any(|m| m.own) && met[from..].iter().any(|m| !m.own) {
            places.push(from..met.len());
        } else {
            met.truncate(from);
        }
    }

    // The places that share a corner go together: a move for one is felt by
    // the next.
    let corner = |place: &Range<usize>| made[met[place.start].triangle as usize][0];
    let mut group: Vec<u32> = (0..pos.len() as u32).collect();
    for place in &places {
        for m in &met[place.clone()] {
            made[m.triangle as usize].iter().for_each(|&p| join(&mut group, corner(place), p));
        }
    }
    let group: Vec<usize> = (0..pos.len() as u32).map(|p| find(&mut group, p) as usize).collect();
    // how many points of each group are hidden
    let hidden = |lift: &[f32]| {
        let mut count = vec![0u32; pos.len()];
        for place in &places {
            if tops(&met[place.clone()], made, lift).is_some_and(|[own, other]| other.0 >= own.0) {
                count[group[corner(place) as usize]] += 1;
            }
        }
        count
    };

    // Where two pieces cross each other, or lie in a coil, no move parts them
    // everywhere: each group keeps the round that hides the least, and one
    // that hides nothing is left alone.
    let mut lift = vec![0f32; pos.len()];
    let mut best = lift.clone();
    let mut fewest = hidden(&lift);
    for _ in 0..ROUNDS {
        let mut again = false;
        for place in &places {
            if fewest[group[corner(place) as usize]] == 0 {
                continue;
            }
            let Some([own, other]) = tops(&met[place.clone()], made, &lift) else {
                continue;
            };
            let missing = other.0 + GAP * error - own.0;
            // the smallest moves of the corners of both that part them as much
            let whole = own.1.lifts.iter().chain(&other.1.lifts).map(|l| l * l).sum::<f32>();
            if missing <= CLOSE * error || whole <= 1e-3 {
                continue;
            }
            for (m, way) in [(own.1, 1.0), (other.1, -1.0)] {
                for (k, &p) in made[m.triangle as usize].iter().enumerate() {
                    let at = &mut lift[p as usize];
                    let to = (*at + way * missing * m.lifts[k] / whole).clamp(-FAR * error, FAR * error);
                    again |= (to - *at).abs() > CLOSE * error;
                    *at = to;
                }
            }
        }
        if !again {
            break;
        }
        let left = hidden(&lift);
        for (p, &g) in group.iter().enumerate() {
            if left[g] < fewest[g] {
                best[p] = lift[p];
            }
        }
        for (f, l) in fewest.iter_mut().zip(left) {
            *f = l.min(*f);
        }
    }
    best.iter().zip(&facing).map(|(l, n)| n.map(|v| v * l)).collect()
}

#[cfg(test)]
mod tests {
    use super::super::{FARTHEST, LodLevel, LodOptions, LodTarget, Work};
    use super::*;
    use crate::MeshFace;

    /// The errors of what an avatar wears, 1 m high, seen from 2.5, 5 and
    /// 10 m.
    const ERRORS: [f32; 3] = [0.000_64, 0.0017, 0.0039];

    /// A part of a leg 1 m high: `nu` by `nv` quads, `turn` of its way round,
    /// `lift(share of the turn)` over the cloth.
    fn leg(nu: usize, nv: usize, turn: (f32, f32), lift: impl Fn(f32) -> f32) -> MeshFace {
        let at = |u: f32, v: f32| {
            let a = u * std::f32::consts::TAU;
            let r = 0.09 - 0.03 * v + 0.012 * (v * 9.0 + a).sin() + 0.002 * (v * 70.0 + 2.0 * a).sin();
            [a.cos() * r, a.sin() * r, v - 0.5]
        };
        let mut face = MeshFace::default();
        for j in 0..=nv {
            for i in 0..=nu {
                let across = i as f32 / nu as f32;
                let (u, v) = (turn.0 + (turn.1 - turn.0) * across, j as f32 / nv as f32);
                let n = unit(cross(sub(at(u + 1e-3, v), at(u - 1e-3, v)), sub(at(u, v + 1e-3), at(u, v - 1e-3))));
                let p = at(u, v);
                face.positions.push(std::array::from_fn(|k| p[k] + n[k] * lift(across)));
                face.normals.push(n);
                face.uvs.push([across, v]);
            }
        }
        let row = (nu + 1) as u16;
        for j in 0..nv as u16 {
            for i in 0..nu as u16 {
                let a = j * row + i;
                face.indices.extend_from_slice(&[a, a + 1, a + row + 1, a, a + row + 1, a + row]);
            }
        }
        face
    }

    fn cloth() -> MeshFace {
        leg(96, 160, (0.0, 1.0), |_| 0.0)
    }

    /// The level of error `error`, its layers kept in order or not.
    fn level(faces: &[MeshFace], error: f32, layers: bool) -> LodLevel {
        let options = LodOptions {
            layers,
            ..LodOptions::default()
        };
        let mut work = Work::build(faces, &options).expect("a mesh");
        work.reduce(&LodTarget {
            max_triangles: 0,
            max_error: error,
        });
        work.finish()
    }

    /// The highest point of `face` on the line through `p` along `n`.
    fn top(face: &MeshFace, p: V3, n: V3) -> Option<f32> {
        let heights = face.indices.as_chunks::<3>().0.iter().filter_map(|t| {
            let c = t.map(|i| face.positions[usize::from(i)]);
            let whole = cross(sub(c[1], c[0]), sub(c[2], c[0]));
            let slope = dot(whole, n);
            let height = dot(whole, sub(c[0], p)) / slope;
            let hit: V3 = std::array::from_fn(|k| p[k] + n[k] * height);
            let inside = (0..3).all(|k| dot(cross(sub(c[(k + 1) % 3], c[k]), sub(hit, c[k])), whole) >= 0.0);
            (slope > 0.0 && height.abs() < 0.03 && inside).then_some(height)
        });
        heights.reduce(f32::max)
    }

    /// The share of what is in sight of face `upper` of `mesh` that its face
    /// `lower` hides in `made`. (Not looked at in the middle of the
    /// triangles, which is where the levels are corrected.)
    fn hidden(made: &[MeshFace], [upper, lower]: [usize; 2], mesh: &[MeshFace]) -> f32 {
        let triangles = mesh[upper].indices.as_chunks::<3>().0;
        let step = (triangles.len() / 600).max(1);
        let (mut seen, mut under) = (0, 0);
        for t in triangles.iter().step_by(step) {
            let c = t.map(|v| mesh[upper].positions[usize::from(v)]);
            let p: V3 = std::array::from_fn(|k| 0.6 * c[0][k] + 0.3 * c[1][k] + 0.1 * c[2][k]);
            let n = unit(cross(sub(c[1], c[0]), sub(c[2], c[0])));
            if mesh.iter().any(|f| top(f, p, n).is_some_and(|height| height > 1e-5)) {
                continue;
            }
            seen += 1;
            under += usize::from(top(&made[upper], p, n).is_some_and(|own| top(&made[lower], p, n).is_some_and(|below| below > own)));
        }
        assert!(seen > 100, "{seen} points in sight");
        under as f32 / seen as f32
    }

    fn farthest(a: &[MeshFace], b: &[MeshFace]) -> f32 {
        let pairs = a.iter().zip(b).flat_map(|(a, b)| a.positions.iter().zip(&b.positions));
        pairs.map(|(p, q)| dot(sub(*p, *q), sub(*p, *q)).sqrt()).fold(0.0, f32::max)
    }

    /// Issue #7476: the stripes of a pair of trousers, gone from 2.5 m.
    #[test]
    fn a_stripe_stays_over_the_cloth() {
        for (columns, lift) in [(2, 0.000_05), (2, 0.0002), (2, 0.001), (40, 0.0002)] {
            let stripe = leg(columns, 160, (0.25, 0.25 + columns as f32 / 96.0), |_| lift);
            let mesh = [cloth(), stripe];
            let (mut lost, mut left) = (0.0f32, 0.0f32);
            for error in ERRORS {
                let (made, plain) = (level(&mesh, error, true), level(&mesh, error, false));
                (lost, left) = (
                    lost.max(hidden(&plain.faces, [1, 0], &mesh)),
                    left.max(hidden(&made.faces, [1, 0], &mesh)),
                );
                // for no triangle more, and moves that do not show
                assert_eq!(made.source_vertices, plain.source_vertices);
                assert!(made.faces.iter().zip(&plain.faces).all(|(a, b)| a.indices == b.indices));
                assert!(farthest(&made.faces, &plain.faces) <= 3.01 * error);
            }
            assert!(
                lost > 0.05 && left < 0.25 * lost,
                "{columns} columns, {lift} m over: {lost} -> {left}"
            );
        }
    }

    /// Whichever comes first in the mesh: what another layer covers does not
    /// ask to come out.
    #[test]
    fn a_pile_of_layers_stays_in_order() {
        let pile: Vec<MeshFace> = (0..3)
            .map(|i| leg(96 - 24 * i, 160, (0.1, 0.9 - 0.2 * i as f32), move |_| 0.0002 * i as f32))
            .collect();
        let reversed: Vec<MeshFace> = pile.iter().rev().cloned().collect();
        let both = |error, layers| {
            let mut faces = level(&reversed, error, layers).faces;
            faces.reverse();
            [level(&pile, error, layers).faces, faces]
        };
        // (not from 2.5 m: with a point for 17 triangles of a mesh this dense,
        // half of the little that crosses there stays between two points)
        for error in &ERRORS[1..] {
            for (made, plain) in both(*error, true).iter().zip(&both(*error, false)) {
                for i in 1..pile.len() {
                    let (lost, left) = (hidden(plain, [i, i - 1], &pile), hidden(made, [i, i - 1], &pile));
                    assert!(lost > 0.1 && left < 0.25 * lost, "layer {i}, error {error}: {lost} -> {left}");
                }
            }
        }
    }

    /// The faces of an asset are in a unit box, whatever the proportions.
    #[test]
    fn the_moves_follow_the_proportions_of_the_mesh() {
        let scale = [0.4f32, 0.05, 1.7];
        let raw = |f: &MeshFace| MeshFace {
            positions: f.positions.iter().map(|p| std::array::from_fn(|k| p[k] / scale[k])).collect(),
            normalized_scale: Some(scale),
            ..f.clone()
        };
        let made = |mesh: &[MeshFace], layers| -> Vec<MeshFace> {
            let mesh: Vec<MeshFace> = mesh.iter().map(raw).collect();
            let modelled = |f: &MeshFace| MeshFace {
                positions: f.positions.iter().map(|p| std::array::from_fn(|k| p[k] * scale[k])).collect(),
                ..f.clone()
            };
            level(&mesh, ERRORS[2], layers).faces.iter().map(modelled).collect()
        };
        let mesh = [cloth(), leg(2, 160, (0.25, 0.27), |_| 0.0002)];
        let (kept, plain) = (made(&mesh, true), made(&mesh, false));
        let (lost, left) = (hidden(&plain, [1, 0], &mesh), hidden(&kept, [1, 0], &mesh));
        assert!(lost > 0.05 && left < 0.25 * lost, "{lost} -> {left}");
        assert!(farthest(&kept, &plain) <= 3.01 * ERRORS[2]);
    }

    /// A mesh modelled as flat as a sheet, or whose file says so: in the unit
    /// box of its faces, a move along its thin side has no other limit.
    #[test]
    fn a_vertex_of_a_flat_mesh_stays_near() {
        // (an arch, and a narrower one under it: flattened, it is over it)
        let arch = |half: f32, under: f32| {
            let mut face = MeshFace::default();
            for i in 0..=40u16 {
                let x = (f32::from(i) / 20.0 - 1.0) * half;
                let z = 0.5 - 4.0 * x * x - under;
                face.positions.extend([[x, -0.5, z], [x, 0.5, z]]);
                if i < 40 {
                    let a = 2 * i;
                    face.indices.extend_from_slice(&[a, a + 2, a + 1, a + 1, a + 2, a + 3]);
                }
            }
            face.normals = vec![[0.0, 0.0, 1.0]; face.positions.len()];
            face
        };
        let mut most = 0.0f32;
        for thin in [0.03, 0.001, 1e-6, 1e-20, 1e-39] {
            let mesh = [arch(0.5, 0.0), arch(0.3, 0.1)].map(|face| MeshFace {
                normalized_scale: Some([1.0, 1.0, thin]),
                ..face
            });
            let (made, plain) = (level(&mesh, 0.02, true), level(&mesh, 0.02, false));
            let moved = farthest(&made.faces, &plain.faces);
            assert!(moved <= FARTHEST + 1e-6, "{thin} m thick: {moved}");
            most = most.max(moved);
        }
        assert!(most > 0.9 * FARTHEST, "{most}");
    }

    /// Without layers the level is the same to the bit: one surface, two far
    /// apart, a lining that faces the other way.
    #[test]
    fn a_mesh_without_layers_is_left_alone() {
        let mut lining = leg(96, 160, (0.0, 1.0), |_| -0.0002);
        lining.indices.as_chunks_mut::<3>().0.iter_mut().for_each(|t| t.swap(1, 2));
        lining.normals.as_flattened_mut().iter_mut().for_each(|v| *v = -*v);
        for mesh in [
            vec![cloth()],
            vec![cloth(), leg(40, 160, (0.0, 0.4), |_| 0.03)],
            vec![cloth(), lining],
        ] {
            for error in ERRORS {
                assert_eq!(level(&mesh, error, true).faces, level(&mesh, error, false).faces);
            }
        }
    }

    /// Layers that the level keeps in order by itself are the same to the bit.
    #[test]
    fn layers_still_in_order_are_left_alone() {
        // (high enough for that, and near enough for a move to widen the gap)
        let mesh = [cloth(), leg(2, 160, (0.25, 0.27), |_| 0.0007)];
        assert_eq!(level(&mesh, ERRORS[0], true).faces, level(&mesh, ERRORS[0], false).faces);
    }

    /// Two pieces that go through each other: neither is in front everywhere,
    /// and neither is brought out at the cost of the other.
    #[test]
    fn pieces_that_cross_are_not_made_worse() {
        let mesh = [cloth(), leg(40, 160, (0.1, 0.5), |across| 0.004 * (across * 9.0).sin())];
        for error in ERRORS {
            let (made, plain) = (level(&mesh, error, true), level(&mesh, error, false));
            for faces in [[0, 1], [1, 0]] {
                let (before, after) = (hidden(&plain.faces, faces, &mesh), hidden(&made.faces, faces, &mesh));
                assert!(after <= before + 0.01, "{faces:?}, error {error}: {before} -> {after}");
            }
        }
    }

    /// Broken and hostile meshes: thousands of sheets in one place, triangles
    /// of no area, one as large as the mesh; and an error that is no number.
    #[test]
    fn a_hostile_mesh_ends_and_stays_finite() {
        let sheets = |step: f32| {
            let mut face = MeshFace::default();
            for i in 0..5000u16 {
                let z = f32::from(i) * step;
                let wide = if i % 7 == 0 { 0.0 } else { 0.5 };
                let base = face.positions.len() as u16;
                face.positions.extend([[-0.5, -0.5, z], [0.5, -wide, z], [0.0, wide, z]]);
                face.indices.extend([base, base + 1, base + 2]);
            }
            face.normals = vec![[0.0, 0.0, 1.0]; face.positions.len()];
            face
        };
        let face = sheets(-1e-7);
        for error in [0.01, 1e30, f32::INFINITY, f32::NAN] {
            let made = level(std::slice::from_ref(&face), error, true);
            assert!(made.faces.iter().flat_map(|f| &f.positions).flatten().all(|v| v.is_finite()));
        }
        // The one on top comes first in the mesh, or last: the search stops
        // before that, and says of none that it is in sight.
        for (step, seen) in [(-1e-7, 1), (1e-7, 0)] {
            let faces = [sheets(step)];
            let work = Work::build(&faces, &LodOptions::default()).expect("a mesh");
            let piece = pieces(&work.pos, &work.tri_p).expect("sheets");
            assert_eq!(in_sight(&work.pos, &work.tri_p, &piece, 0.01).len(), seen);
        }
        let faces = [face];
        let work = Work::build(&faces, &LodOptions::default()).expect("a mesh");
        for error in [f32::NAN, -1.0, 0.0] {
            assert!(moves(&work.pos, &work.tri_p, &work.tri_p, error).is_empty());
        }
        assert!(moves(&work.pos, &[], &[], 0.01).is_empty());
    }

    /// The levels are kept on the disk, and made by whatever job comes first.
    #[test]
    fn the_same_level_comes_from_every_thread() {
        let mesh = [cloth(), leg(2, 160, (0.25, 0.27), |_| 0.0002)];
        let first = level(&mesh, ERRORS[1], true);
        assert_ne!(first.faces, level(&mesh, ERRORS[1], false).faces);
        std::thread::scope(|s| {
            let others: Vec<_> = (0..4).map(|_| s.spawn(|| level(&mesh, ERRORS[1], true).faces)).collect();
            for other in others {
                assert_eq!(other.join().expect("a level"), first.faces);
            }
        });
    }
}
