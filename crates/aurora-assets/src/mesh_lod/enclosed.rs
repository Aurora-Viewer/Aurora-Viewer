//! Triangles no eye outside a mesh can see: those shut inside its closed
//! shells.
//!
//! Creators often leave inside an object what the camera never shows: the
//! hidden end of a leg sunk in a table top, the face of a part pressed on
//! another, the inner walls of a box modelled inside another. Drawn far
//! away they cost as much as the visible surface (`lod_bench --model`:
//! 11 % of a dining table, 23 % of a cabinet).
//!
//! A closed shell is a part of the mesh whose edges all pair up, each one
//! walked once each way: it bounds a volume. A point inside the shells (its
//! winding number about them at least one) is hidden from every eye
//! outside them: going from the eye to the point, the winding number rises
//! from nought, so the line enters a shell through a triangle that faces
//! the eye, and that triangle covers the point, whatever the faces cull.
//! [`enclosed`] marks the triangles with such points just in front of them
//! and just behind them, all over: the point a little way from its middle
//! is inside, each way, and no triangle of a shell stands in the thin slab
//! between the triangle and that point's height, so that nothing parts the
//! space over the triangle from it.
//!
//! It holds only for shells nothing shows through, and for an eye outside
//! them. The caller says which faces of the mesh are **opaque** as the
//! object draws them ([`ALL`], or a bit a face): only their triangles make
//! shells, and only their triangles are ever found enclosed. A blended or
//! masked face, or one left out, lets the eye through: it encloses nothing,
//! and it keeps all its triangles, even behind a shell of the others. The
//! viewer picks in the geometry it draws, and reaches on purpose the faces
//! an object does not show (the invisible buttons of what an avatar wears,
//! scene/picking.rs): those must stay whole, where a triangle of an opaque
//! face behind opaque faces is never the nearest thing under the pointer.
//! The viewer draws such a version only when the camera stands outside the
//! object's bounding sphere.
//!
//! A rigged mesh bends, and what a shell encloses in the bind pose can come
//! out of it in another. Not where the shell and what it encloses are bound
//! alike: vertices with the same joints and the same weights are moved by
//! one matrix (the blend of their joints'), and an affine map keeps inside
//! what is inside. So the triangles of a rigged mesh are sorted by the
//! binding their three corners share (those whose corners differ belong to
//! none), and each set is searched alone, against its own closed shells: a
//! rivet bound to one bone inside a buckle bound to it too, never a body
//! under a coat.
//!
//! Points are welded within the step of the faces' 16-bit grids first: two
//! faces of one shell (two materials) store their common edge on two grids.
//! Aurora's own: the reference viewers draw every triangle they get.

use crate::MeshFace;

type V3 = [f64; 3];

/// Triangles of a leaf of the box tree.
const LEAF: usize = 4;
/// Directions the winding number is counted along: a point is inside only
/// when the three agree. Spread and skewed, so that a regular mesh's edges
/// do not line up with them.
const RAYS: [V3; 3] = [
    [0.573_576_4, 0.454_973_5, 0.681_265_9],
    [-0.381_966, 0.856_712_6, -0.346_573_6],
    [0.204_123_9, -0.523_471_2, -0.827_191_4],
];
/// How close to an edge of a triangle a ray may cross it, in barycentric
/// terms, before the count is not trusted: the point then counts as
/// outside.
const GRAZE: f64 = 1e-7;
/// Grid steps within which two points are one.
const WELD_STEPS: f32 = 1.5;
/// Triangles past which the search is not made (a hostile mesh).
const MAX_TRIANGLES: usize = 2_000_000;
/// Triangles tested (crossed by a ray, or checked for a touch) per
/// triangle of the mesh, and in all, past which the search gives up and
/// finds none: a mesh whose triangles all overlap one another would
/// otherwise cost the square of their number. A cabinet takes 256 a
/// triangle, a dining table 59 (`lod_bench --model`); the whole budget is
/// about 1.5 s on one thread.
const WORK_PER_TRIANGLE: u64 = 1_000;
const MAX_WORK: u64 = 30_000_000;

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn find(parent: &mut [u32], mut x: u32) -> u32 {
    while parent[x as usize] != x {
        parent[x as usize] = parent[parent[x as usize] as usize];
        x = parent[x as usize];
    }
    x
}

#[derive(Clone, Copy)]
struct Bounds {
    lo: V3,
    hi: V3,
}

impl Bounds {
    const EMPTY: Self = Self {
        lo: [f64::INFINITY; 3],
        hi: [f64::NEG_INFINITY; 3],
    };

    fn add(&mut self, p: V3) {
        for k in 0..3 {
            self.lo[k] = self.lo[k].min(p[k]);
            self.hi[k] = self.hi[k].max(p[k]);
        }
    }

