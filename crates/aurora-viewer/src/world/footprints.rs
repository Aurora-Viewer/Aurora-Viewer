//! The ground a mesh covers, for the maps: its outline seen along one of
//! its own axes, with its holes (a fence around a garden is a line, not the
//! garden), found once per mesh away from the frame and kept.
//!
//! Ours: the reference viewers draw every object of their mini-map as a
//! square of its mean size (LLNetMap::renderScaledPointGlobal).
//!
//! A footprint is made from the triangles of the finest level of detail
//! the scene holds, so nothing is downloaded for it: a mesh the scene never
//! drew keeps its box on the maps, and a footprint made from a coarse level
//! is made again once the scene holds a finer one. The triangles are drawn
//! into a small grid; the edges of what they cover are followed into
//! loops, the loops straightened, and what they enclose cut into
//! trapezoids. The result is in the mesh's own space (-0.5 to 0.5 along an
//! axis the mesh fills): a map stretches and turns it like the object.

use crate::scene::meshes::NoFaces;
use aurora_assets::mesh::MeshFace;
use glam::Vec2;
use std::collections::{HashMap, HashSet};
use std::ops::{Range, RangeInclusive};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Cells along a side of the grid a mesh is drawn into.
const GRID: usize = 96;
/// How far a loop may stray from the edges of the cells when it is
/// straightened, in cells: past the steps of a slanted wall, and short of a
/// wall one cell wide.
const TOLERANCE: f32 = 0.8;
/// The most corners the loops of a footprint keep together, and those of
/// the one for a mesh drawn small.
const MOST_CORNERS: usize = 40;
const FEW_CORNERS: usize = 14;
/// The most trapezoids a footprint is cut into.
const MOST_PIECES: usize = 96;
/// A loop that encloses less than this many cells is noise.
const SMALLEST: f32 = 4.0;
/// What the straightened loops must keep of the cells covered: past that,
/// they are no longer the mesh.
const KEPT: RangeInclusive<f32> = 0.6..=1.5;
/// A level of detail coarser than the finest must span this much of the
/// mesh's box along both axes: creators often empty the coarse levels of a
/// mesh down to a triangle.
const FILLS: f32 = 0.6;
/// The finest level of detail of a mesh.
const FINEST: u8 = 3;
/// The scene is asked again for a mesh, or for a finer level of it, after
/// this long.
const RETRY: Duration = Duration::from_secs(10);
/// Footprints made at once, at most: the others wait for the next frames.
const MOST_AT_WORK: usize = 4;
/// Past this many meshes, those known are forgotten and made again.
const MOST_KNOWN: usize = 8192;

/// What a mesh covers of the plane of two of its axes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ground {
    /// The corners of the triangles, then those of the loops.
    pub points: Vec<Vec2>,
    /// What it covers: a list of triangles over the first `points`.
    pub triangles: Vec<u16>,
    /// Its edges, as closed loops over the last `points`: what is covered
    /// is on the left of each (an outline turns counter-clockwise, a hole
    /// clockwise).
    pub loops: Vec<Range<usize>>,
}

impl Ground {
    /// How many of its points its triangles are made of.
    pub fn filled(&self) -> usize {
        self.loops.first().map_or(self.points.len(), |l| l.start)
    }

    fn corners(&self) -> usize {
        self.points.len() - self.filled()
    }

    /// What the loops traced around the covered cells enclose, straightened
    /// until they keep `most` corners at most. None when that leaves
    /// something else than what the `covered` cells show.
    fn of_loops(traced: &[Vec<Vec2>], covered: f32, most: usize) -> Option<Ground> {
        let mut tolerance = TOLERANCE;
        let loops = loop {
            let loops: Vec<Vec<Vec2>> = traced
                .iter()
                .map(|l| straightened(l, tolerance))
                .filter(|l| l.len() >= 3 && area(l).abs() >= SMALLEST)
                .collect();
            if loops.iter().map(Vec::len).sum::<usize>() <= most {
                break loops;
            }
            tolerance *= 1.5;
            if tolerance > GRID as f32 * 0.2 {
                return None;
            }
        };
        let kept: f32 = loops.iter().map(|l| area(l)).sum();
        if loops.is_empty() || !KEPT.contains(&(kept / covered)) {
            return None;
        }
        let mut ground = Ground::default();
        trapezoids(&loops, &mut ground);
        if ground.triangles.is_empty() || ground.triangles.len() > MOST_PIECES * 6 {
            return None;
        }
        for l in &loops {
            let first = ground.points.len();
            ground.points.extend(l);
            ground.loops.push(first..ground.points.len());
        }
        Some(ground)
    }
}

