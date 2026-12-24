//! The cells of the window: every floor of each column, and what stands in
//! the way of a body at its middle.
//!
//! Each triangle is cut by the disc a body takes around the middles of the
//! cells it comes near: the heights of the part left are in that body's way,
//! exactly, whatever the triangle's size or slope. The part right under the
//! middle of a cell, when it is flat enough, is a floor there. A column
//! keeps all its floors, so that a bridge, the way under it and the storey
//! above are three places.

use super::*;
use std::cell::Cell;
use std::sync::atomic::AtomicUsize;

/// Corners of a triangle cut by the eight sides of the disc: one more at
/// most for each.
const MAX_CORNERS: usize = 12;
/// What a body needs around it.
const REACH: f32 = BODY_RADIUS + BODY_MARGIN;
/// Heights closer than this are one.
const TOUCH: f32 = 0.02;
/// A triangle no higher than this is taken with its whole height wherever it
/// is near: floors, and the small ones a mesh is mostly made of.
const LOW: f32 = 0.06;
/// Threads that share the objects at most, and the objects worth one more.
const THREADS: usize = 4;
const PIECES_EACH: usize = 200;
/// The farthest a drop lands from the edge, in cells.
const DROP_CELLS: i32 = 3;

/// The heights of a part of a solid.
type Span = (f32, f32);

#[derive(Default)]
struct Column {
    floors: Vec<f32>,
    solids: Vec<Span>,
}

/// A place to stand: a floor of a column.
pub type Node = u32;

/// Whether a body fits at a place.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Room {
    /// It does not fit, or must not go.
    Closed,
    /// It fits, next to a wall or an edge.
    Tight,
    /// It fits with room to spare.
    Free,
}

pub struct Grid {
    corner: Vec2,
    /// Cells on a side: [`WINDOW_CELLS`], or [`WIDE_CELLS`].
    side: usize,
    /// What a body needs above its feet.
    height: f32,
    columns: Vec<Column>,
    /// The first node of each column, and the end.
    first: Vec<u32>,
    /// The column and the floor of each node.
    places: Vec<(u32, f32)>,
    water: Vec<Option<f32>>,
    /// Up to where the land refuses us.
    refused: Vec<Option<f32>>,
    blocked: Vec<Stop>,
    avatars: Vec<(Vec3, f32)>,
    /// The start is in deep water, or on land that refuses us: neither
    /// closes the way then.
    wet: bool,
    trespassing: bool,
    /// The triangles around the start and the goal, for the sight lines.
    near: Vec<[Vec3; 3]>,
    /// Worked out when a search first comes to a place.
    fits: Vec<Cell<Option<bool>>>,
    free: Vec<Cell<Option<bool>>>,
}

/// Cut a polygon by the half plane `n . p <= d` of the ground plan.
fn cut(poly: &mut [Vec3; MAX_CORNERS], count: &mut usize, n: Vec2, d: f32) {
    let side = |p: Vec3| n.dot(p.truncate()) - d;
    if poly[..*count].iter().all(|p| side(*p) <= 0.0) {
        return;
    }
    let mut out = [Vec3::ZERO; MAX_CORNERS];
    let mut len = 0;
    for i in 0..*count {
        let (a, b) = (poly[i], poly[(i + 1) % *count]);
        let (da, db) = (side(a), side(b));
        if da <= 0.0 && len < MAX_CORNERS {
            out[len] = a;
            len += 1;
        }
        if (da <= 0.0) != (db <= 0.0) && len < MAX_CORNERS {
            out[len] = a + (b - a) * (da / (da - db));
            len += 1;
        }
    }
    *poly = out;
    *count = len;
}

/// The heights of the part of a triangle within `reach` of `middle`, along
/// each of `sides`.
fn part(t: &[Vec3; 3], middle: Vec2, sides: &[Vec2], reach: f32) -> Option<Span> {
    let mut poly = [Vec3::ZERO; MAX_CORNERS];
    poly[..3].copy_from_slice(t);
    let mut count = 3;
    for n in sides {
        cut(&mut poly, &mut count, *n, n.dot(middle) + reach);
        if count == 0 {
            return None;
        }
    }
    Some(
        poly[..count]
            .iter()
            .fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p.z), hi.max(p.z))),
    )
}

