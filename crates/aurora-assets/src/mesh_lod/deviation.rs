//! How far a level of detail stands from the high level of its mesh.
//!
//! A level can be wrong without being empty: a few planes for a plant, a
//! box for a chair. Its triangle count says nothing of it; its shape does.
//! [`deviation`] measures the mean distance between the two surfaces, both
//! ways (what the level adds where the high level has nothing, what it
//! leaves out), as a fraction of the mesh's largest dimension: the unit of
//! the simplifier's error, so that the two compare.
//!
//! Points are spread over each surface by area, and each looks for the
//! other surface through a grid of its triangles: a few hundred exact
//! point-triangle distances, whatever the size of the mesh.
//!
//! A level can have the right shape and the wrong texture too (the levels
//! an uploader generates often scramble the texture coordinates): the same
//! points say how far the texture of the level stands, on the surface, from
//! where the high level has it ([`Deviation::texture`]).

use crate::MeshFace;

type V3 = [f32; 3];

/// Points measured on each surface.
const SAMPLES: usize = 384;
/// Cells along each axis of the grid, over the box of the high level and a
/// margin around it.
const GRID: usize = 24;
const MARGIN: f32 = 0.1;
/// How many cells away a point looks for the other surface: farther counts
/// as this far, well past any distance that matters.
const REACH: i32 = 3;
/// Triangles times cells past which a surface is not put in the grid (a
/// hostile mesh of many large triangles): no measure.
const MAX_ENTRIES: usize = 4_000_000;
/// Where the texture of a point is looked for on the high level: on the
/// triangles up to twice as far as the closest one, and this much farther.
/// Two sides of a seam of the texture, or of a thin shell, are as close as
/// one another: the one that agrees with the level is its place.
const SEAM: f32 = 0.005;
/// Points with a texture on both levels under which it is not measured.
const MEASURED: usize = SAMPLES / 8;

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: V3, b: V3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn mix(a: V3, ab: V3, ac: V3, v: f32, w: f32) -> V3 {
    [
        a[0] + ab[0] * v + ac[0] * w,
        a[1] + ab[1] * v + ac[1] * w,
        a[2] + ab[2] * v + ac[2] * w,
    ]
}

/// The point of triangle `t` closest to `p`: its squared distance, and
/// where it is along the sides `ab` and `ac` (by the Voronoi regions of the
/// triangle: Ericson, Real-Time Collision Detection, 5.1.5).
pub(super) fn closest(p: V3, t: &[V3; 3]) -> (f32, f32, f32) {
    let [a, b, c] = *t;
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    let (v, w) = 'found: {
        if d1 <= 0.0 && d2 <= 0.0 {
            break 'found (0.0, 0.0);
        }
        let bp = sub(p, b);
        let (d3, d4) = (dot(ab, bp), dot(ac, bp));
        if d3 >= 0.0 && d4 <= d3 {
            break 'found (1.0, 0.0);
        }
        let vc = d1 * d4 - d3 * d2;
        if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
            break 'found (d1 / (d1 - d3).max(f32::MIN_POSITIVE), 0.0);
        }
        let cp = sub(p, c);
        let (d5, d6) = (dot(ab, cp), dot(ac, cp));
        if d6 >= 0.0 && d5 <= d6 {
            break 'found (0.0, 1.0);
        }
        let vb = d5 * d2 - d1 * d6;
        if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
            break 'found (0.0, d2 / (d2 - d6).max(f32::MIN_POSITIVE));
        }
        let va = d3 * d6 - d5 * d4;
        if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
            let w = (d4 - d3) / ((d4 - d3) + (d5 - d6)).max(f32::MIN_POSITIVE);
            break 'found (1.0 - w, w);
        }
        let sum = va + vb + vc;
        if sum.abs() <= f32::MIN_POSITIVE {
            // (a sliver: one of its corners is as close as anything)
            break 'found (0.0, 0.0);
        }
        (vb / sum, vc / sum)
    };
    let d = sub(p, mix(a, ab, ac, v, w));
    (dot(d, d), v, w)
}

/// The texture of a triangle.
#[derive(Clone, Copy)]
struct Mapping {
    /// The face of the mesh it belongs to: a face has its own texture.
    face: u32,
    vertices: [u16; 3],
    textured: bool,
    /// Lengths of the surface that one unit of the texture covers on it, by
    /// the ratio of the two areas (as the simplifier counts a slide of the
    /// texture). 0 without a texture, or for one squeezed to nothing.
    density: f32,
}

impl Mapping {
    fn uv(&self, surface: &Surface) -> Option<[[f32; 2]; 3]> {
        self.textured
            .then(|| {
                let values = &surface.points[surface.first[self.face as usize]..];
                self.vertices.map(|i| values[usize::from(i)].1)
            })
            .filter(|uv| uv.iter().flatten().all(|v| v.is_finite()))
    }

    fn at(uv: &[[f32; 2]; 3], v: f32, w: f32) -> [f32; 2] {
        std::array::from_fn(|k| uv[0][k] + (uv[1][k] - uv[0][k]) * v + (uv[2][k] - uv[0][k]) * w)
    }
}

/// A point of a surface: its triangle, and where it is along two sides.
struct Sample {
    p: V3,
    triangle: usize,
    v: f32,
    w: f32,
}

/// The triangles of a surface, in the frame of the high level: its box
/// centred on the origin, its largest dimension 1.
struct Surface {
    // Normalize shared vertices once. Each mapping uses the original
    // face-local indices, relative to the start of that face in points.
    points: Vec<(V3, [f32; 2])>,
    first: Vec<usize>,
    samples: Vec<Sample>,
    /// The texture of each triangle.
    mappings: Vec<Mapping>,
    /// The triangles of each cell: `cells[starts[c]..starts[c + 1]]`.
    starts: Vec<u32>,
    cells: Vec<u32>,
    /// What tells, without measuring it, that a triangle is far from a point.
    bounds: Vec<Bound>,
    groups: CellBounds,
}