    fn merge(&mut self, o: &Self) {
        self.add(o.lo);
        self.add(o.hi);
    }

    fn overlaps(&self, o: &Self, margin: f64) -> bool {
        (0..3).all(|k| self.lo[k] <= o.hi[k] + margin && o.lo[k] <= self.hi[k] + margin)
    }

    fn contains(&self, o: &Self) -> bool {
        (0..3).all(|k| self.lo[k] <= o.lo[k] && o.hi[k] <= self.hi[k])
    }

    /// Whether a ray from `from` along `dir` (with `inv` its inverse) meets
    /// the box.
    fn hit_by(&self, from: V3, inv: V3) -> bool {
        let (mut near, mut far) = (0f64, f64::INFINITY);
        for k in 0..3 {
            let (a, b) = ((self.lo[k] - from[k]) * inv[k], (self.hi[k] - from[k]) * inv[k]);
            near = near.max(a.min(b));
            far = far.min(a.max(b));
        }
        near <= far
    }
}

/// A tree of boxes over some triangles.
struct Tree {
    /// (bounds, first, count): a leaf when count > 0, else its children
    /// follow at `first` and `first + 1`.
    nodes: Vec<(Bounds, u32, u32)>,
    order: Vec<u32>,
}

impl Tree {
    fn new(tris: Vec<u32>, boxes: &[Bounds]) -> Self {
        let mut tree = Self {
            nodes: Vec::with_capacity(tris.len() / LEAF * 2 + 1),
            order: tris,
        };
        let n = tree.order.len();
        tree.nodes.push((Bounds::EMPTY, 0, 0));
        tree.split(0, 0, n, boxes);
        tree
    }

    fn split(&mut self, node: usize, start: usize, end: usize, boxes: &[Bounds]) {
        let mut b = Bounds::EMPTY;
        let mut centres = Bounds::EMPTY;
        for &t in &self.order[start..end] {
            let tb = &boxes[t as usize];
            b.merge(tb);
            centres.add(std::array::from_fn(|k| (tb.lo[k] + tb.hi[k]) * 0.5));
        }
        if end - start <= LEAF {
            self.nodes[node] = (b, start as u32, (end - start) as u32);
            return;
        }
        let axis = (0..3)
            .max_by(|&a, &c| (centres.hi[a] - centres.lo[a]).total_cmp(&(centres.hi[c] - centres.lo[c])))
            .unwrap_or(0);
        let mid = (start + end) / 2;
        let centre = |t: &u32| boxes[*t as usize].lo[axis] + boxes[*t as usize].hi[axis];
        self.order[start..end].select_nth_unstable_by(mid - start, |a, c| centre(a).total_cmp(&centre(c)));
        let first = self.nodes.len();
        self.nodes.push((Bounds::EMPTY, 0, 0));
        self.nodes.push((Bounds::EMPTY, 0, 0));
        self.nodes[node] = (b, first as u32, 0);
        self.split(first, start, mid, boxes);
        self.split(first + 1, mid, end, boxes);
    }

    fn bounds(&self) -> Bounds {
        self.nodes[0].0
    }

    /// Calls `f` with each triangle whose box may meet `b`; stops when it
    /// returns true, and returns true then.
    fn any_near(&self, b: &Bounds, margin: f64, mut f: impl FnMut(u32) -> bool) -> bool {
        let mut stack = vec![0usize];
        while let Some(i) = stack.pop() {
            let (nb, first, count) = self.nodes[i];
            if !nb.overlaps(b, margin) {
                continue;
            }
            if count > 0 {
                let s = first as usize;
                if self.order[s..s + count as usize].iter().any(|&t| f(t)) {
                    return true;
                }
            } else {
                stack.push(first as usize);
                stack.push(first as usize + 1);
            }
        }
        false
    }

    /// The triangles a ray may cross.
    fn along(&self, from: V3, dir: V3, mut f: impl FnMut(u32)) {
        let inv = dir.map(|d| 1.0 / d);
        let mut stack = vec![0usize];
        while let Some(i) = stack.pop() {
            let (nb, first, count) = self.nodes[i];
            if !nb.hit_by(from, inv) {
                continue;
            }
            if count > 0 {
                let s = first as usize;
                for &t in &self.order[s..s + count as usize] {
                    f(t);
                }
            } else {
                stack.push(first as usize);
                stack.push(first as usize + 1);
            }
        }
    }
}

/// The triangles of no set: unusable, or bound to their joints by corners
/// that differ.
const NO_SET: u32 = u32::MAX;

/// Every face of the mesh is opaque (`opaque` of [`enclosed`]; any other
/// value: bit `i` for face `i`, and a face past the 32nd is not).
pub const ALL: u32 = u32::MAX;