const DIAGONAL: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// The disc of a body, as the octagon around it; the first four sides are
/// those of a cell.
const DISC: [Vec2; 8] = [
    Vec2::new(1.0, 0.0),
    Vec2::new(-1.0, 0.0),
    Vec2::new(0.0, 1.0),
    Vec2::new(0.0, -1.0),
    Vec2::new(DIAGONAL, DIAGONAL),
    Vec2::new(-DIAGONAL, -DIAGONAL),
    Vec2::new(DIAGONAL, -DIAGONAL),
    Vec2::new(-DIAGONAL, DIAGONAL),
];
/// From the middle of the octagon to its corners, over its half width.
const DISC_CORNER: f32 = 1.0824;

/// Add the heights `lo`..`hi` to those of a column, joined to what they
/// touch.
fn add_span(spans: &mut Vec<Span>, mut lo: f32, mut hi: f32) {
    let mut i = 0;
    while i < spans.len() {
        if spans[i].0 <= hi + TOUCH && spans[i].1 >= lo - TOUCH {
            lo = lo.min(spans[i].0);
            hi = hi.max(spans[i].1);
            spans.swap_remove(i);
        } else {
            i += 1;
        }
    }
    spans.push((lo, hi));
}

fn add_floor(floors: &mut Vec<f32>, z: f32) {
    match floors.iter_mut().find(|f| (**f - z).abs() < TOUCH) {
        Some(f) => *f = f.max(z),
        None => floors.push(z),
    }
}

/// A side of a triangle on the ground plan.
struct Side {
    from: Vec2,
    along: Vec2,
    far: f32,
    /// Pointing out of the triangle, and where the side is that way.
    out: Vec2,
    at: f32,
}

impl Side {
    fn apart(&self, p: Vec2) -> f32 {
        let l = p - self.from;
        p.distance(self.from + self.along * l.dot(self.along).clamp(0.0, self.far))
    }
}

/// Where a segment meets a triangle, as a part of its length.
fn meets(from: Vec3, to: Vec3, t: &[Vec3; 3]) -> Option<f32> {
    let dir = to - from;
    let (ab, ac) = (t[1] - t[0], t[2] - t[0]);
    let p = dir.cross(ac);
    let det = ab.dot(p);
    if det.abs() < 1e-9 {
        return None;
    }
    let s = from - t[0];
    let u = s.dot(p) / det;
    let q = s.cross(ab);
    let v = dir.dot(q) / det;
    let at = ac.dot(q) / det;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && (0.0..=1.0).contains(&at)).then_some(at)
}

/// How much lower than a step a round body stands that leans on it from the
/// next cell, `near` from its edge.
fn sunk(near: f32) -> f32 {
    BODY_RADIUS - (BODY_RADIUS * BODY_RADIUS - near * near).sqrt()
}

/// Whether a body that fits at some of the middles of four cells (its own,
/// the next along x, along y, and the one across) fits `off` its own middle,
/// in cells. It does between any two or three of them: it is then 18 cm at
/// most from one, and what is 35 cm from both ends of a line that long is
/// 30 cm from all of it.
fn between(fits: [bool; 4], off: Vec2) -> bool {
    const NEAR: f32 = 0.12;
    let [own, along_x, along_y, across] = fits;
    let (x, y) = (off.x, off.y);
    own && match (along_x, along_y, across) {
        (true, true, _) => x + y <= 1.0,
        (true, false, true) => y <= x + NEAR,
        (false, true, true) => x <= y + NEAR,
        (false, false, true) => (x - y).abs() <= NEAR,
        (true, false, false) => y <= NEAR,
        (false, true, false) => x <= NEAR,
        (false, false, false) => x.max(y) <= NEAR,
    }
}

/// The objects still to take, the nearest first: past [`MAX_TRIANGLES`] the
/// far ones are left out.
struct Shares {
    order: Vec<usize>,
    next: AtomicUsize,
}

/// What a thread makes of its share of the objects.
struct Solids {
    corner: Vec2,
    side: usize,
    height: f32,
    columns: Vec<Column>,
    near: Vec<[Vec3; 3]>,
    triangles: usize,
}