/// What tells that a triangle is farther from a point than a distance,
/// without measuring it ([`Bound::floor`]): its box, its longest side, and
/// `slack`, how far off the triangle the point [`closest`] gives may stand
/// for a point at distance 1 from its corners (it grows as the square of
/// that distance). `closest` places its point by ratios of differences of
/// products, which lose their digits on a triangle thin for its distance:
/// the differences are off by under 60 rounding steps of
/// `(side * distance)^2`, against the squared double area of the triangle,
/// and the factor here is three times that. A measure must come out the
/// same to the bit with or without the bound: the levels kept depend on it.
#[derive(Clone, Copy)]
struct Bound {
    // xyz hold the box, w holds the longest side in lo and slack in hi.
    lo: glam::Vec4,
    hi: glam::Vec4,
}

impl Bound {
    fn of(t: &[V3; 3]) -> Bound {
        let [a, b, c] = *t;
        let (ab, ac, bc) = (sub(b, a), sub(c, a), sub(c, b));
        let n = cross(ab, ac);
        let side = dot(ab, ab).max(dot(ac, ac)).max(dot(bc, bc)).sqrt();
        Bound {
            lo: glam::Vec3::from_array(std::array::from_fn(|k| a[k].min(b[k]).min(c[k]))).extend(side),
            hi: glam::Vec3::from_array(std::array::from_fn(|k| a[k].max(b[k]).max(c[k]))).extend(2e-5 * side * side * side / dot(n, n)),
        }
    }

    /// A larger box decreases the nearest possible distance and increases
    /// the farthest one. Taking the smallest side and greatest slack in
    /// the same min/max operations keeps the distance floor no higher than
    /// the floor of any member. A degenerate triangle disables pruning.
    fn covering(mut group: impl Iterator<Item = Self>) -> Self {
        let mut whole = group.next().expect("a dense cell contains triangles");
        if !whole.hi.w.is_finite() {
            whole.hi.w = f32::INFINITY;
        }
        for b in group {
            whole.lo = whole.lo.min(b.lo);
            whole.hi = whole.hi.max(b.hi);
            if !b.hi.w.is_finite() {
                whole.hi.w = f32::INFINITY;
            }
        }
        whole
    }

    /// A squared distance that what [`closest`] gives for `p` and the
    /// triangle is not under. Zero when no bound is available.
    #[inline]
    fn floor(&self, p: V3) -> f32 {
        let p = glam::Vec3::from_array(p).extend(0.);
        let below = self.lo - p;
        let above = p - self.hi;
        let gap = below.max(above).max(glam::Vec4::ZERO);
        let reach = (-below).max(-above);
        let n = gap * gap;
        let f = reach * reach;
        let near = n.x + n.y + n.z;
        let far = f.x + f.y + f.z;
        let drift = self.hi.w * far;
        // (a triangle too thin for the distance, or numbers that are not:
        // nothing is told)
        if drift.partial_cmp(&(0.2 * self.lo.w)) != Some(std::cmp::Ordering::Less) {
            return 0.0;
        }
        let d = near.sqrt() - drift - 2e-6;
        if d > 0.0 { d * d * (1.0 - 1e-5) } else { 0.0 }
    }
}

/// A bound on a dense cell can skip a whole span of references. Sparse
/// cells already take fewer operations to check one triangle at a time.
const CELL_MIN_TRIANGLES: usize = 8;
const SURFACE_MIN_TRIANGLES: usize = 12_000;

#[derive(Default)]
struct CellBounds {
    /// Index in `bounds`, or u16::MAX for a sparse cell. Both arrays stay
    /// empty on small meshes.
    slots: Vec<u16>,
    bounds: Vec<Bound>,
}

impl CellBounds {
    fn build(starts: &[u32], cells: &[u32], bounds: &[Bound]) -> Self {
        const { assert!(GRID * GRID * GRID < u16::MAX as usize) }
        if bounds.len() < SURFACE_MIN_TRIANGLES {
            return Self::default();
        }
        let dense = starts.windows(2).filter(|w| (w[1] - w[0]) as usize >= CELL_MIN_TRIANGLES).count();
        if dense == 0 {
            return Self::default();
        }
        let mut groups = Vec::with_capacity(dense);
        let mut slots = Vec::with_capacity(starts.len() - 1);
        for span in starts.windows(2) {
            let triangles = &cells[span[0] as usize..span[1] as usize];
            if triangles.len() < CELL_MIN_TRIANGLES {
                slots.push(u16::MAX);
                continue;
            }
            slots.push(groups.len() as u16);
            groups.push(Bound::covering(triangles.iter().map(|&i| bounds[i as usize])));
        }
        Self { slots, bounds: groups }
    }

    #[inline]
    fn at(&self, cell: usize) -> Option<&Bound> {
        self.bounds.get(usize::from(*self.slots.get(cell)?))
    }
}

/// The triangles of a surface that the point being measured has dealt with:
/// a triangle is in every cell its box touches, and a point looks through
/// many cells.
struct Seen {
    by: Vec<u16>,
    point: u16,
    /// Candidate UV matches, cleared and reused between sample points.
    found: Vec<(f32, u32, f32, f32)>,
}

impl Seen {
    fn of(surface: &Surface) -> Seen {
        Seen {
            by: vec![0; surface.mappings.len()],
            point: 0,
            found: Vec::new(),
        }
    }
}

/// The frame of the high level: the creator's proportions, the centre of
/// the box and the inverse of its largest dimension (as the simplifier).
#[derive(Clone, Copy)]
struct Frame {
    scale: V3,
    center: V3,
    inv: f32,
}