struct Mesh {
    points: Vec<V3>,
    tris: Vec<[u32; 3]>,
    /// The set each triangle is searched in (`NO_SET`: none): those of one
    /// set move as one solid, whatever the pose.
    sets: Vec<u32>,
    /// Whether each triangle may be part of a shell: one of an opaque face.
    shell: Vec<bool>,
    boxes: Vec<Bounds>,
    /// Points closer than this are one, and triangles closer than this touch.
    eps: f64,
}

impl Mesh {
    fn corners(&self, t: u32) -> [V3; 3] {
        self.tris[t as usize].map(|i| self.points[i as usize])
    }

    /// The winding number of `p` about the triangles of `shell`, counted
    /// along `dir`: `None` when the ray grazes an edge or runs along a
    /// triangle.
    fn winding(&self, shell: &Tree, p: V3, dir: V3, work: &mut u64) -> Option<i32> {
        let mut sum = 0i32;
        let mut sure = true;
        shell.along(p, dir, |t| {
            *work += 1;
            if !sure {
                return;
            }
            let [a, b, c] = self.corners(t);
            let (ab, ac) = (sub(b, a), sub(c, a));
            let n = cross(ab, ac);
            let det = -dot(dir, n);
            let scale = dot(n, n).sqrt();
            if scale == 0.0 {
                return;
            }
            if det.abs() <= 1e-12 * scale {
                // along the plane: trusted only away from it
                if (dot(sub(p, a), n) / scale).abs() <= self.eps {
                    sure = false;
                }
                return;
            }
            // Möller and Trumbore
            let ap = sub(p, a);
            let t_hit = dot(ap, n) / det;
            let e = cross(dir, ap);
            let v = -dot(ac, e) / det;
            let w = dot(ab, e) / det;
            let u = 1.0 - v - w;
            let inside = u >= -GRAZE && v >= -GRAZE && w >= -GRAZE;
            if !inside || t_hit < -self.eps {
                return;
            }
            if u <= GRAZE || v <= GRAZE || w <= GRAZE || t_hit <= self.eps {
                sure = false;
                return;
            }
            // leaving through a face that points along the ray: +1
            sum += if det < 0.0 { 1 } else { -1 };
        });
        sure.then_some(sum)
    }

    /// Whether `p` lies inside `shell`: winding at least one along every
    /// direction.
    fn inside(&self, shell: &Tree, p: V3, work: &mut u64) -> bool {
        RAYS.iter().all(|&d| self.winding(shell, p, d, work).is_some_and(|w| w >= 1))
    }

    /// Whether triangle `s` passes over the flat triangle `under` at a
    /// height of `low` to `high` above it, within `margin` sideways: some
    /// of it stands in the slab over `under`. `frame`: a point of the plane
    /// of `under`, its two axes (which `under` is given along) and the way
    /// up.
    fn over(&self, s: u32, frame: &[V3; 4], under: &[[f64; 2]; 3], (low, high): (f64, f64), margin: f64) -> bool {
        let [origin, u, v, up] = *frame;
        // (height, then the place along the plane)
        let mut part: Vec<[f64; 3]> = self
            .corners(s)
            .iter()
            .map(|&p| {
                let d = sub(p, origin);
                [dot(d, up), dot(d, u), dot(d, v)]
            })
            .collect();
        // what of it lies between the two heights
        for (bound, sign) in [(low, 1.0), (high, -1.0)] {
            let mut kept = Vec::with_capacity(part.len() + 1);
            for (k, &a) in part.iter().enumerate() {
                let b = part[(k + 1) % part.len()];
                let (da, db) = ((a[0] - bound) * sign, (b[0] - bound) * sign);
                if da >= 0.0 {
                    kept.push(a);
                }
                if (da >= 0.0) != (db >= 0.0) {
                    let f = da / (da - db);
                    kept.push(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * f));
                }
            }
            part = kept;
            if part.is_empty() {
                return false;
            }
        }
        // Apart when a line parts them by more than `margin`: along or across
        // an edge of either (both: one of them may be flat, a wall seen
        // from above or a needle).
        let spans = |axis: [f64; 2]| {
            let reach = |points: &mut dyn Iterator<Item = [f64; 2]>| {
                points.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                    let d = p[0] * axis[0] + p[1] * axis[1];
                    (lo.min(d), hi.max(d))
                })
            };
            let (a, b) = (reach(&mut part.iter().map(|p| [p[1], p[2]])), reach(&mut under.iter().copied()));
            a.0 > b.1 + margin || b.0 > a.1 + margin
        };
        let edges = (0..part.len())
            .map(|k| (part[k], part[(k + 1) % part.len()]))
            .map(|(a, b)| [b[1] - a[1], b[2] - a[2]])
            .chain((0..3).map(|k| [under[(k + 1) % 3][0] - under[k][0], under[(k + 1) % 3][1] - under[k][1]]));
        for e in edges {
            let len = (e[0] * e[0] + e[1] * e[1]).sqrt();
            if len > 0.0 && (spans([e[0] / len, e[1] / len]) || spans([-e[1] / len, e[0] / len])) {
                return false;
            }
        }
        true
    }
}