impl Solids {
    /// Take pieces one after the other, up to about `most` triangles.
    fn of(snapshot: &Snapshot, shares: &Shares, most: usize, cancel: &AtomicBool) -> Solids {
        let r = &snapshot.request;
        let side = cells(r.wide);
        let mut own = Solids {
            corner: snapshot.corner,
            side,
            height: r.height.clamp(0.5, 4.0) + HEAD_MARGIN,
            columns: std::iter::repeat_with(Column::default).take(side * side).collect(),
            near: Vec::new(),
            triangles: 0,
        };
        let heights = window_heights(r.start, r.goal);
        while let Some(&i) = shares.order.get(shares.next.fetch_add(1, Ordering::Relaxed)) {
            if cancel.load(Ordering::Relaxed) || own.triangles > most {
                break;
            }
            let piece = &snapshot.pieces[i];
            piece.shape.triangles(&mut |t| {
                own.triangles += 1;
                own.triangle(&t.map(|p| piece.model.transform_point3(p)), heights, r);
            });
        }
        own
    }

    fn triangle(&mut self, t: &[Vec3; 3], heights: Span, r: &Request) {
        if !t.iter().all(|p| p.is_finite()) {
            return;
        }
        let lo = t[0].min(t[1]).min(t[2]);
        let hi = t[0].max(t[1]).max(t[2]);
        if hi.z < heights.0 || lo.z > heights.1 {
            return;
        }
        // as far as the way out of a tight start, or the slack of a goal
        let reach = Vec3::new(1.6, 1.6, self.height + STEP_UP);
        if [r.start, r.goal]
            .iter()
            .any(|at| lo.cmple(at + reach).all() && hi.cmpge(at - reach).all())
        {
            self.near.push(*t);
        }
        let side = self.side;
        let range = |lo: f32, hi: f32| {
            let a = ((lo - REACH) / CELL - 0.5).ceil().max(0.0);
            let b = ((hi + REACH) / CELL - 0.5).floor().min(side as f32 - 1.0);
            (a <= b).then_some((a as usize, b as usize))
        };
        let (Some((x0, x1)), Some((y0, y1))) = (
            range(lo.x - self.corner.x, hi.x - self.corner.x),
            range(lo.y - self.corner.y, hi.y - self.corner.y),
        ) else {
            return;
        };
        let n = (t[1] - t[0]).cross(t[2] - t[0]);
        let area = n.length();
        if area < 1e-12 {
            return;
        }
        // (either side up: a mesh's floor may be wound the other way)
        let flat = n.z.abs() / area >= MIN_FLOOR_NORMAL;
        let upright = n.z.abs() / area < 1e-3;
        let low = hi.z - lo.z <= LOW;
        // the sides of the triangle on the ground plan, pointing out
        let turn = if n.z >= 0.0 { 1.0 } else { -1.0 };
        let sides: [Side; 3] = std::array::from_fn(|i| {
            let (a, b) = (t[i].truncate(), t[(i + 1) % 3].truncate());
            let far = a.distance(b);
            let along = (b - a) / far.max(1e-9);
            let out = Vec2::new(along.y, -along.x) * turn;
            Side {
                from: a,
                along,
                far,
                out,
                at: out.dot(a),
            }
        });
        // the slope of its plane, for the cells it covers whole
        let slope = if upright { Vec2::ZERO } else { Vec2::new(-n.x, -n.y) / n.z };
        let corner = self.corner;
        for y in y0..=y1 {
            for x in x0..=x1 {
                let column = &mut self.columns[y * side + x];
                let known = column.solids.iter().any(|s| s.0 <= lo.z && s.1 >= hi.z);
                if known && !flat {
                    continue;
                }
                let c = corner + Vec2::new(x as f32 + 0.5, y as f32 + 0.5) * CELL;
                let out = if upright {
                    f32::MAX
                } else {
                    sides.iter().map(|s| s.out.dot(c) - s.at).fold(f32::MIN, f32::max)
                };
                // how far the middle is from the triangle on the ground plan
                let apart = if out <= 0.0 {
                    0.0
                } else {
                    sides.iter().map(|s| s.apart(c)).fold(f32::MAX, f32::min)
                };
                if apart > REACH * DISC_CORNER {
                    continue;
                }
                let whole = out <= -REACH * DISC_CORNER;
                let height = t[0].z + slope.dot(c - t[0].truncate());
                if !known {
                    let solid = if whole {
                        let rise = REACH * slope.length();
                        Some((height - rise, height + rise))
                    } else if low {
                        (apart <= REACH).then_some((lo.z, hi.z))
                    } else {
                        part(t, c, &DISC, REACH)
                    };
                    let Some((bottom, top)) = solid else { continue };
                    add_span(&mut column.solids, bottom, top);
                }
                if flat && apart < CELL * DIAGONAL {
                    let floor = if whole {
                        Some(height + CELL * 0.5 * (slope.x.abs() + slope.y.abs()))
                    } else {
                        // (not what only touches its side)
                        part(t, c, &DISC[..4], CELL * 0.5 - 0.005).map(|s| s.1)
                    };
                    if let Some(z) = floor {
                        add_floor(&mut column.floors, z);
                    }
                }
            }
        }
    }
}