/// The ground a mesh covers seen along one of its axes, in the plane of
/// the two others.
#[derive(Debug, PartialEq)]
pub struct Footprint {
    /// For a mesh drawn large.
    pub fine: Ground,
    /// For one drawn small, when `fine` has too many corners for that.
    coarse: Option<Ground>,
    /// How much of the mesh's space it spans along the two axes.
    span: Vec2,
}

/// The two axes a footprint seen along `axis` is drawn in, in this order.
pub fn kept_axes(axis: usize) -> (usize, usize) {
    ((axis + 1) % 3, (axis + 2) % 3)
}

impl Footprint {
    /// What to draw of a mesh that is small on the map: None when its
    /// footprint is too intricate for that, and its box does.
    pub fn small(&self) -> Option<&Ground> {
        if self.fine.corners() <= FEW_CORNERS {
            Some(&self.fine)
        } else {
            self.coarse.as_ref()
        }
    }

    /// The footprint of a mesh seen along `axis` (0 x, 1 y, 2 z). None
    /// when it has no triangle, or nothing a map can draw.
    pub fn of_faces(faces: &[MeshFace], axis: usize) -> Option<Footprint> {
        let (a, b) = kept_axes(axis);
        let flat = |p: &[f32; 3]| Vec2::new(p[a], p[b]);
        let triangles: Vec<[Vec2; 3]> = faces
            .iter()
            .flat_map(|face| {
                face.indices.as_chunks::<3>().0.iter().filter_map(move |t| {
                    let corner = |i: u16| face.positions.get(i as usize).map(flat);
                    Some([corner(t[0])?, corner(t[1])?, corner(t[2])?])
                })
            })
            .collect();
        Footprint::of_triangles(&triangles)
    }

    /// The footprint of triangles already seen along the axis.
    pub fn of_triangles(triangles: &[[Vec2; 3]]) -> Option<Footprint> {
        let corners = || triangles.iter().flatten().copied().filter(|p| p.is_finite());
        let low = corners().reduce(Vec2::min)?;
        let high = corners().reduce(Vec2::max)?;
        let span = high - low;
        if span.min_element() <= 1e-6 {
            return None;
        }
        let to_cells = Vec2::splat(GRID as f32) / span;
        let grid = Grid::covered(triangles.iter().map(|t| t.map(|p| (p - low) * to_cells)));
        let covered = grid.cells.iter().filter(|c| **c).count() as f32;
        let traced = grid.loops();
        let back = |mut ground: Ground| {
            for p in &mut ground.points {
                *p = *p / to_cells + low;
            }
            ground
        };
        let fine = Ground::of_loops(&traced, covered, MOST_CORNERS)?;
        let coarse = (fine.corners() > FEW_CORNERS)
            .then(|| Ground::of_loops(&traced, covered, FEW_CORNERS))
            .flatten();
        Some(Footprint {
            fine: back(fine),
            coarse: coarse.map(back),
            span,
        })
    }
}

/// The cells of the grid that a triangle covers. A cell is what lies from
/// its corner to the next ones, those left out.
struct Grid {
    cells: Vec<bool>,
}

impl Grid {
    fn covered(triangles: impl Iterator<Item = [Vec2; 3]>) -> Grid {
        let mut grid = Grid {
            cells: vec![false; GRID * GRID],
        };
        let mut left = GRID * GRID;
        let first = |v: f32| (v.floor().max(0.0) as usize).min(GRID - 1);
        let last = |v: f32, first: usize| ((v.ceil() as isize - 1).max(first as isize) as usize).min(GRID - 1);
        for t in triangles {
            if left == 0 {
                break;
            }
            if t.iter().any(|p| !p.is_finite()) {
                continue;
            }
            let low = t[0].min(t[1]).min(t[2]);
            let high = t[0].max(t[1]).max(t[2]);
            // a face seen on its edge (a wall) is a line: it covers the
            // cells it runs along, where a face covers those it enters
            let line = (t[1] - t[0]).perp_dot(t[2] - t[0]).abs() < 1e-6;
            // each side of the triangle parts it from the cells beyond
            let sides = [t[1] - t[0], t[2] - t[1], t[0] - t[2]].map(|d| Vec2::new(d.y, -d.x));
            let spans = sides.map(|n| {
                let along = t.map(|p| n.dot(p));
                (n, along[0].min(along[1]).min(along[2]), along[0].max(along[1]).max(along[2]))
            });
            let (x0, y0) = (first(low.x), first(low.y));
            for y in y0..=last(high.y, y0) {
                for x in x0..=last(high.x, x0) {
                    let at = y * GRID + x;
                    if grid.cells[at] {
                        continue;
                    }
                    let centre = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                    let reached = spans.iter().all(|&(n, least, most)| {
                        let (middle, reach) = (n.dot(centre), 0.5 * (n.x.abs() + n.y.abs()));
                        if line {
                            middle + reach >= least && middle - reach <= most
                        } else {
                            middle + reach > least && middle - reach < most
                        }
                    });
                    if reached {
                        grid.cells[at] = true;
                        left -= 1;
                    }
                }
            }
        }
        grid
    }