impl Frame {
    fn of(faces: &[MeshFace]) -> Option<Frame> {
        let scale = faces.iter().find_map(|f| f.normalized_scale).unwrap_or([1.0; 3]);
        let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for p in faces.iter().filter(|f| !f.is_empty()).flat_map(|f| &f.positions) {
            for k in 0..3 {
                let v = p[k] * scale[k];
                lo[k] = lo[k].min(v);
                hi[k] = hi[k].max(v);
            }
        }
        let extent = (0..3).map(|k| hi[k] - lo[k]).fold(0f32, f32::max);
        if !extent.is_finite() || extent <= 0.0 || lo.iter().chain(&hi).any(|v| !v.is_finite()) {
            return None;
        }
        Some(Frame {
            scale,
            center: std::array::from_fn(|k| (lo[k] + hi[k]) * 0.5),
            inv: 1.0 / extent,
        })
    }

    fn point(&self, raw: V3) -> V3 {
        std::array::from_fn(|k| (raw[k] * self.scale[k] - self.center[k]) * self.inv)
    }
}

/// The cell of a coordinate, inside the grid whatever the coordinate.
fn cell(v: f32) -> i32 {
    let span = 1.0 + 2.0 * MARGIN;
    (((v + span * 0.5) / span * GRID as f32).floor() as i32).clamp(0, GRID as i32 - 1)
}

fn cell_size() -> f32 {
    (1.0 + 2.0 * MARGIN) / GRID as f32
}

impl Surface {
    /// None for a surface too large for the grid (`MAX_ENTRIES`); one with
    /// nothing to draw has no triangle.
    fn build(faces: &[MeshFace], frame: &Frame, high: bool) -> Option<Self> {
        // Limit speculative reservations when the input contains invalid
        // indices or more triangles than the grid can represent.
        const RESERVE: usize = 1 << 18;
        const ADDRESSABLE: usize = u16::MAX as usize + 1;
        let count = faces.iter().map(|f| f.indices.len() / 3).sum::<usize>().min(RESERVE);
        let mut bounds = Vec::with_capacity(count);
        let mut areas = Vec::with_capacity(count);
        let mut mappings = Vec::with_capacity(count);
        let capacity = faces
            .iter()
            .filter(|f| f.indices.len() >= 3)
            .map(|f| f.positions.len().min(ADDRESSABLE))
            .sum::<usize>()
            .min(RESERVE);
        let mut points = Vec::with_capacity(capacity.min(count * 3));
        let mut first = Vec::with_capacity(faces.len());
        for (face, f) in faces.iter().enumerate() {
            first.push(points.len());
            if f.indices.len() < 3 {
                continue;
            }
            let textured = f.uvs.len() == f.positions.len();
            let start = points.len();
            let limit = if f.positions.len() > f.indices.len() {
                1 + usize::from(f.indices.iter().copied().max().unwrap_or(0))
            } else {
                ADDRESSABLE
            };
            points.extend(
                f.positions
                    .iter()
                    .take(limit)
                    .enumerate()
                    .map(|(i, &point)| (frame.point(point), if textured { f.uvs[i] } else { [0.; 2] })),
            );
            let vals = &points[start..];
            for t in f.indices.as_chunks::<3>().0 {
                let corner = |i: u16| vals.get(usize::from(i)).map(|p| p.0);
                let (Some(a), Some(b), Some(c)) = (corner(t[0]), corner(t[1]), corner(t[2])) else {
                    continue;
                };
                if ![a, b, c].as_flattened().iter().fold(true, |v, x| v & x.is_finite()) {
                    continue;
                }
                let n = cross(sub(b, a), sub(c, a));
                let size = dot(n, n).sqrt();
                let area = 0.5 * size;
                areas.push(if area.is_finite() { area } else { 0. });
                // Only the high surface measures UV distances in world units.
                let uv = (high && textured)
                    .then(|| t.map(|i| f.uvs[usize::from(i)]))
                    .filter(|uv| uv.as_flattened().iter().fold(true, |v, x| v & x.is_finite()));
                let density = uv.map_or(0.0, |uv| {
                    let (s, t) = (
                        [uv[1][0] - uv[0][0], uv[1][1] - uv[0][1]],
                        [uv[2][0] - uv[0][0], uv[2][1] - uv[0][1]],
                    );
                    let density = (size / (s[0] * t[1] - s[1] * t[0]).abs()).sqrt();
                    if density.is_finite() { density } else { 0.0 }
                });
                // Even a point occupies at least one grid entry.
                if bounds.len() == MAX_ENTRIES {
                    return None;
                }
                bounds.push(Bound::of(&[a, b, c]));
                mappings.push(Mapping {
                    face: face as u32,
                    vertices: *t,
                    textured,
                    density,
                });
            }
        }
        // Use the same triangle boxes to count cells and to prune probes.
        #[inline]
        fn visit(b: &Bound, mut row: impl FnMut(usize, usize)) {
            let [x0, y0, z0] = b.lo.truncate().to_array().map(cell);
            let [x1, y1, z1] = b.hi.truncate().to_array().map(cell);
            let width = (z1 - z0 + 1) as usize;
            for x in x0..=x1 {
                for y in y0..=y1 {
                    let i = (x as usize * GRID + y as usize) * GRID + z0 as usize;
                    row(i, width);
                }
            }
        }
        let mut starts = vec![0u32; GRID * GRID * GRID + 1];
        let mut entries = 0usize;
        for b in &bounds {
            visit(b, |i, n| {
                for v in &mut starts[i + 1..][..n] {
                    *v += 1;
                }
                entries += n;
            });
            if entries > MAX_ENTRIES {
                return None;
            }
        }
        for c in 1..starts.len() {
            starts[c] += starts[c - 1];
        }
        let mut cells = vec![0u32; entries];
        for (i, b) in bounds.iter().enumerate() {
            visit(b, |c, n| {
                for at in &mut starts[c..][..n] {
                    cells[*at as usize] = i as u32;
                    *at += 1;
                }
            });
        }
        // Each cursor now points to the start of the next cell.
        starts.copy_within(..GRID * GRID * GRID, 1);
        starts[0] = 0;

        let groups = CellBounds::build(&starts, &cells, &bounds);
        let mut surface = Surface {
            groups,
            first,
            points,
            samples: Vec::new(),
            mappings,
            starts,
            cells,
            bounds,
        };
        surface.samples = surface.samples(&areas);
        Some(surface)
    }