impl Grid {
    /// None when cancelled.
    pub fn build(snapshot: &Snapshot, cancel: &AtomicBool) -> Option<Grid> {
        let r = &snapshot.request;
        let side = cells(r.wide);
        let count = side * side;
        let mut grid = Grid {
            corner: snapshot.corner,
            side,
            height: r.height.clamp(0.5, 4.0) + HEAD_MARGIN,
            columns: std::iter::repeat_with(Column::default).take(count).collect(),
            first: Vec::with_capacity(count + 1),
            places: Vec::new(),
            water: vec![None; count],
            refused: vec![None; count],
            blocked: r.blocked.clone(),
            avatars: snapshot.avatars.clone(),
            wet: false,
            trespassing: false,
            near: Vec::new(),
            fits: Vec::new(),
            free: Vec::new(),
        };
        // The objects are shared out between a few threads, each with
        // columns of its own: nothing to wait for until they are joined.
        let mut order: Vec<usize> = (0..snapshot.pieces.len()).collect();
        let far = |i: &usize| snapshot.pieces[*i].model.w_axis.truncate().distance_squared(r.start);
        order.sort_unstable_by(|a, b| far(a).total_cmp(&far(b)));
        let left = Shares {
            order,
            next: AtomicUsize::new(0),
        };
        let threads = snapshot.pieces.len().div_ceil(PIECES_EACH).clamp(1, THREADS);
        let most = MAX_TRIANGLES / threads;
        let parts: Vec<Solids> = if threads == 1 {
            vec![Solids::of(snapshot, &left, most, cancel)]
        } else {
            std::thread::scope(|scope| {
                let working: Vec<_> = (1..threads)
                    .filter_map(|_| {
                        std::thread::Builder::new()
                            .name("aurora-path-grid".into())
                            .spawn_scoped(scope, || Solids::of(snapshot, &left, most, cancel))
                            .ok()
                    })
                    .collect();
                let own = Solids::of(snapshot, &left, most, cancel);
                // (a share lost to a panic: no plan, rather than one through
                // the walls it had)
                working
                    .into_iter()
                    .map(|t| t.join().ok())
                    .chain(std::iter::once(Some(own)))
                    .collect::<Option<Vec<Solids>>>()
            })?
        };
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        for part in parts {
            grid.near.extend(part.near);
            for (column, more) in grid.columns.iter_mut().zip(part.columns) {
                for (lo, hi) in more.solids {
                    add_span(&mut column.solids, lo, hi);
                }
                for z in more.floors {
                    add_floor(&mut column.floors, z);
                }
            }
        }
        grid.land(&snapshot.lands);
        grid.settle(r);
        Some(grid)
    }

    fn middle(&self, x: usize, y: usize) -> Vec2 {
        self.corner + Vec2::new(x as f32 + 0.5, y as f32 + 0.5) * CELL
    }

    /// The ground, the water and the land that refuses us, per column.
    fn land(&mut self, lands: &[Land]) {
        for y in 0..self.side {
            for x in 0..self.side {
                let c = self.middle(x, y);
                let i = y * self.side + x;
                let Some((land, (height, slope))) = lands.iter().find_map(|l| Some((l, l.sample(c)?))) else {
                    // (no region there, or not loaded: nowhere to go)
                    self.columns[i].floors.clear();
                    continue;
                };
                self.water[i] = land.water;
                self.refused[i] = land.refused.as_ref().filter(|_| land.refuses(c, 0.0)).map(|r| height + r.height);
                let floors = &mut self.columns[i].floors;
                floors.retain(|f| *f > height + TOUCH);
                if 1.0 / (1.0 + slope.length_squared()).sqrt() >= MIN_FLOOR_NORMAL {
                    floors.push(height);
                }
            }
        }
    }