/// For each face, which of its triangles lie inside a closed shell made of
/// the `opaque` faces of the mesh (see the module documentation). None of
/// them when the mesh has too many triangles or unusable positions.
pub fn enclosed(faces: &[MeshFace], opaque: u32) -> Vec<Vec<bool>> {
    let mut out: Vec<Vec<bool>> = faces.iter().map(|f| vec![false; f.indices.len() / 3]).collect();
    let total: usize = out.iter().map(Vec::len).sum();
    if !(2..=MAX_TRIANGLES).contains(&total) {
        return out;
    }
    let Some(mesh) = welded(faces, opaque) else { return out };
    let hidden = hidden_triangles(&mesh);
    let mut i = 0;
    for list in &mut out {
        for slot in list.iter_mut() {
            *slot = hidden[i];
            i += 1;
        }
    }
    out
}

/// For each face, the numbers of its enclosed triangles, in order: the
/// compact form of [`enclosed`], kept by the viewer for the versions that
/// leave them out.
pub fn enclosed_triangles(faces: &[MeshFace], opaque: u32) -> Vec<Vec<u32>> {
    enclosed(faces, opaque)
        .iter()
        .map(|marks| (0..marks.len() as u32).filter(|&t| marks[t as usize]).collect())
        .collect()
}

/// The faces without the triangles `lists` names (as
/// [`enclosed_triangles`] gives them); `None` when it names none.
/// Vertices stay as they are: the simplifier drops those no triangle uses.
pub fn leave_out(faces: &[MeshFace], lists: &[Vec<u32>]) -> Option<Vec<MeshFace>> {
    if lists.iter().all(Vec::is_empty) {
        return None;
    }
    Some(
        faces
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let list = lists.get(i).map_or(&[][..], Vec::as_slice);
                let mut face = f.clone();
                face.indices = f
                    .indices
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .enumerate()
                    .filter(|(t, _)| list.binary_search(&(*t as u32)).is_err())
                    .flat_map(|(_, t)| *t)
                    .collect();
                face
            })
            .collect(),
    )
}

/// The faces without their enclosed triangles; `None` when none is.
pub fn without_enclosed(faces: &[MeshFace], opaque: u32) -> Option<Vec<MeshFace>> {
    leave_out(faces, &enclosed_triangles(faces, opaque))
}