    fn is_covered(&self, x: isize, y: isize) -> bool {
        let inside = |v: isize| (0..GRID as isize).contains(&v);
        inside(x) && inside(y) && self.cells[y as usize * GRID + x as usize]
    }

    /// The edges between what is covered and what is not, as closed loops
    /// of grid corners with the covered cells on their left.
    fn loops(&self) -> Vec<Vec<Vec2>> {
        const NONE: u32 = u32::MAX;
        let side = GRID + 1;
        let corner = |x: usize, y: usize| (y * side + x) as u32;
        // the edges leaving each corner: two at most, where two covered
        // cells touch by a corner
        let mut leaving = vec![[NONE; 2]; side * side];
        let mut edge = |from: u32, to: u32| {
            let slot = &mut leaving[from as usize];
            slot[if slot[0] == NONE { 0 } else { 1 }] = to;
        };
        for y in 0..GRID {
            for x in 0..GRID {
                let (xi, yi) = (x as isize, y as isize);
                if !self.is_covered(xi, yi) {
                    continue;
                }
                if !self.is_covered(xi, yi - 1) {
                    edge(corner(x, y), corner(x + 1, y));
                }
                if !self.is_covered(xi + 1, yi) {
                    edge(corner(x + 1, y), corner(x + 1, y + 1));
                }
                if !self.is_covered(xi, yi + 1) {
                    edge(corner(x + 1, y + 1), corner(x, y + 1));
                }
                if !self.is_covered(xi - 1, yi) {
                    edge(corner(x, y + 1), corner(x, y));
                }
            }
        }
        let place = |c: u32| Vec2::new((c as usize % side) as f32, (c as usize / side) as f32);
        let mut loops = Vec::new();
        for start in 0..leaving.len() as u32 {
            while leaving[start as usize] != [NONE; 2] {
                let mut points = Vec::new();
                let (mut at, mut heading) = (start, Vec2::ZERO);
                loop {
                    let slot = &mut leaving[at as usize];
                    // where two leave, the one that turns right goes on to
                    // the cell that touches by the corner: a wall one cell
                    // wide that runs askew stays one loop
                    let pick = match (slot[0], slot[1]) {
                        (NONE, NONE) => break,
                        (_, NONE) => 0,
                        (NONE, _) => 1,
                        (one, other) => {
                            let turn = |to: u32| heading.perp_dot(place(to) - place(at));
                            if turn(one) <= turn(other) { 0 } else { 1 }
                        }
                    };
                    let to = std::mem::replace(&mut slot[pick], NONE);
                    points.push(place(at));
                    heading = place(to) - place(at);
                    at = to;
                    if at == start {
                        break;
                    }
                }
                if points.len() >= 4 {
                    loops.push(points);
                }
            }
        }
        loops
    }
}

/// The area a loop encloses, positive when it turns counter-clockwise.
fn area(points: &[Vec2]) -> f32 {
    let n = points.len();
    (0..n).map(|i| points[i].perp_dot(points[(i + 1) % n])).sum::<f32>() * 0.5
}

/// A closed loop with the corners it can do without left out: none of
/// those is further than `tolerance` from the loop kept (Douglas-Peucker,
/// between the first corner and the one furthest from it).
fn straightened(points: &[Vec2], tolerance: f32) -> Vec<Vec2> {
    let n = points.len();
    if n < 4 {
        return points.to_vec();
    }
    let far = (1..n)
        .max_by(|&i, &j| {
            points[i]
                .distance_squared(points[0])
                .total_cmp(&points[j].distance_squared(points[0]))
        })
        .unwrap_or(n / 2);
    let mut keep = vec![false; n];
    (keep[0], keep[far]) = (true, true);
    // the loop as a line that comes back to its first corner
    let at = |i: usize| points[i % n];
    let mut spans = vec![(0, far), (far, n)];
    while let Some((from, to)) = spans.pop() {
        let (a, b) = (at(from), at(to));
        let along = b - a;
        // from the stretch between the two, not from its line
        let off = |p: Vec2| {
            let t = if along.length_squared() < 1e-12 {
                0.0
            } else {
                ((p - a).dot(along) / along.length_squared()).clamp(0.0, 1.0)
            };
            p.distance(a + along * t)
        };
        let worst = (from + 1..to).max_by(|&i, &j| off(at(i)).total_cmp(&off(at(j))));
        if let Some(worst) = worst.filter(|&i| off(at(i)) > tolerance) {
            keep[worst] = true;
            spans.extend([(from, worst), (worst, to)]);
        }
    }
    (0..n).filter(|&i| keep[i]).map(|i| points[i]).collect()
}