    /// Number the places, once all is in.
    fn settle(&mut self, r: &Request) {
        for (i, column) in self.columns.iter_mut().enumerate() {
            self.first.push(self.places.len() as u32);
            column.floors.sort_unstable_by(f32::total_cmp);
            for (k, &z) in column.floors.iter().enumerate() {
                // (under a kerb or a rug: the feet are on top of it)
                if column.floors.get(k + 1).is_none_or(|next| next - z > STEP_UP) {
                    self.places.push((i as u32, z));
                }
            }
            column.floors = Vec::new();
        }
        self.first.push(self.places.len() as u32);
        self.fits = vec![Cell::new(None); self.places.len()];
        self.free = vec![Cell::new(None); self.places.len()];
        if let Some((x, y)) = self.cell(r.start.truncate()) {
            let i = y * self.side + x;
            self.wet = self.water[i].is_some_and(|w| w - r.start.z > DEEP_WATER);
            self.trespassing = self.refused[i].is_some_and(|top| r.start.z < top);
        }
    }

    /// How many places there are.
    pub fn len(&self) -> usize {
        self.places.len()
    }

    fn cell(&self, p: Vec2) -> Option<(usize, usize)> {
        let c = ((p - self.corner) / CELL).floor();
        let inside = |v: f32| v >= 0.0 && v < self.side as f32;
        (inside(c.x) && inside(c.y)).then_some((c.x as usize, c.y as usize))
    }

    pub fn contains(&self, p: Vec3) -> bool {
        self.cell(p.truncate()).is_some()
    }

    /// How far a place is from the edge of the window, in cells.
    pub fn edge_distance(&self, node: Node) -> usize {
        let (x, y) = self.xy(node);
        x.min(y).min(self.side - 1 - x).min(self.side - 1 - y)
    }

    fn xy(&self, node: Node) -> (usize, usize) {
        let i = self.places[node as usize].0 as usize;
        (i % self.side, i / self.side)
    }

    fn floor(&self, node: Node) -> f32 {
        self.places[node as usize].1
    }

    pub fn point(&self, node: Node) -> Vec3 {
        let (x, y) = self.xy(node);
        self.middle(x, y).extend(self.floor(node))
    }

    fn nodes_at(&self, column: usize) -> std::ops::Range<Node> {
        self.first[column]..self.first[column + 1]
    }

    fn column(&self, (x, y): (usize, usize), (dx, dy): (i32, i32)) -> Option<usize> {
        let (x, y) = (x as i32 + dx, y as i32 + dy);
        let side = 0..self.side as i32;
        (side.contains(&x) && side.contains(&y)).then(|| y as usize * self.side + x as usize)
    }

    /// The place `d` cells from `at` whose floor is the nearest to `z`, no
    /// more than `up` above nor `down` below.
    fn beside(&self, at: (usize, usize), d: (i32, i32), z: f32, up: f32, down: f32) -> Option<Node> {
        let away = |n: &Node| (self.floor(*n) - z).abs();
        self.nodes_at(self.column(at, d)?)
            .filter(|n| (-down..=up).contains(&(self.floor(*n) - z)))
            .min_by(|a, b| away(a).total_cmp(&away(b)))
    }

    /// The nearest place to stand at `p`, whether the body fits or not.
    pub fn node_at(&self, p: Vec3, tolerance: f32) -> Option<Node> {
        self.beside(self.cell(p.truncate())?, (0, 0), p.z, tolerance, tolerance)
    }

    /// The floor a point is over: what a click on a wall or a lamp means to
    /// someone who walks there. The lowest floor when none is under it (a
    /// height taken from somewhere lower on a slope), else the point itself.
    pub fn ground_of(&self, p: Vec3) -> Vec3 {
        self.cell(p.truncate())
            .and_then(|c| {
                let floors = self.nodes_at(c.1 * self.side + c.0).map(|n| self.floor(n));
                floors
                    .clone()
                    .filter(|z| *z <= p.z + STEP_UP)
                    .max_by(f32::total_cmp)
                    .or_else(|| floors.min_by(f32::total_cmp))
            })
            .map_or(p, |z| p.with_z(z))
    }