/// The triangles of all faces, on points welded within the faces' grids.
fn welded(faces: &[MeshFace], opaque: u32) -> Option<Mesh> {
    let scale = faces.iter().find_map(|f| f.normalized_scale).unwrap_or([1.0; 3]);
    let mut raw: Vec<V3> = Vec::new();
    let mut tris: Vec<[u32; 3]> = Vec::new();
    let mut sets: Vec<u32> = Vec::new();
    let mut shell: Vec<bool> = Vec::new();
    // the binding of a vertex: its joints and weights, the heaviest first
    // and the unused ones alike; a face without weights is one binding
    type Binding = [(u8, u32); 4];
    let mut bindings: std::collections::HashMap<Option<Binding>, u32> = std::collections::HashMap::new();
    let mut step = 0f32;
    for (face, f) in faces.iter().enumerate() {
        let base = raw.len() as u32;
        let solid = opaque == ALL || (face < 32 && opaque & (1 << face) != 0);
        let rigged = f.joints.len() == f.positions.len() && f.weights.len() == f.positions.len();
        let bound: Vec<u32> = (0..f.positions.len())
            .map(|v| {
                let key = rigged.then(|| {
                    let mut b: Binding = std::array::from_fn(|k| {
                        let w = f.weights[v][k];
                        if w > 0.0 { (f.joints[v][k], w.to_bits()) } else { (0, 0) }
                    });
                    b.sort_unstable_by(|a, c| c.1.cmp(&a.1).then(c.0.cmp(&a.0)));
                    b
                });
                let next = bindings.len() as u32;
                *bindings.entry(key).or_insert(next)
            })
            .collect();
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for p in &f.positions {
            let q: [f32; 3] = std::array::from_fn(|k| p[k] * scale[k]);
            if q.iter().any(|v| !v.is_finite()) {
                return None;
            }
            for k in 0..3 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
            raw.push(q.map(f64::from));
        }
        if !f.positions.is_empty() {
            let extent = (0..3).map(|k| hi[k] - lo[k]).fold(0f32, f32::max);
            step = step.max(extent * (WELD_STEPS / 65535.0));
        }
        for t in f.indices.as_chunks::<3>().0 {
            shell.push(solid);
            if t.iter().any(|&i| usize::from(i) >= f.positions.len()) {
                // a triangle of the face counts, even unusable: keep the
                // numbering of the face's triangles
                tris.push([u32::MAX; 3]);
                sets.push(NO_SET);
                continue;
            }
            let [a, b, c] = t.map(|i| bound[usize::from(i)]);
            sets.push(if a == b && b == c { a } else { NO_SET });
            tris.push(t.map(|i| base + u32::from(i)));
        }
    }
    if raw.is_empty() {
        return None;
    }
    let eps = f64::from(step.max(f32::EPSILON));
    // points within `eps` along every axis are one: a grid of cells `eps`
    // wide, each point compared with the points of the neighbouring cells
    let cell = |v: f64| (v / eps).floor() as i64;
    let mut cells: std::collections::HashMap<[i64; 3], Vec<u32>> = std::collections::HashMap::new();
    for (i, p) in raw.iter().enumerate() {
        cells.entry(p.map(cell)).or_default().push(i as u32);
    }
    let mut parent: Vec<u32> = (0..raw.len() as u32).collect();
    for (i, p) in raw.iter().enumerate() {
        let c = p.map(cell);
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let Some(list) = cells.get(&[c[0] + dx, c[1] + dy, c[2] + dz]) else {
                        continue;
                    };
                    for &o in list {
                        if (o as usize) <= i {
                            continue;
                        }
                        let q = raw[o as usize];
                        if (0..3).all(|k| (p[k] - q[k]).abs() <= eps) {
                            let (a, b) = (find(&mut parent, i as u32), find(&mut parent, o));
                            if a != b {
                                parent[a.max(b) as usize] = a.min(b);
                            }
                        }
                    }
                }
            }
        }
    }
    let roots: Vec<u32> = (0..raw.len() as u32).map(|i| find(&mut parent, i)).collect();
    let tris: Vec<[u32; 3]> = tris
        .into_iter()
        .map(|t| if t[0] == u32::MAX { t } else { t.map(|i| roots[i as usize]) })
        .collect();
    let boxes = tris
        .iter()
        .map(|t| {
            let mut b = Bounds::EMPTY;
            if t[0] != u32::MAX {
                for &i in t {
                    b.add(raw[i as usize]);
                }
            }
            b
        })
        .collect();
    Some(Mesh {
        points: raw,
        tris,
        sets,
        shell,
        boxes,
        eps,
    })
}

fn hidden_triangles(mesh: &Mesh) -> Vec<bool> {
    let n = mesh.tris.len();
    let usable = |t: &[u32; 3]| t[0] != u32::MAX && t[0] != t[1] && t[1] != t[2] && t[2] != t[0];
    // The triangles of each set that can hold a shell and something in it,
    // in an order of their own (not the hash's: the budget is one for all).
    let mut by_set: std::collections::HashMap<u32, Vec<u32>> = std::collections::HashMap::new();
    for t in 0..n as u32 {
        let set = mesh.sets[t as usize];
        if set != NO_SET && usable(&mesh.tris[t as usize]) {
            by_set.entry(set).or_default().push(t);
        }
    }
    let mut lists: Vec<Vec<u32>> = by_set.into_values().filter(|list| list.len() > 4).collect();
    lists.sort_unstable_by(|a, b| b.len().cmp(&a.len()).then(a[0].cmp(&b[0])));
    // (one thread: the viewer runs it as a job of its pool, beside the
    // others, and a parallel loop there would run other jobs while it
    // waits, see `Jobs::spawn_many`)
    let budget = (WORK_PER_TRIANGLE * n as u64).min(MAX_WORK);
    let mut work = 0u64;
    let mut hidden = vec![false; n];
    let mut parent: Vec<u32> = (0..mesh.points.len() as u32).collect();
    for list in &lists {
        hidden_in_set(mesh, list, &mut parent, &mut hidden, &mut work, budget);
        if work > budget {
            return vec![false; n];
        }
    }
    hidden
}