    fn triangle(&self, index: usize) -> [V3; 3] {
        let map = &self.mappings[index];
        let v = &self.points[self.first[map.face as usize]..];
        map.vertices.map(|k| v[usize::from(k)].0)
    }

    /// Distance from `p` to the surface, `REACH` cells at most.
    fn distance(&self, p: V3, seen: &mut Seen) -> f32 {
        self.probe(p, None, seen).0
    }

    /// Distance from `p` to the surface, `REACH` cells at most. With
    /// `texture` (the face `p` is drawn on and its texture coordinates
    /// there), also how far that texture stands from where this surface
    /// has it: the slide of the texture, as a length of the surface,
    /// `REACH` cells at most. Its place is looked for among the closest
    /// triangles of the face (`SEAM`), and a texture repeats: whole turns
    /// of it are no slide. None where this surface has no texture on that
    /// face within reach.
    ///
    /// A triangle is measured once for a point (`seen`), and not at all when
    /// its box stands farther than what is found so far ([`Bound::floor`]):
    /// it would change neither the distance nor the place of the texture,
    /// which is looked for no farther than twice the closest triangle of
    /// the face.
    fn probe(&self, p: V3, texture: Option<(u32, [f32; 2])>, seen: &mut Seen) -> (f32, Option<f32>) {
        const { assert!(SAMPLES <= u16::MAX as usize) }
        seen.point += 1;
        let found = self.probe_with(p, texture, Some(seen));
        // (every measure the tests make is made again with every triangle)
        #[cfg(test)]
        {
            let all = self.probe_with(p, texture, None);
            assert!(
                found.0.to_bits() == all.0.to_bits() && found.1.map(f32::to_bits) == all.1.map(f32::to_bits),
                "a triangle passed over changed the measure: {found:?} for {all:?}"
            );
        }
        found
    }

    /// [`Self::probe`]; without `seen`, every triangle of every cell is measured.
    fn probe_with(&self, p: V3, texture: Option<(u32, [f32; 2])>, mut seen: Option<&mut Seen>) -> (f32, Option<f32>) {
        let size = cell_size();
        let far = REACH as f32 * size;
        let at = [cell(p[0]), cell(p[1]), cell(p[2])];
        // the closest triangle, and the closest one of the face
        let (mut best, mut best_face) = (far * far, far * far);
        let mut found = seen.as_deref_mut().map(|s| std::mem::take(&mut s.found)).unwrap_or_default();
        let grid = GRID as i32;
        // past this squared distance a triangle of the face is no place for
        // the texture, whatever comes closer later
        let sought = |best_face: f32| {
            let within = 2.0 * best_face.sqrt() + SEAM;
            within * within * 1.0001
        };
        let mut placed_within = sought(best_face);
        for ring in 0..=REACH {
            // what is not looked at yet is at least `ring` cells away, less
            // what `p` stands off the grid
            let reached = (ring - 1).max(0) as f32 * size;
            let placed = texture.is_none() || 2.0 * best_face.sqrt() + SEAM <= reached;
            if best <= reached * reached && placed {
                break;
            }
            for x in (at[0] - ring).max(0)..=(at[0] + ring).min(grid - 1) {
                for y in (at[1] - ring).max(0)..=(at[1] + ring).min(grid - 1) {
                    for z in (at[2] - ring).max(0)..=(at[2] + ring).min(grid - 1) {
                        // the shell of this ring only
                        if (x - at[0]).abs().max((y - at[1]).abs()).max((z - at[2]).abs()) != ring {
                            continue;
                        }
                        let c = (x as usize * GRID + y as usize) * GRID + z as usize;
                        let cell = &self.cells[self.starts[c] as usize..self.starts[c + 1] as usize];
                        if cell.len() >= CELL_MIN_TRIANGLES
                            && seen.is_some()
                            && let Some(bound) = self.groups.at(c)
                        {
                            let floor = bound.floor(p);
                            if floor >= best && (floor > placed_within || texture.is_none()) {
                                continue;
                            }
                        }
                        for &t in cell {
                            let of_face = || {
                                let m = &self.mappings[t as usize];
                                texture.is_some_and(|(face, _)| m.face == face) && m.density > 0.0
                            };
                            if let Some(seen) = seen.as_deref_mut() {
                                // (passed over once, passed over since: what is
                                // found only comes closer)
                                if std::mem::replace(&mut seen.by[t as usize], seen.point) == seen.point {
                                    continue;
                                }
                                let floor = self.bounds[t as usize].floor(p);
                                if floor >= best && (floor > placed_within || !of_face()) {
                                    continue;
                                }
                            }
                            let (d2, v, w) = closest(p, &self.triangle(t as usize));
                            best = best.min(d2);
                            if d2 < far * far && of_face() {
                                if d2 < best_face {
                                    best_face = d2;
                                    placed_within = sought(best_face);
                                }
                                found.push((d2, t, v, w));
                            }
                        }
                    }
                }
            }
        }
        let within = 2.0 * best_face.sqrt() + SEAM;
        let mut slide: Option<f32> = None;
        for &(d2, t, v, w) in &found {
            let m = &self.mappings[t as usize];
            if d2.sqrt().partial_cmp(&within).is_none_or(|order| order.is_gt()) {
                continue;
            }
            let (Some(corners), Some((_, uv))) = (m.uv(self), texture) else {
                continue;
            };
            let here = Mapping::at(&corners, v, w);
            let turn = |k: usize| {
                let d = uv[k] - here[k];
                d - d.round()
            };
            let length = (turn(0).hypot(turn(1)) * m.density).min(far);
            if length.is_finite() {
                slide = Some(slide.map_or(length, |s| s.min(length)));
            }
        }
        if let Some(seen) = seen {
            found.clear();
            seen.found = found;
        }
        (best.sqrt().min(far), slide)
    }