    /// The feet of a body at a place: a round body rests on the edge of the
    /// step it leans on, so its feet are a little over the floor.
    fn feet(&self, node: Node) -> f32 {
        let (at, z) = (self.xy(node), self.floor(node));
        AROUND.iter().fold(z, |feet, &(dx, dy)| {
            let sunk = if dx != 0 && dy != 0 {
                sunk(CELL * 0.5 * std::f32::consts::SQRT_2)
            } else {
                sunk(CELL * 0.5)
            };
            self.beside(at, (dx, dy), z, STEP_UP, 0.0)
                .map_or(feet, |n| feet.max(self.floor(n) - sunk))
        })
    }

    /// Whether a body fits at a place, and may go there.
    pub fn fits(&self, node: Node) -> bool {
        let kept = &self.fits[node as usize];
        if let Some(known) = kept.get() {
            return known;
        }
        let i = self.places[node as usize].0 as usize;
        let z = self.floor(node);
        let fits = (self.wet || self.water[i].is_none_or(|w| w - z <= DEEP_WATER))
            && (self.trespassing || self.refused[i].is_none_or(|top| z >= top))
            && !self.stopped_us(self.point(node))
            && {
                let feet = self.feet(node);
                !self.obstructed(i, feet + STEP_UP, feet + self.height)
            };
        kept.set(Some(fits));
        fits
    }

    /// Whether something solid is in the way of a body at the middle of a
    /// column, between two heights.
    fn obstructed(&self, column: usize, from: f32, to: f32) -> bool {
        self.columns[column].solids.iter().any(|(lo, hi)| *hi > from + 0.01 && *lo < to)
    }

    fn stopped_us(&self, p: Vec3) -> bool {
        self.crosses_blocked(p, p)
    }

    /// Whether a spot that stopped us is on the way from `a` to `b`.
    pub fn crosses_blocked(&self, a: Vec3, b: Vec3) -> bool {
        self.blocked.iter().any(|s| s.apart(a, b).is_some_and(|d| d < BLOCKED_RADIUS))
    }

    pub fn room(&self, node: Node) -> Room {
        if !self.fits(node) {
            return Room::Closed;
        }
        let kept = &self.free[node as usize];
        let free = kept.get().unwrap_or_else(|| {
            let (at, z) = (self.xy(node), self.floor(node));
            AROUND
                .iter()
                .all(|d| self.beside(at, *d, z, STEP_UP, STEP_UP).is_some_and(|n| self.fits(n)))
        });
        kept.set(Some(free));
        if free { Room::Free } else { Room::Tight }
    }

    /// Whether another avatar stands about there: walked round when there is
    /// room, and never a wall (it moves, and is pushed past).
    pub fn occupied(&self, p: Vec3) -> bool {
        self.avatars.iter().any(|(feet, height)| {
            feet.truncate().distance(p.truncate()) < 2.0 * BODY_RADIUS + BODY_MARGIN && feet.z < p.z + self.height && p.z < feet.z + height
        })
    }

    /// The places one walks to from `node`, and how far they are.
    pub fn next(&self, node: Node, each: &mut dyn FnMut(Node, f32)) {
        let (at, z) = (self.xy(node), self.floor(node));
        for &(dx, dy) in &AROUND {
            let flat = if dx != 0 && dy != 0 {
                CELL * std::f32::consts::SQRT_2
            } else {
                CELL
            };
            if let Some(n) = self.beside(at, (dx, dy), z, STEP_UP, STEP_UP) {
                if self.fits(n) {
                    each(n, flat.hypot(self.floor(n) - z));
                }
                continue;
            }
            // an edge: down to the first floor clear of it, with nothing in
            // the way of the body over the gap
            for k in 1..=DROP_CELLS {
                let d = (dx * k, dy * k);
                let Some(column) = self.column(at, d) else { break };
                if self.obstructed(column, z + STEP_UP, z + self.height) {
                    break;
                }
                let Some(n) = self.beside(at, d, z, STEP_UP, MAX_DROP) else {
                    continue;
                };
                let low = self.floor(n);
                if low >= z - STEP_UP {
                    break; // (the other side of a gap: no jumping)
                }
                if self.fits(n) && !self.obstructed(column, low + STEP_UP, z + self.height) {
                    // (taken when it saves more than a short detour)
                    each(n, flat * k as f32 + 2.0 + 2.0 * (z - low));
                    break;
                }
            }
        }
    }