/// What the loops enclose, cut into trapezoids between the heights of
/// their corners: a point is inside when a line from it crosses the loops
/// an odd number of times, so a hole is one. A trapezoid goes on through
/// the heights where its two sides do. Added to `into` as triangles.
fn trapezoids(loops: &[Vec<Vec2>], into: &mut Ground) {
    const NEAR: f32 = 1e-4;
    let mut heights: Vec<f32> = loops.iter().flatten().map(|p| p.y).collect();
    heights.sort_unstable_by(f32::total_cmp);
    heights.dedup_by(|a, b| (*a - *b).abs() < NEAR);
    // the sides that climb or descend, each from its lower end
    let sides: Vec<(Vec2, Vec2)> = loops
        .iter()
        .flat_map(|l| (0..l.len()).map(move |i| (l[i], l[(i + 1) % l.len()])))
        .filter(|(p, q)| (p.y - q.y).abs() >= NEAR)
        .map(|(p, q)| if p.y < q.y { (p, q) } else { (q, p) })
        .collect();
    // where the sides cross a band, at its bottom and at its top
    let mut crossings: Vec<(f32, f32, usize)> = Vec::new();
    // the trapezoids of the band below: their two sides and first point
    let mut open: Vec<(usize, usize, usize)> = Vec::new();
    for band in heights.windows(2) {
        let (low, high) = (band[0], band[1]);
        crossings.clear();
        for (i, &(p, q)) in sides.iter().enumerate() {
            if p.y <= low + NEAR && q.y >= high - NEAR {
                let x = |y: f32| p.x + (q.x - p.x) * ((y - p.y) / (q.y - p.y)).clamp(0.0, 1.0);
                crossings.push((x(low), x(high), i));
            }
        }
        crossings.sort_unstable_by(|a, b| (a.0 + a.1).total_cmp(&(b.0 + b.1)));
        let mut going = Vec::with_capacity(crossings.len() / 2);
        for &[left, right] in crossings.as_chunks::<2>().0 {
            if let Some(&(_, _, first)) = open.iter().find(|o| o.0 == left.2 && o.1 == right.2) {
                into.points[first + 2] = Vec2::new(right.1, high);
                into.points[first + 3] = Vec2::new(left.1, high);
                going.push((left.2, right.2, first));
                continue;
            }
            if right.0 - left.0 < NEAR && right.1 - left.1 < NEAR {
                continue;
            }
            let first = into.points.len();
            if first + 4 > u16::MAX as usize {
                return;
            }
            into.points.extend([
                Vec2::new(left.0, low),
                Vec2::new(right.0, low),
                Vec2::new(right.1, high),
                Vec2::new(left.1, high),
            ]);
            let at = first as u16;
            into.triangles.extend([at, at + 1, at + 2, at, at + 2, at + 3]);
            going.push((left.2, right.2, first));
        }
        open = going;
    }
}

/// What is known of the footprint of a mesh seen along an axis.
enum Known {
    /// Being made. What it was until then, and the level that this was made from (None:
    /// it is the first time).
    AtWork {
        footprint: Option<Arc<Footprint>>,
        lod: Option<u8>,
    },
    /// Made from level `lod` of the mesh (0 to 3; None: that level gives
    /// nothing a map can use, the mesh keeps its box). `asked`: when the
    /// scene was last asked for a finer level.
    Made {
        footprint: Option<Arc<Footprint>>,
        lod: u8,
        asked: Instant,
    },
    /// The scene did not hold the mesh when it was last asked, or the disk had lost
    /// it.
    NotHeld(Instant),
}

/// Of a mesh seen along an axis, from this level: None when that gives nothing a map
/// can use.
type Made = ((Uuid, u8), u8, Result<Option<Footprint>, NoFaces>);