    /// `SAMPLES` points spread over the surface by area.
    fn samples(&self, areas: &[f32]) -> Vec<Sample> {
        let total: f32 = areas.iter().sum();
        if total <= 0.0 || !total.is_finite() {
            // (no area at all: its corners stand for it)
            return (0..self.mappings.len().min(SAMPLES))
                .map(|triangle| Sample {
                    p: self.triangle(triangle)[0],
                    triangle,
                    v: 0.0,
                    w: 0.0,
                })
                .collect();
        }
        let mut out = Vec::with_capacity(SAMPLES);
        let (mut i, mut before) = (0usize, 0f32);
        for k in 0..SAMPLES {
            let target = (k as f32 + 0.5) / SAMPLES as f32 * total;
            while i + 1 < areas.len() && before + areas[i] < target {
                before += areas[i];
                i += 1;
            }
            // a low-discrepancy pair, folded into the triangle
            let (mut u, mut v) = ((k as f32 * 0.754_877_7).fract(), (k as f32 * 0.569_840_3).fract());
            if u + v > 1.0 {
                (u, v) = (1.0 - u, 1.0 - v);
            }
            let [a, b, c] = self.triangle(i);
            out.push(Sample {
                p: mix(a, sub(b, a), sub(c, a), u, v),
                triangle: i,
                v: u,
                w: v,
            });
        }
        out
    }

    /// Mean distance from this surface to `other`.
    fn mean_to(&self, other: &Surface) -> f32 {
        let samples = &self.samples;
        let mut seen = Seen::of(other);
        samples.iter().map(|s| other.distance(s.p, &mut seen)).sum::<f32>() / samples.len().max(1) as f32
    }

    /// Mean distance from this surface to `other`, and mean slide of the
    /// texture between the two (`probe`), over the points that have a
    /// texture on both; None under `MEASURED` of them.
    fn compared_to(&self, other: &Surface) -> (f32, Option<f32>) {
        // (a face without a texture on `other` is not looked for: nothing
        // of it would be found, as far as the measure goes)
        let mut textured = Vec::new();
        for m in other.mappings.iter().filter(|m| m.density > 0.0) {
            let face = m.face as usize;
            if textured.len() <= face {
                textured.resize(face + 1, false);
            }
            textured[face] = true;
        }
        let samples = &self.samples;
        let mut seen = Seen::of(other);
        let (mut distance, mut slid, mut measured) = (0f32, 0f32, 0usize);
        for s in samples {
            let m = &self.mappings[s.triangle];
            let texture = m
                .uv(self)
                .filter(|_| textured.get(m.face as usize).copied().unwrap_or(false))
                .map(|uv| (m.face, Mapping::at(&uv, s.v, s.w)));
            let (d, slide) = other.probe(s.p, texture, &mut seen);
            distance += d;
            if let Some(slide) = slide {
                slid += slide;
                measured += 1;
            }
        }
        (
            distance / samples.len().max(1) as f32,
            (measured >= MEASURED).then(|| slid / measured as f32),
        )
    }
}

/// How far a level stands from the high level of its mesh, as fractions of
/// the largest dimension of the high level ([`measure`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Deviation {
    /// The mean distance between the two surfaces, the larger of the two
    /// ways. Distances count up to `REACH` cells: a level with nothing to
    /// draw is that far.
    pub shape: f32,
    /// The mean slide of the texture: how far, along the surface, what the
    /// level draws at a point stands from where the high level has it
    /// (texture units count as lengths by the density of the texture on the
    /// high level; up to `REACH` cells too). None when it cannot be told:
    /// no texture coordinates, a texture squeezed to nothing on the high
    /// level (one colour of a palette), faces that do not match.
    pub texture: Option<f32>,
}

/// The measure of `level` against the `high` level it stands for. None when
/// there is none (no high level to compare with, a surface too large for
/// the grid).
pub fn measure(level: &[MeshFace], high: &[MeshFace]) -> Option<Deviation> {
    Reference::of(high)?.measure(level)
}

/// A high level made ready for several levels to be measured against it.
pub struct Reference {
    frame: Frame,
    high: Surface,
}

impl Reference {
    /// None when nothing can be measured against `high` ([`measure`]).
    pub fn of(high: &[MeshFace]) -> Option<Self> {
        let frame = Frame::of(high)?;
        let high = Surface::build(high, &frame, true).filter(|s| !s.mappings.is_empty())?;
        Some(Reference { frame, high })
    }

    /// [`measure`] of `level` against the high level.
    pub fn measure(&self, level: &[MeshFace]) -> Option<Deviation> {
        let level = Surface::build(level, &self.frame, false)?;
        if level.mappings.is_empty() {
            return Some(Deviation {
                shape: REACH as f32 * cell_size(),
                texture: None,
            });
        }
        let (shape, texture) = level.compared_to(&self.high);
        Some(Deviation {
            shape: shape.max(self.high.mean_to(&level)),
            texture,
        })
    }
}