    /// Whether nothing solid is between two places a step or two apart,
    /// except within `spare` of `b` (a goal on a wall). Around the start and
    /// the goal only.
    pub fn sees(&self, a: Vec3, b: Vec3, spare: f32) -> bool {
        let far = a.distance(b);
        [STEP_UP + 0.05, self.height * 0.5, self.height - 0.1].iter().all(|h| {
            let (a, b) = (a + Vec3::Z * *h, b + Vec3::Z * *h);
            self.near.iter().all(|t| meets(a, b, t).is_none_or(|at| (1.0 - at) * far <= spare))
        })
    }

    /// The straight line from `a` to `b` on the ground plan, from the floor
    /// at `a`: the height it ends at, or how far it goes before something is
    /// in the way. Every 10 cm, a body must fit at the middles of the cells
    /// around ([`between`]). `spacious`: away from the walls too.
    pub fn line(&self, a: Vec3, b: Vec2, spacious: bool) -> Result<f32, f32> {
        let way = b - a.truncate();
        let far = way.length();
        let steps = (far / 0.1).ceil().max(1.0) as usize;
        let mut z = a.z;
        for i in 0..=steps {
            let done = i as f32 / steps as f32;
            let p = a.truncate() + way * done;
            let stopped = Err(far * done);
            let Some(at) = self.cell(p) else { return stopped };
            let Some(here) = self.beside(at, (0, 0), z, STEP_UP, STEP_UP) else {
                return stopped;
            };
            z = self.floor(here);
            if self.stopped_us(p.extend(z)) {
                return stopped;
            }
            // from the middle of its cell toward those around, 0 to 0.5
            let off = (p - self.corner) / CELL - Vec2::new(at.0 as f32 + 0.5, at.1 as f32 + 0.5);
            let (dx, dy) = (if off.x < 0.0 { -1 } else { 1 }, if off.y < 0.0 { -1 } else { 1 });
            let fits = [(0, 0), (dx, 0), (0, dy), (dx, dy)].map(|d| {
                self.beside(at, d, z, STEP_UP, STEP_UP)
                    .is_some_and(|n| if spacious { self.room(n) == Room::Free } else { self.fits(n) })
            });
            if !between(fits, off.abs()) {
                return stopped;
            }
        }
        Ok(z)
    }

    /// The places to stand beside something as high as a table with `p` on
    /// top of it.
    pub fn at_foot_of(&self, p: Vec3, reach: f32) -> Vec<Node> {
        let Some(at) = self.cell(p.truncate()) else {
            return Vec::new();
        };
        let cells = (reach / CELL).ceil() as i32;
        (-cells..=cells)
            .flat_map(|dy| (-cells..=cells).map(move |dx| (dx, dy)))
            .filter_map(|d| self.column(at, d))
            .flat_map(|column| self.nodes_at(column))
            .filter(|n| {
                let q = self.point(*n);
                // (from a step up: a crate lower than a floor apart is not
                // stepped on either)
                q.truncate().distance(p.truncate()) <= reach && (STEP_UP..=TABLE).contains(&(p.z - q.z)) && self.fits(*n)
            })
            .collect()
    }

    /// The places where a body fits within `reach` of `p`, on its floor and
    /// in its sight.
    pub fn around(&self, p: Vec3, reach: f32, spare: f32) -> Vec<Node> {
        let Some(at) = self.cell(p.truncate()) else {
            return Vec::new();
        };
        let cells = (reach / CELL).ceil() as i32;
        (-cells..=cells)
            .flat_map(|dy| (-cells..=cells).map(move |dx| (dx, dy)))
            .filter_map(|d| self.column(at, d))
            .flat_map(|column| self.nodes_at(column))
            .filter(|n| {
                let q = self.point(*n);
                q.truncate().distance(p.truncate()) <= reach && (q.z - p.z).abs() <= SAME_FLOOR && self.fits(*n) && self.sees(q, p, spare)
            })
            .collect()
    }
}

const AROUND: [(i32, i32); 8] = [(1, 0), (-1, 0), (0, 1), (0, -1), (1, 1), (-1, -1), (1, -1), (-1, 1)];