/// The footprints of the meshes the maps drew, kept for the session.
pub struct Footprints {
    known: HashMap<(Uuid, u8), Known>,
    /// What a map found missing while it drew, for the next `refresh`.
    wanted: Mutex<HashSet<(Uuid, u8)>>,
    made: (crossbeam_channel::Sender<Made>, crossbeam_channel::Receiver<Made>),
    at_work: usize,
    /// Counts the footprints that arrived: a map redraws its meshes then.
    revision: u64,
}

impl Known {
    /// Nothing finer came than what was there, from level `lod`.
    fn as_before(footprint: Option<Arc<Footprint>>, lod: Option<u8>, asked: Instant) -> Known {
        match lod {
            Some(lod) => Known::Made { footprint, lod, asked },
            None => Known::NotHeld(asked),
        }
    }
}

impl Default for Footprints {
    fn default() -> Self {
        Footprints {
            known: HashMap::new(),
            wanted: Mutex::new(HashSet::new()),
            made: crossbeam_channel::unbounded(),
            at_work: 0,
            revision: 0,
        }
    }
}

impl Footprints {
    /// The footprint of mesh `id` seen along `axis`, if it is made. One
    /// that is not, or that a finer level of the mesh may better, is noted
    /// for the next `refresh`.
    pub fn get(&self, id: Uuid, axis: usize) -> Option<Arc<Footprint>> {
        let key = (id, axis as u8);
        let (footprint, settled) = match self.known.get(&key) {
            Some(Known::AtWork { footprint, .. }) => (footprint.clone(), true),
            Some(Known::Made { footprint, lod, .. }) => (footprint.clone(), *lod >= FINEST),
            Some(Known::NotHeld(_)) | None => (None, false),
        };
        if !settled && let Ok(mut wanted) = self.wanted.lock() {
            wanted.insert(key);
        }
        footprint
    }