/// Marks in `hidden` the triangles of `list` (one set) enclosed in the
/// closed shells its triangles of opaque faces make. `parent` is scratch,
/// one entry a point. Stops once `work` passes `budget`.
fn hidden_in_set(mesh: &Mesh, list: &[u32], parent: &mut [u32], hidden: &mut [bool], work: &mut u64, budget: u64) {
    // What may enclose: the triangles nothing shows through.
    let shell: Vec<u32> = list.iter().copied().filter(|&t| mesh.shell[t as usize]).collect();
    if shell.len() < 4 {
        return;
    }
    // Parts: triangles joined by a common point.
    for &t in &shell {
        for &i in &mesh.tris[t as usize] {
            parent[i as usize] = i;
        }
    }
    for &t in &shell {
        let t = &mesh.tris[t as usize];
        let a = find(parent, t[0]);
        for &i in &t[1..] {
            let b = find(parent, i);
            if a != b {
                parent[a.max(b) as usize] = a.min(b);
            }
        }
    }
    // Closed parts: every edge walked as often one way as the other.
    let mut edges: std::collections::HashMap<(u32, u32), i32> = std::collections::HashMap::new();
    for &t in &shell {
        let t = &mesh.tris[t as usize];
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            *edges.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
        }
    }
    let mut open = std::collections::HashSet::new();
    for (&(a, _), &count) in &edges {
        if count != 0 {
            open.insert(find(parent, a));
        }
    }
    let solid: Vec<u32> = shell
        .into_iter()
        .filter(|&t| !open.contains(&find(parent, mesh.tris[t as usize][0])))
        .collect();
    if solid.len() < 4 {
        return;
    }
    let solids = Tree::new(solid, &mesh.boxes);
    let bounds = solids.bounds();

    // A triangle is hidden when the space just in front of it and just
    // behind it both lie inside the solids. The slab a step thick over it
    // holds no triangle of a solid, on either side, from its plane up
    // (what lies in the plane parts nothing): over the whole of it and
    // `eps` around for every one but its neighbours, which meet it on an
    // edge or a corner and rise from there; over its inset (the edges
    // moved in by two steps, its middle when it is narrower) for those,
    // within less than the middle stands from the edges. Then no surface
    // parts the space over it from the point over its middle, and that
    // point is inside. However thin the gap a surface leaves counts: a
    // neighbour folded back over a needle, the roof of a groove.
    let step = mesh.eps * 4.0;
    for &t in list {
        if *work > budget {
            return;
        }
        let corners = mesh.tris[t as usize];
        // (a face the eye goes through keeps its triangles: module doc)
        if !mesh.shell[t as usize] || !bounds.contains(&mesh.boxes[t as usize]) {
            continue;
        }
        let c = mesh.corners(t);
        let normal = cross(sub(c[1], c[0]), sub(c[2], c[0]));
        let len = dot(normal, normal).sqrt();
        if len == 0.0 {
            continue;
        }
        let normal = normal.map(|v| v / len);
        // the incentre, and how far the edges stand from it
        let sides: [f64; 3] = std::array::from_fn(|k| {
            let e = sub(c[(k + 2) % 3], c[(k + 1) % 3]);
            dot(e, e).sqrt()
        });
        let perimeter = sides.iter().sum::<f64>();
        let incentre: V3 = std::array::from_fn(|k| (0..3).map(|i| c[i][k] * sides[i]).sum::<f64>() / perimeter);
        let inradius = len / perimeter;
        let inset = ((inradius - step * 2.0) / inradius).max(0.0);
        let lift = |side: f64| normal.map(|v| v * step * side);
        // the middles first: most triangles are seen, and a ray tells it
        // sooner than the touches
        if ![1.0, -1.0].into_iter().all(|side| {
            let l = lift(side);
            mesh.inside(&solids, std::array::from_fn(|k| incentre[k] + l[k]), work)
        }) {
            continue;
        }
        let neighbour = |s: u32| mesh.tris[s as usize].iter().any(|p| corners.contains(p));
        let along = sub(c[1], c[0]).map(|v| v / sides[2]);
        let across = cross(normal, along);
        let flat = |p: V3| {
            let d = sub(p, c[0]);
            [dot(d, along), dot(d, across)]
        };
        let whole = c.map(flat);
        let inner = c.map(|p| flat(std::array::from_fn(|k| incentre[k] + (p[k] - incentre[k]) * inset)));
        hidden[t as usize] = [1.0, -1.0].into_iter().all(|side| {
            let up = normal.map(|v| v * side);
            let frame = [c[0], along, across, up];
            let heights = (mesh.eps * 1e-6, step + mesh.eps);
            // (a neighbour that only bends away stays clear of the middle
            // by the inradius)
            let beside = mesh.eps.min(inradius * 0.5);
            let mut b = Bounds::EMPTY;
            for p in c {
                b.add(p);
                b.add(std::array::from_fn(|k| p[k] + up[k] * heights.1));
            }
            !solids.any_near(&b, mesh.eps, |s| {
                *work += 1;
                s != t
                    && if neighbour(s) {
                        mesh.over(s, &frame, &inner, heights, beside)
                    } else {
                        mesh.over(s, &frame, &whole, heights, mesh.eps)
                    }
            })
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box of `size` around `centre`, its faces turned outwards (or
    /// inwards), as one face of the mesh.
    fn cube(centre: [f32; 3], size: f32, outwards: bool) -> MeshFace {
        let h = size * 0.5;
        let corners: Vec<[f32; 3]> = (0..8)
            .map(|i| {
                [
                    centre[0] + if i & 1 == 0 { -h } else { h },
                    centre[1] + if i & 2 == 0 { -h } else { h },
                    centre[2] + if i & 4 == 0 { -h } else { h },
                ]
            })
            .collect();
        // outward quads, counter-clockwise seen from outside
        let quads: [[u16; 4]; 6] = [
            [0, 2, 3, 1], // -z
            [4, 5, 7, 6], // +z
            [0, 1, 5, 4], // -y
            [2, 6, 7, 3], // +y
            [0, 4, 6, 2], // -x
            [1, 3, 7, 5], // +x
        ];
        let mut indices = Vec::new();
        for q in quads {
            let mut t = [q[0], q[1], q[2], q[0], q[2], q[3]];
            if !outwards {
                t.swap(1, 2);
                t.swap(4, 5);
            }
            indices.extend(t);
        }
        MeshFace {
            positions: corners,
            indices,
            ..Default::default()
        }
    }

    fn hidden_count(faces: &[MeshFace]) -> Vec<usize> {
        hidden_behind(faces, ALL)
    }

    fn hidden_behind(faces: &[MeshFace], opaque: u32) -> Vec<usize> {
        enclosed(faces, opaque).iter().map(|f| f.iter().filter(|h| **h).count()).collect()
    }

    #[test]
    fn a_box_inside_a_box_is_hidden() {
        let faces = [cube([0.0; 3], 1.0, true), cube([0.1, 0.0, -0.1], 0.3, true)];
        assert_eq!(hidden_count(&faces), [0, 12]);
        let kept = without_enclosed(&faces, ALL).expect("something taken away");
        assert_eq!(kept[0].indices.len(), 36);
        assert!(kept[1].indices.is_empty());
    }

    #[test]
    fn a_box_through_a_wall_keeps_what_crosses_it() {
        // half in, half out: the side of the small box inside the large one
        // is hidden, the sides through the wall and the one outside are not
        let faces = [cube([0.0; 3], 1.0, true), cube([0.5, 0.0, 0.0], 0.3, true)];
        let marks = enclosed(&faces, ALL);
        assert!(!marks[0].iter().any(|h| *h));
        let hidden: Vec<usize> = (0..12).filter(|&t| marks[1][t]).collect();
        // quad 4 is the side at -x
        assert_eq!(hidden, [8, 9]);
    }

    #[test]
    fn a_face_pressed_on_another_solid_is_hidden() {
        // a leg under a slab: the top of the leg lies on the slab's bottom
        let faces = [cube([0.0; 3], 1.0, true), cube([0.0, 0.0, -0.6], 0.2, true)];
        let marks = enclosed(&faces, ALL);
        assert!(!marks[0].iter().any(|h| *h));
        let hidden: Vec<usize> = (0..12).filter(|&t| marks[1][t]).collect();
        // quad 1 is the top
        assert_eq!(hidden, [2, 3]);
    }

    #[test]
    fn a_face_the_eye_goes_through_encloses_nothing_and_stays_whole() {
        // a box in a box in a box, one face each
        let faces = [cube([0.0; 3], 1.0, true), cube([0.0; 3], 0.6, true), cube([0.0; 3], 0.3, true)];
        assert_eq!(hidden_count(&faces), [0, 12, 12]);
        // the outer one of glass: the middle one shows, and hides the inner
        assert_eq!(hidden_behind(&faces, 0b110), [0, 0, 12]);
        // the middle one of glass: kept in the outer one, which hides
        // the inner one
        assert_eq!(hidden_behind(&faces, 0b101), [0, 0, 12]);
        // the two outer ones of glass: the inner one shows through both
        assert_eq!(hidden_behind(&faces, 0b100), [0, 0, 0]);
        assert_eq!(hidden_behind(&faces, 0), [0, 0, 0]);
        // a box closed by a lid of glass is open
        let whole = cube([0.0; 3], 1.0, true);
        let walls = MeshFace {
            indices: whole.indices[..30].to_vec(),
            ..whole.clone()
        };
        let lid = MeshFace {
            indices: whole.indices[30..].to_vec(),
            ..whole
        };
        let faces = [walls, lid, cube([0.0; 3], 0.3, true)];
        assert_eq!(hidden_count(&faces), [0, 0, 12]);
        assert_eq!(hidden_behind(&faces, 0b101), [0, 0, 0]);
    }

    #[test]
    fn an_open_or_inside_out_box_hides_nothing() {
        let mut open = cube([0.0; 3], 1.0, true);
        open.indices.truncate(30);
        assert_eq!(hidden_count(&[open, cube([0.0; 3], 0.3, true)]), [0, 0]);
        // faces turned inwards: seen from outside, its far side shows
        assert_eq!(hidden_count(&[cube([0.0; 3], 1.0, false), cube([0.0; 3], 0.3, true)]), [0, 0]);
    }

    #[test]
    fn a_shell_split_over_two_faces_on_their_own_grids_still_closes() {
        // the same box as two faces (two materials), the second one's points
        // off by less than a step of its 16-bit grid
        let whole = cube([0.0; 3], 1.0, true);
        let first = MeshFace {
            indices: whole.indices[..18].to_vec(),
            ..whole.clone()
        };
        let second = MeshFace {
            positions: whole.positions.iter().map(|p| p.map(|v| v + 0.4 / 65535.0)).collect(),
            indices: whole.indices[18..].to_vec(),
            ..whole.clone()
        };
        assert_eq!(hidden_count(&[first, second, cube([0.0; 3], 0.2, true)]), [0, 0, 12]);
    }

    #[test]
    fn a_box_beside_a_box_is_not_inside_it() {
        let faces = [cube([0.0; 3], 1.0, true), cube([2.0, 0.0, 0.0], 0.3, true)];
        assert_eq!(hidden_count(&faces), [0, 0]);
        assert!(without_enclosed(&faces, ALL).is_none());
    }

    #[test]
    fn a_heap_of_boxes_on_top_of_one_another_gives_up() {
        // every triangle overlaps hundreds of others: past its budget the
        // search finds nothing rather than taking the square of the count
        let mut faces = vec![cube([0.0; 3], 1.0, true)];
        faces.extend((0..400).map(|i| cube([0.0, 0.0, i as f32 * 1e-4], 0.5, true)));
        assert!(without_enclosed(&faces, ALL).is_none());
    }

    /// `face` bound to `joints` with `weights`, every vertex alike.
    fn bound(mut face: MeshFace, joints: [u8; 4], weights: [f32; 4]) -> MeshFace {
        face.joints = vec![joints; face.positions.len()];
        face.weights = vec![weights; face.positions.len()];
        face
    }

    #[test]
    fn a_rigged_box_hides_only_what_is_bound_as_it_is() {
        let outer = || bound(cube([0.0; 3], 1.0, true), [3, 7, 0, 0], [0.75, 0.25, 0.0, 0.0]);
        let inner = cube([0.1, 0.0, -0.1], 0.3, true);
        // the same joints and weights (listed in another order, the unused
        // joints named otherwise): one matrix moves both
        let alike = bound(inner.clone(), [7, 3, 9, 9], [0.25, 0.75, 0.0, 0.0]);
        assert_eq!(hidden_count(&[outer(), alike]), [0, 12]);
        // another joint, or the same joints weighted otherwise: a pose can
        // bring the small box out of the large one
        let elsewhere = bound(inner.clone(), [4, 7, 0, 0], [0.75, 0.25, 0.0, 0.0]);
        assert_eq!(hidden_count(&[outer(), elsewhere]), [0, 0]);
        let otherwise = bound(inner.clone(), [3, 7, 0, 0], [0.5, 0.5, 0.0, 0.0]);
        assert_eq!(hidden_count(&[outer(), otherwise]), [0, 0]);
        // not rigged inside a rigged shell
        assert_eq!(hidden_count(&[outer(), inner.clone()]), [0, 0]);
    }

    #[test]
    fn a_rigged_shell_that_bends_hides_nothing() {
        // the large box bends (one corner bound to another joint): it is no
        // shell of the set the small box belongs to
        let mut outer = bound(cube([0.0; 3], 1.0, true), [3, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]);
        outer.joints[0] = [5, 0, 0, 0];
        let inner = bound(cube([0.0; 3], 0.3, true), [3, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(hidden_count(&[outer, inner.clone()]), [0, 0]);
        // while two boxes inside a rigid one, bound as it is, both go, and a
        // third bound elsewhere stays
        let rigid = bound(cube([0.0; 3], 1.0, true), [3, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]);
        let other = bound(cube([0.2, 0.2, 0.2], 0.1, true), [5, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(hidden_count(&[rigid, inner, other]), [0, 12, 0]);
    }

    #[test]
    fn nested_boxes_hide_all_but_the_outer_one() {
        let faces = [cube([0.0; 3], 1.0, true), cube([0.0; 3], 0.6, true), cube([0.0; 3], 0.2, true)];
        assert_eq!(hidden_count(&faces), [0, 12, 12]);
    }
}