/// The shape of [`measure`] alone.
pub fn deviation(level: &[MeshFace], high: &[MeshFace]) -> Option<f32> {
    measure(level, high).map(|d| d.shape)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat square of `n` by `n` quads, 1 across, at height `z`.
    fn sheet(n: u16, z: f32) -> MeshFace {
        let mut face = MeshFace::default();
        for j in 0..=n {
            for i in 0..=n {
                face.positions
                    .push([f32::from(i) / f32::from(n) - 0.5, f32::from(j) / f32::from(n) - 0.5, z]);
                face.uvs.push([f32::from(i) / f32::from(n), f32::from(j) / f32::from(n)]);
            }
        }
        let row = n + 1;
        for j in 0..n {
            for i in 0..n {
                let a = j * row + i;
                face.indices.extend_from_slice(&[a, a + 1, a + row + 1, a, a + row + 1, a + row]);
            }
        }
        face
    }

    #[test]
    fn dense_cells_skip_only_triangles_the_individual_bounds_could_skip() {
        let faces = [sheet(80, 0.0)];
        let reference = Reference::of(&faces).expect("sheet");
        let s = &reference.high;
        assert!(!s.groups.bounds.is_empty());
        for (i, range) in s.starts.windows(2).enumerate() {
            let triangles = &s.cells[range[0] as usize..range[1] as usize];
            let Some(group) = s.groups.at(i) else {
                assert!(triangles.len() < CELL_MIN_TRIANGLES);
                continue;
            };
            for p in [[0.35, -0.5, 0.01], [0.2; 3], [-0.45, 0.33, -0.04]] {
                let floor = group.floor(p);
                for &t in triangles {
                    assert!(floor <= s.bounds[t as usize].floor(p));
                }
            }
        }
        // Every probe also runs the exhaustive path under cfg(test).
        let mut shifted = sheet(12, 0.01);
        shifted.uvs.iter_mut().for_each(|p| p[0] += 0.07);
        let measured = reference.measure(&[shifted]).expect("offset sheet");
        assert!((measured.shape - 0.01).abs() < 1e-5);
        assert!(measured.texture.is_some_and(|s| s > 0.01));
    }

    #[test]
    fn a_degenerate_member_keeps_the_whole_cell_in_the_search() {
        let valid = Bound::of(&[[0.0; 3], [0.0, 0.02, 0.0], [0.02, 0.0, 0.0]]);
        let point = Bound::of(&[[0.0; 3]; 3]);
        let away = [0.06; 3];
        assert!(valid.floor(away) > 0.0);
        for members in [[valid, point], [point, valid]] {
            assert_eq!(Bound::covering(members.into_iter()).floor(away), 0.0);
        }
    }

    #[test]
    fn the_distance_to_a_triangle_is_exact() {
        let t = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let near = |p: V3, d: f32| assert!((closest(p, &t).0.sqrt() - d).abs() < 1e-6, "{p:?}");
        near([0.25, 0.25, 0.5], 0.5); // over the inside
        near([0.25, 0.25, 0.0], 0.0);
        near([-1.0, -1.0, 0.0], 2f32.sqrt()); // a corner
        near([2.0, 0.0, 0.0], 1.0);
        near([0.5, -1.0, 0.0], 1.0); // an edge
        near([1.0, 1.0, 0.0], 0.5f32.sqrt()); // the long edge
        // a triangle without area is a point or a segment
        let flat = [[0.0; 3], [0.0; 3], [0.0; 3]];
        assert!((closest([0.0, 3.0, 4.0], &flat).0.sqrt() - 5.0).abs() < 1e-6);
    }

    /// The same surface at another density is no distance away; a surface
    /// moved or cut is as far as it was moved, or as what was cut is far.
    #[test]
    fn the_deviation_is_the_distance_between_the_surfaces() {
        let high = [sheet(40, 0.0)];
        let same = deviation(&[sheet(3, 0.0)], &high).unwrap();
        assert!(same < 1e-5, "{same}");
        let lifted = deviation(&[sheet(3, 0.05)], &high).unwrap();
        assert!((lifted - 0.05).abs() < 1e-4, "{lifted}");
        // half of it gone: what is left out is up to half the width away,
        // counted up to the reach (0.15): 0.1275 on average, over a half
        let mut half = sheet(4, 0.0);
        half.positions.iter_mut().for_each(|p| p[0] = p[0] * 0.5 - 0.25);
        let cut = deviation(&[half], &high).unwrap();
        assert!((cut - 0.064).abs() < 0.005, "{cut}");
        // several faces are one surface, and the creator's proportions count
        let split = deviation(&[sheet(2, 0.0), sheet(2, 0.0)], &high).unwrap();
        assert!(split < 1e-5);
        let mut tall = [sheet(8, 0.0)];
        tall[0].normalized_scale = Some([1.0, 4.0, 1.0]);
        let mut tall_lifted = [sheet(2, 0.2)];
        tall_lifted[0].normalized_scale = Some([1.0, 4.0, 1.0]);
        let scaled = deviation(&tall_lifted, &tall).unwrap();
        assert!((scaled - 0.05).abs() < 1e-4, "{scaled}");
    }

    /// The texture of a level stands where the high level has it, or as far
    /// from it as it slid on the surface.
    #[test]
    fn the_slide_of_the_texture_is_measured() {
        let high = [sheet(40, 0.0)];
        let slide = |level: &[MeshFace]| measure(level, &high).unwrap().texture;
        let mapped = |n: u16, f: &dyn Fn([f32; 2]) -> [f32; 2]| {
            let mut face = sheet(n, 0.0);
            face.uvs.iter_mut().for_each(|uv| *uv = f(*uv));
            face
        };
        // the same texture on fewer triangles
        let same = slide(&[sheet(3, 0.0)]).unwrap();
        assert!(same < 1e-4, "{same}");
        // slid by a twentieth of the texture, which covers the sheet once
        let slid = slide(&[mapped(3, &|uv| [uv[0] + 0.05, uv[1]])]).unwrap();
        assert!((slid - 0.05).abs() < 1e-3, "{slid}");
        // whole turns of a texture are the same texture
        let turned = slide(&[mapped(3, &|uv| [uv[0] + 2.0, uv[1] - 1.0])]).unwrap();
        assert!(turned < 1e-3, "{turned}");
        // scrambled: every corner somewhere else in the texture
        let mut k = 0u32;
        let mut scrambled = sheet(6, 0.0);
        for uv in &mut scrambled.uvs {
            k = k.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *uv = [(k >> 8) as f32 / 16_777_216.0, (k >> 4 & 0xffff) as f32 / 65_536.0];
        }
        let wrong = slide(&[scrambled]).unwrap();
        assert!(wrong > 0.1, "{wrong}");
        // a texture twice as dense slides half as far for the same units
        let dense = [mapped(40, &|uv| [uv[0] * 2.0, uv[1] * 2.0])];
        let level = [mapped(3, &|uv| [uv[0] * 2.0 + 0.05, uv[1] * 2.0])];
        let half = measure(&level, &dense).unwrap().texture.unwrap();
        assert!((half - 0.025).abs() < 1e-3, "{half}");
        // the shape is measured apart
        assert!(measure(&[mapped(3, &|uv| [uv[0] + 0.05, uv[1]])], &high).unwrap().shape < 1e-5);

        // each face has its texture: the place is looked for on the same face
        let two = [sheet(20, 0.0), mapped(20, &|uv| [uv[0] + 0.5, uv[1]])];
        let level = [sheet(2, 0.0), mapped(2, &|uv| [uv[0] + 0.5, uv[1]])];
        let faces = measure(&level, &two).unwrap().texture.unwrap();
        assert!(faces < 1e-3, "{faces}");
        // two sides of a seam: either is the place of a point next to it
        // (two halves of `n` by `n` quads, the second one elsewhere in the
        // texture; the level cuts at the seam too, with its own triangles)
        let halves = |n: u16| {
            let mut face = MeshFace::default();
            for (x0, du, dv) in [(0.0f32, 0.0f32, 0.0f32), (0.5, 0.3, 0.2)] {
                let base = face.positions.len() as u16;
                for j in 0..=n {
                    for i in 0..=n {
                        let (x, y) = (x0 + 0.5 * f32::from(i) / f32::from(n), f32::from(j) / f32::from(n));
                        face.positions.push([x - 0.5, y - 0.5, 0.0]);
                        face.uvs.push([x + du, y + dv]);
                    }
                }
                let row = n + 1;
                for j in 0..n {
                    for i in 0..n {
                        let a = base + j * row + i;
                        face.indices.extend_from_slice(&[a, a + 1, a + row + 1, a, a + row + 1, a + row]);
                    }
                }
            }
            [face]
        };
        let seam = measure(&halves(1), &halves(20)).unwrap().texture.unwrap();
        assert!(seam < 1e-3, "{seam}");
    }

    #[test]
    fn a_texture_that_cannot_be_compared_is_not_measured() {
        let high = [sheet(40, 0.0)];
        let bare = |n: u16| {
            let mut face = sheet(n, 0.0);
            face.uvs.clear();
            face
        };
        // no texture coordinates on one of the two
        assert_eq!(measure(&[bare(3)], &high).unwrap().texture, None);
        assert_eq!(measure(&[sheet(3, 0.0)], &[bare(40)]).unwrap().texture, None);
        // one colour of a palette: the whole high level on one point
        let mut palette = sheet(40, 0.0);
        palette.uvs.iter_mut().for_each(|uv| *uv = [0.25, 0.75]);
        assert_eq!(measure(&[sheet(3, 0.0)], &[palette]).unwrap().texture, None);
        // the level on another face than the high level
        let other = [MeshFace::default(), sheet(3, 0.0)];
        assert_eq!(measure(&other, &high).unwrap().texture, None);
        // nothing to draw, and values that are not numbers
        assert_eq!(measure(&[MeshFace::default()], &high).unwrap().texture, None);
        let mut broken = sheet(3, 0.0);
        broken.uvs.iter_mut().for_each(|uv| *uv = [f32::NAN, f32::INFINITY]);
        assert_eq!(measure(&[broken.clone()], &high).unwrap().texture, None);
        assert_eq!(measure(&[sheet(3, 0.0)], &[broken]).unwrap().texture, None);
        // out of any range: still a number, never a panic
        let mut huge = sheet(3, 0.0);
        huge.uvs.iter_mut().for_each(|uv| *uv = [uv[0] * 1e30, -uv[1] * 1e30]);
        let measured = measure(&[huge.clone()], &high).unwrap().texture;
        assert!(measured.is_none_or(|t| t.is_finite() && t <= 0.15 + 1e-6), "{measured:?}");
        let measured = measure(&[sheet(3, 0.0)], &[huge]).unwrap().texture;
        assert!(measured.is_none_or(|t| t.is_finite() && t <= 0.15 + 1e-6), "{measured:?}");
    }

    #[test]
    fn what_cannot_be_measured_is_told() {
        let high = [sheet(4, 0.0)];
        // nothing to draw: as far as the measure goes
        let none = deviation(&[MeshFace::default()], &high).unwrap();
        assert!(none > 0.1);
        let far = deviation(&[sheet(2, 5.0)], &high).unwrap();
        assert!((far - none).abs() < 1e-6, "a level far away counts as the reach");
        // no high level to compare with
        assert!(deviation(&high, &[MeshFace::default()]).is_none());
        let mut point = sheet(1, 0.0);
        point.positions.iter_mut().for_each(|p| *p = [1.0; 3]);
        assert!(deviation(&high, &[point]).is_none());
        // hostile data: indices out of range, values that are not numbers.
        // The triangles that have one are left out, the others measured.
        let mut broken = sheet(2, 0.0);
        broken.indices[0] = 999;
        broken.positions[4] = [f32::NAN; 3];
        for measure in [deviation(&[broken.clone()], &high), deviation(&high, &[broken.clone()])] {
            assert!(measure.is_some_and(|d| d.is_finite() && d < 0.15), "{measure:?}");
        }
        broken.positions.iter_mut().for_each(|p| *p = [f32::NAN; 3]);
        assert_eq!(deviation(&[broken.clone()], &high), Some(none), "nothing left to draw");
        assert!(deviation(&high, &[broken]).is_none(), "nothing left to compare with");
        // more large triangles than the grid takes
        let mut wide = sheet(1, 0.0);
        wide.indices = wide.indices.repeat(6000);
        assert!(deviation(&[wide.clone()], &high).is_none());
        assert!(deviation(&high, &[wide]).is_none());
    }

    struct Rng(u64);
    impl Rng {
        /// 0 to 1.
        fn next(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.0 >> 40) as f32) / (1u64 << 24) as f32
        }
        fn point(&mut self, size: f32) -> V3 {
            std::array::from_fn(|_| (self.next() - 0.5) * size)
        }
    }

    /// Triangles of every shape in the unit box: plain ones, slivers a
    /// millionth as high as long, corners that repeat.
    fn shapes(rng: &mut Rng, count: usize) -> Vec<[V3; 3]> {
        (0..count)
            .map(|i| {
                let a = rng.point(1.0);
                let ab = rng.point([0.02, 0.2, 1.0][i % 3]);
                let b: V3 = std::array::from_fn(|k| a[k] + ab[k]);
                let c: V3 = match i % 5 {
                    // thin: the third corner next to the side, down to nothing
                    1 | 2 => {
                        let (along, off) = (rng.next(), rng.point([1e-3, 1e-6][i % 2]));
                        std::array::from_fn(|k| a[k] + ab[k] * along + off[k])
                    }
                    3 if i % 2 == 0 => b,
                    _ => rng.point(1.0),
                };
                [a, b, c]
            })
            .collect()
    }

    /// What tells a triangle is far never says farther than `closest`
    /// measures, whatever the triangle; and it does tell, for the triangles
    /// of a mesh and the points that look at them.
    #[test]
    fn a_triangle_is_never_closer_than_its_bound_tells() {
        let mut rng = Rng(7);
        for (i, t) in shapes(&mut rng, 6000).iter().enumerate() {
            let bound = Bound::of(t);
            for k in 0..40 {
                // (around the triangle, as the points of a measure, and anywhere)
                let p = if k % 2 == 0 {
                    let by = rng.point(0.5);
                    std::array::from_fn(|j| t[k % 3][j] + by[j])
                } else {
                    rng.point(1.6)
                };
                let (floor, measured) = (bound.floor(p), closest(p, t).0);
                assert!(floor <= measured, "triangle {i} {t:?} from {p:?}: {floor} over {measured}");
            }
        }
        // the triangles of a dense mesh (a hundredth of its size), from the
        // points that look through their cells and the cells around
        let (mut told, mut asked) = (0, 0);
        for _ in 0..2000 {
            let a = rng.point(1.0);
            let (ab, ac) = (rng.point(0.02), rng.point(0.02));
            let t = [a, std::array::from_fn(|k| a[k] + ab[k]), std::array::from_fn(|k| a[k] + ac[k])];
            let bound = Bound::of(&t);
            for _ in 0..8 {
                let by = rng.point(0.4);
                let p: V3 = std::array::from_fn(|k| a[k] + by[k]);
                let (floor, measured) = (bound.floor(p), closest(p, &t).0);
                assert!(floor <= measured, "{t:?} from {p:?}: {floor} over {measured}");
                asked += 1;
                told += usize::from(floor > measured * 0.5);
            }
        }
        assert!(told * 10 > asked * 8, "{told} of {asked}");
        // nothing is told of a triangle without area, nor from numbers that are not
        let point = [[0.25; 3]; 3];
        assert_eq!(Bound::of(&point).floor([0.0; 3]), 0.0);
        let plain = [[0.0, 0.0, 0.0], [0.1, 0.0, 0.0], [0.0, 0.1, 0.0]];
        assert_eq!(Bound::of(&plain).floor([f32::NAN, 0.0, 0.0]), 0.0);
        assert_eq!(Bound::of(&plain).floor([f32::INFINITY, 0.0, 0.0]), 0.0);
        assert!(Bound::of(&plain).floor([0.5, 0.5, 0.5]) > 0.4);
    }

    /// A measure is the same with the triangles a point passes over as with
    /// every one of them measured (`Surface::probe` checks each of its
    /// measures here): dense and coarse surfaces, slivers, repeated
    /// triangles, a level off the box of the high level, with and without a
    /// texture.
    #[test]
    fn passing_over_far_triangles_changes_no_measure() {
        let soup = |rng: &mut Rng, count: usize, textured: bool| {
            let mut face = MeshFace::default();
            for (i, t) in shapes(rng, count).into_iter().enumerate() {
                for p in t {
                    face.positions.push(p);
                    if textured {
                        face.uvs.push([rng.next() * 3.0, rng.next() * 3.0]);
                    }
                }
                let base = (i * 3) as u16;
                face.indices.extend_from_slice(&[base, base + 1, base + 2]);
                if i % 7 == 0 {
                    // (the back of a double-sided shell)
                    face.indices.extend_from_slice(&[base, base + 2, base + 1]);
                }
            }
            face
        };
        let mut rng = Rng(11);
        let moved = |face: &MeshFace, by: V3, scale: f32| {
            let mut face = face.clone();
            for p in &mut face.positions {
                *p = std::array::from_fn(|k| p[k] * scale + by[k]);
            }
            face
        };
        for textured in [false, true] {
            let high = [sheet(60, 0.0), soup(&mut rng, 4000, textured), soup(&mut rng, 300, textured)];
            let levels = [
                vec![sheet(3, 0.01), soup(&mut rng, 40, textured), soup(&mut rng, 5, textured)],
                vec![sheet(60, 0.002), high[1].clone(), high[2].clone()],
                vec![moved(&high[0], [0.3, 0.0, 0.1], 1.0), moved(&high[1], [0.0, 0.4, 0.0], 1.5)],
                vec![moved(&high[0], [0.0, 0.0, 3.0], 4.0)],
            ];
            let reference = Reference::of(&high).unwrap();
            for level in &levels {
                let measured = reference.measure(level).unwrap();
                assert!(measured.shape.is_finite());
                // (one reference for several levels measures as one for each)
                assert_eq!(Some(measured), measure(level, &high));
                assert!(measure(&high, level).is_some());
            }
        }
    }
}