    /// Changes when a footprint arrives.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Once a frame: take in the footprints made, and start those the maps
    /// asked for. `held` gives the finest level the scene holds of a mesh
    /// (0 to 3) and what decodes its triangles (None while it holds none),
    /// `run` starts a job away from the frame.
    pub fn refresh<M: FnOnce() -> Result<Vec<MeshFace>, NoFaces> + Send + 'static>(
        &mut self,
        now: Instant,
        mut held: impl FnMut(&Uuid) -> Option<(u8, M)>,
        mut run: impl FnMut(Box<dyn FnOnce() + Send>),
    ) {
        while let Ok((key, lod, made)) = self.made.1.try_recv() {
            self.at_work = self.at_work.saturating_sub(1);
            let (before, tried) = match self.known.remove(&key) {
                Some(Known::AtWork { footprint, lod }) => (footprint, lod),
                _ => (None, None),
            };
            if made == Err(NoFaces::Gone) {
                self.known.insert(key, Known::as_before(before, tried, now));
                continue;
            }
            let believed = |f: &Footprint| lod >= FINEST || f.span.min_element() >= FILLS;
            let footprint = made.ok().flatten().filter(believed).map(Arc::new);
            self.revision += u64::from(footprint.is_some());
            self.known.insert(
                key,
                Known::Made {
                    footprint: footprint.or(before),
                    lod,
                    asked: now,
                },
            );
        }
        let Ok(wanted) = self.wanted.get_mut() else {
            return;
        };
        if wanted.is_empty() {
            return;
        }
        if self.known.len() > MOST_KNOWN {
            self.known.retain(|_, known| matches!(known, Known::AtWork { .. }));
        }
        let mut later = HashSet::new();
        for key in wanted.drain() {
            let (tried, asked, before) = match self.known.get(&key) {
                Some(Known::AtWork { .. }) => continue,
                Some(Known::Made { footprint, lod, asked }) => (Some(*lod), Some(*asked), footprint.clone()),
                Some(Known::NotHeld(asked)) => (None, Some(*asked), None),
                None => (None, None, None),
            };
            if tried.is_some_and(|lod| lod >= FINEST) || asked.is_some_and(|t| now.duration_since(t) < RETRY) {
                continue;
            }
            if self.at_work >= MOST_AT_WORK {
                // the maps ask again for those left out here
                if later.len() < 256 {
                    later.insert(key);
                }
                continue;
            }
            match held(&key.0) {
                Some((lod, faces)) if tried.is_none_or(|tried| lod > tried) => {
                    let known = Known::AtWork {
                        footprint: before,
                        lod: tried,
                    };
                    self.known.insert(key, known);
                    self.at_work += 1;
                    let made = self.made.0.clone();
                    run(Box::new(move || {
                        let footprint = faces().map(|faces| Footprint::of_faces(&faces, key.1 as usize));
                        let _ = made.send((key, lod, footprint));
                    }));
                }
                _ => {
                    self.known.insert(key, Known::as_before(before, tried, now));
                }
            }
        }
        *wanted = later;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rectangle(low: Vec2, high: Vec2) -> [[Vec2; 3]; 2] {
        let (a, b, c, d) = (low, Vec2::new(high.x, low.y), high, Vec2::new(low.x, high.y));
        [[a, b, c], [a, c, d]]
    }

    fn covered(ground: &Ground) -> f32 {
        ground
            .triangles
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let [a, b, c] = t.map(|i| ground.points[i as usize]);
                (b - a).perp_dot(c - a).abs() * 0.5
            })
            .sum()
    }

    fn inside(ground: &Ground, p: Vec2) -> bool {
        ground.triangles.as_chunks::<3>().0.iter().any(|t| {
            let [a, b, c] = t.map(|i| ground.points[i as usize]);
            let turns = [(b - a).perp_dot(p - a), (c - b).perp_dot(p - b), (a - c).perp_dot(p - c)];
            turns.iter().all(|t| *t >= 0.0) || turns.iter().all(|t| *t <= 0.0)
        })
    }

    fn square_face(side: f32) -> MeshFace {
        let h = side * 0.5;
        MeshFace {
            positions: vec![[-h, -h, 0.0], [h, -h, 0.0], [h, h, 0.0], [-h, h, 0.0]],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..MeshFace::default()
        }
    }

    type Faces = fn() -> Result<Vec<MeshFace>, NoFaces>;

    #[test]
    fn a_box_is_one_outline_of_four_corners() {
        let footprint = Footprint::of_triangles(&rectangle(Vec2::splat(-0.5), Vec2::splat(0.5))).unwrap();
        let ground = &footprint.fine;
        assert_eq!(ground.loops.len(), 1);
        let outline = &ground.points[ground.loops[0].clone()];
        assert_eq!(outline.len(), 4);
        // counter-clockwise: what it covers is on its left
        assert!((area(outline) - 1.0).abs() < 1e-4);
        assert!((covered(ground) - 1.0).abs() < 1e-4);
        assert_eq!((ground.triangles.len(), ground.filled()), (6, 4));
        // simple enough to be drawn small as it is
        assert_eq!(footprint.small(), Some(ground));
        assert_eq!(footprint.span, Vec2::ONE);
    }

    #[test]
    fn an_l_shaped_house_keeps_its_corner() {
        let mut house = rectangle(Vec2::new(-0.5, -0.5), Vec2::new(0.5, 0.0)).to_vec();
        house.extend(rectangle(Vec2::new(-0.5, 0.0), Vec2::new(0.0, 0.5)));
        let footprint = Footprint::of_triangles(&house).unwrap();
        let ground = &footprint.fine;
        assert_eq!(ground.loops.len(), 1);
        assert_eq!(ground.loops[0].len(), 6);
        // two trapezoids, whatever the corners
        assert_eq!(ground.triangles.len(), 12);
        assert!((covered(ground) - 0.75).abs() < 1e-3, "{}", covered(ground));
        assert!(inside(ground, Vec2::new(-0.25, 0.25)));
        assert!(inside(ground, Vec2::new(0.25, -0.25)));
        assert!(!inside(ground, Vec2::new(0.25, 0.25)));
    }

    #[test]
    fn a_fence_around_a_garden_is_not_the_garden() {
        // four walls seen from above, as the lines their faces are
        let (a, b, c, d) = (
            Vec2::new(-0.5, -0.5),
            Vec2::new(0.5, -0.5),
            Vec2::new(0.5, 0.5),
            Vec2::new(-0.5, 0.5),
        );
        let walls = [[a, b, b], [b, c, c], [c, d, d], [d, a, a]];
        let footprint = Footprint::of_triangles(&walls).unwrap();
        let ground = &footprint.fine;
        // an outline and the hole of the garden
        assert_eq!(ground.loops.len(), 2);
        let turns: Vec<bool> = ground.loops.iter().map(|l| area(&ground.points[l.clone()]) > 0.0).collect();
        assert!(turns.contains(&true) && turns.contains(&false));
        assert!(covered(ground) < 0.1, "{}", covered(ground));
        assert!(!inside(ground, Vec2::ZERO));
        assert!(inside(ground, Vec2::new(0.0, -0.497)));
        assert!(inside(ground, Vec2::new(0.497, 0.2)));
    }

    #[test]
    fn a_slanted_wall_is_a_bar_and_two_houses_are_two_outlines() {
        // through the corners of the cells, and anywhere
        for wall in [
            [Vec2::new(-0.5, -0.5), Vec2::new(0.5, 0.5), Vec2::new(0.5, 0.5)],
            [Vec2::new(-0.5, -0.31), Vec2::new(0.5, 0.17), Vec2::new(0.5, 0.17)],
        ] {
            let footprint = Footprint::of_triangles(&[wall]).unwrap();
            let ground = &footprint.fine;
            assert_eq!(ground.loops.len(), 1, "{wall:?}");
            // the steps of the cells are gone: a thin bar of a few corners
            assert!(ground.loops[0].len() <= 8, "{}", ground.loops[0].len());
            let (middle, across) = ((wall[0] + wall[1]) * 0.5, (wall[1] - wall[0]).perp().normalize());
            assert!(inside(ground, middle) && !inside(ground, middle + across * 0.2));
        }

        let mut two = rectangle(Vec2::new(-0.5, -0.5), Vec2::new(-0.1, 0.5)).to_vec();
        two.extend(rectangle(Vec2::new(0.1, -0.5), Vec2::new(0.5, 0.5)));
        let footprint = Footprint::of_triangles(&two).unwrap();
        let ground = &footprint.fine;
        assert_eq!(ground.loops.len(), 2);
        assert!(!inside(ground, Vec2::ZERO));
        assert!((covered(ground) - 0.8).abs() < 0.03, "{}", covered(ground));
    }

    #[test]
    fn an_intricate_outline_is_simpler_where_it_is_drawn_small() {
        // a comb: a bar and nine teeth
        let mut comb = rectangle(Vec2::new(-0.5, -0.5), Vec2::new(0.5, -0.3)).to_vec();
        for tooth in 0..9 {
            let x = -0.5 + tooth as f32 * 0.118;
            comb.extend(rectangle(Vec2::new(x, -0.3), Vec2::new(x + 0.056, 0.5)));
        }
        let footprint = Footprint::of_triangles(&comb).unwrap();
        assert_eq!(footprint.fine.loops.len(), 1);
        assert_eq!(footprint.fine.corners(), 36);
        // nothing with so few corners is still a comb: its box does
        assert_eq!(footprint.small(), None);

        // a house with a porch: eight corners, the same at any size
        let mut house = rectangle(Vec2::new(-0.5, -0.5), Vec2::new(0.5, 0.3)).to_vec();
        house.extend(rectangle(Vec2::new(-0.2, 0.3), Vec2::new(0.2, 0.5)));
        let footprint = Footprint::of_triangles(&house).unwrap();
        assert_eq!(footprint.fine.corners(), 8);
        assert_eq!(footprint.small(), Some(&footprint.fine));
    }

    #[test]
    fn a_mesh_is_seen_along_any_of_its_axes() {
        // an upright slab: thin along x, 1 along y and z
        let face = MeshFace {
            positions: vec![[0.0, -0.5, -0.5], [0.0, 0.5, -0.5], [0.0, 0.5, 0.5], [0.0, -0.5, 0.5]],
            indices: vec![0, 1, 2, 0, 2, 3],
            ..MeshFace::default()
        };
        // along x it is a square, along z nothing a map can draw (no width)
        let along_x = Footprint::of_faces(std::slice::from_ref(&face), 0).unwrap();
        assert!((covered(&along_x.fine) - 1.0).abs() < 1e-4);
        assert_eq!(Footprint::of_faces(&[face], 2), None);
        assert_eq!(Footprint::of_faces(&[], 2), None);
        assert_eq!(kept_axes(0), (1, 2));
        assert_eq!(kept_axes(2), (0, 1));
    }

    #[test]
    fn footprints_are_made_away_from_the_frame_and_once() {
        let mut footprints = Footprints::default();
        let (held, missing) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let now = Instant::now();
        // asked by a map: nothing yet, and noted once
        assert!(footprints.get(held, 2).is_none() && footprints.get(held, 2).is_none());
        assert!(footprints.get(missing, 2).is_none());
        let mut jobs: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
        let mut asked = 0;
        footprints.refresh(
            now,
            |id| {
                asked += 1;
                (*id == held).then_some((FINEST, || Ok(vec![square_face(1.0)])))
            },
            |job| jobs.push(job),
        );
        assert_eq!((asked, jobs.len(), footprints.revision()), (2, 1, 0));
        // still at work: not asked for twice
        assert!(footprints.get(held, 2).is_none());
        footprints.refresh(now, |_| -> Option<(u8, Faces)> { panic!("asked again") }, |_| {});
        jobs.drain(..).for_each(|job| job());
        footprints.refresh(now, |_| -> Option<(u8, Faces)> { None }, |_| {});
        assert_eq!(footprints.revision(), 1);
        assert_eq!(footprints.get(held, 2).unwrap().fine.loops.len(), 1);
        // made from the finest level: settled, the scene is not asked again
        footprints.refresh(now + RETRY * 2, |_| -> Option<(u8, Faces)> { panic!("asked again") }, |_| {});
        // the mesh the scene did not hold is asked for again later only
        let mut again = 0;
        for (after, expected) in [(Duration::from_secs(1), 0), (RETRY * 2, 1)] {
            assert!(footprints.get(missing, 2).is_none());
            footprints.refresh(
                now + after,
                |_| -> Option<(u8, Faces)> {
                    again += 1;
                    None
                },
                |_| {},
            );
            assert_eq!(again, expected);
        }
    }

    #[test]
    fn a_coarse_level_is_bettered_by_a_finer_one_and_an_emptied_one_is_not_believed() {
        let mut footprints = Footprints::default();
        let id = Uuid::from_u128(1);
        let now = Instant::now();
        let round = |footprints: &mut Footprints, at: Instant, lod: u8, side: f32| {
            let _ = footprints.get(id, 2);
            let mut jobs: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
            footprints.refresh(at, |_| Some((lod, move || Ok(vec![square_face(side)]))), |job| jobs.push(job));
            let started = jobs.len();
            jobs.drain(..).for_each(|job| job());
            footprints.refresh(at, |_| -> Option<(u8, Faces)> { None }, |_| {});
            started
        };
        // the lowest level, emptied down to a speck in the middle of the box
        assert_eq!(round(&mut footprints, now, 0, 0.1), 1);
        assert!(footprints.get(id, 2).is_none());
        assert_eq!(footprints.revision(), 0);
        // the same level later: not made again
        assert_eq!(round(&mut footprints, now + RETRY * 2, 0, 0.1), 0);
        // a level that fills the box is believed, and asked to be bettered
        assert_eq!(round(&mut footprints, now + RETRY * 4, 1, 0.9), 1);
        let low = footprints.get(id, 2).unwrap();
        assert_eq!(footprints.revision(), 1);
        // not before a while, and only by a finer level
        assert_eq!(round(&mut footprints, now + RETRY * 4 + Duration::from_secs(1), 3, 1.0), 0);
        assert_eq!(round(&mut footprints, now + RETRY * 6, 1, 0.9), 0);
        assert_eq!(round(&mut footprints, now + RETRY * 8, 3, 1.0), 1);
        let high = footprints.get(id, 2).unwrap();
        assert_eq!(footprints.revision(), 2);
        assert!(!Arc::ptr_eq(&low, &high));
        assert_eq!(round(&mut footprints, now + RETRY * 10, 3, 1.0), 0);
    }

    /// The mesh left the memory, and the disk has lost it or does not answer.
    #[test]
    fn a_level_that_is_gone_is_asked_for_again() {
        let id = Uuid::from_u128(1);
        let square: Faces = || Ok(vec![square_face(1.0)]);
        let round = |footprints: &mut Footprints, at: Instant, lod: u8, faces: Faces| {
            let _ = footprints.get(id, 2);
            let mut jobs: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
            footprints.refresh(at, |_| Some((lod, faces)), |job| jobs.push(job));
            let started = jobs.len();
            jobs.drain(..).for_each(|job| job());
            footprints.refresh(at, |_| -> Option<(u8, Faces)> { None }, |_| {});
            started
        };
        let now = Instant::now();
        // (known from a coarser level before that, or not at all)
        for had in [false, true] {
            let mut footprints = Footprints::default();
            assert!(!had || round(&mut footprints, now, 2, square) == 1);
            let gone = now + RETRY * 2;
            assert_eq!(round(&mut footprints, gone, FINEST, || Err(NoFaces::Gone)), 1);
            assert_eq!(footprints.get(id, 2).is_some(), had);
            assert_eq!(round(&mut footprints, gone + Duration::from_secs(1), FINEST, square), 0);
            // (a coarser one than what is there is of no use)
            assert_eq!(round(&mut footprints, gone + RETRY * 2, 1, square), usize::from(!had));
            assert_eq!(round(&mut footprints, gone + RETRY * 4, FINEST, square), 1);
            assert!(footprints.get(id, 2).is_some());
            assert_eq!(round(&mut footprints, gone + RETRY * 6, FINEST, square), 0);
        }
    }
}
