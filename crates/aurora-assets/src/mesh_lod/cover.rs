//! What an outfit hides: of a set of posed parts (the faces of what an
//! avatar wears, where its skeleton puts them), the triangles no eye
//! outside reaches. [`enclosed`](super::enclosed) looks inside one mesh,
//! for what its own closed shells hold; this looks across meshes, at a
//! body under its clothes, and only measures: nothing is drawn from it.
//!
//! The eye of the versions without their hidden triangles stays outside
//! the sphere of what it looks at, so every line of sight is a straight
//! line through that sphere. The parts are drawn from directions spread
//! over the sphere, without perspective, into a depth buffer, and a
//! triangle is reached where one of its pixels is the nearest opaque
//! surface, as the renderer draws them: a face seen from behind hides
//! nothing and is not seen unless it is two-sided, and a face that is not
//! opaque hides nothing. A view only judges the triangles that face it
//! enough ([`FACING`]): nearly on edge, a triangle is thinner than a pixel
//! and so is its cover, and the pixel it falls in says nothing of it.
//!
//! It is a measure, not a proof. A triangle seen only between two of the
//! directions, through a gap narrower than a pixel, or only nearly on edge
//! (deep in a sleeve, more than five times the gap around the arm), is
//! counted hidden.
//! Each triangle is therefore given the depth it keeps under the nearest
//! opaque surface in the view that shows it best, and the counts are made
//! at several of these depths ([`MARGINS`]): what lies a hair under its
//! cover is told apart from what lies well under it.

use glam::Vec3;
use rayon::prelude::*;

/// Directions the parts are looked at from.
pub const VIEWS: usize = 256;
/// Pixels along a side of a view: about 2.5 mm each for an avatar.
pub const SIZE: usize = 1280;
/// The depths under its cover, in metres, a triangle is counted hidden
/// from: anything behind an opaque surface, then what a small change of
/// the pose would not bring out, then what lies deep.
pub const MARGINS: [f32; 3] = [0.001, 0.005, 0.02];
/// The least cosine between a triangle's normal and the direction to the
/// eye for a view to judge it (78 degrees off its normal at most).
const FACING: f32 = 0.2;
/// Twice the area, in square metres, under which a triangle has no
/// surface (two corners in one place, a line): it draws nothing, and its
/// depth in a view would be noise.
const FLAT: f32 = 1e-9;

/// A face of a mesh as posed: a triangle list over its vertices.
#[derive(Clone, Debug, Default)]
pub struct Part {
    pub positions: Vec<Vec3>,
    pub indices: Vec<u32>,
    /// Hides what lies behind it (neither blended nor masked).
    pub opaque: bool,
    /// Drawn from both sides.
    pub two_sided: bool,
}

/// The triangles of a part, and those hidden at each of [`MARGINS`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Hidden {
    pub triangles: u32,
    pub hidden: [u32; MARGINS.len()],
}

impl Hidden {
    pub fn add(&mut self, other: &Hidden) {
        self.triangles += other.triangles;
        for (sum, n) in self.hidden.iter_mut().zip(other.hidden) {
            *sum += n;
        }
    }
}

struct Tri {
    v: [u32; 3],
    /// Twice its area, in square metres.
    span: f32,
    opaque: bool,
    two_sided: bool,
}

/// Every part in one list of vertices and one of triangles; a triangle
/// that names a missing vertex or one without a place, or that has no
/// surface ([`FLAT`]), is left out (`None` in `slots`) and counted as seen.
struct Flat {
    vertices: Vec<Vec3>,
    triangles: Vec<Tri>,
    /// For each part, for each of its triangles, its place in `triangles`.
    slots: Vec<Vec<Option<u32>>>,
    centre: Vec3,
    radius: f32,
}

impl Flat {
    fn of(parts: &[Part]) -> Flat {
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        let mut slots = Vec::with_capacity(parts.len());
        let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for part in parts {
            let base = vertices.len() as u32;
            vertices.extend_from_slice(&part.positions);
            let usable = |i: u32| part.positions.get(i as usize).is_some_and(|p| p.is_finite());
            let list = part
                .indices
                .as_chunks::<3>()
                .0
                .iter()
                .map(|t| {
                    if !t.iter().all(|&i| usable(i)) {
                        return None;
                    }
                    let [a, b, c] = t.map(|i| part.positions[i as usize]);
                    let span = (b - a).cross(c - a).length();
                    if span < FLAT {
                        return None;
                    }
                    for p in [a, b, c] {
                        min = min.min(p);
                        max = max.max(p);
                    }
                    triangles.push(Tri {
                        v: [base + t[0], base + t[1], base + t[2]],
                        span,
                        opaque: part.opaque,
                        two_sided: part.two_sided,
                    });
                    Some(triangles.len() as u32 - 1)
                })
                .collect();
            slots.push(list);
        }
        let centre = if triangles.is_empty() { Vec3::ZERO } else { (min + max) * 0.5 };
        let radius = if triangles.is_empty() {
            1.0
        } else {
            ((max - min).length() * 0.5).max(1e-3) * 1.01
        };
        Flat {
            vertices,
            triangles,
            slots,
            centre,
            radius,
        }
    }
}

/// `n` directions spread evenly over the sphere (a Fibonacci spiral).
fn directions(n: usize) -> Vec<Vec3> {
    let golden = std::f32::consts::PI * (3.0 - 5f32.sqrt());
    (0..n)
        .map(|i| {
            let z = 1.0 - (2.0 * i as f32 + 1.0) / n as f32;
            let r = (1.0 - z * z).max(0.0).sqrt();
            let a = golden * i as f32;
            Vec3::new(r * a.cos(), r * a.sin(), z)
        })
        .collect()
}

/// What a worker keeps from a view to the next.
struct Work {
    /// The least depth of each triangle under its cover so far.
    depth: Vec<f32>,
    zbuf: Vec<f32>,
    /// The vertices in the view: pixel, pixel, depth.
    seen: Vec<[f32; 3]>,
}

/// Twice the signed area of a triangle in a view, in pixels: negative when
/// it faces the eye (the eye looks along the third axis, and the two first
/// turn about it).
#[inline]
fn area2(a: &[f32; 3], b: &[f32; 3], c: &[f32; 3]) -> f32 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// How the depth of a triangle of area `area` ([`area2`], not zero)
/// changes over the view: by pixel across, by pixel down.
#[inline]
fn slopes(a: &[f32; 3], b: &[f32; 3], c: &[f32; 3], area: f32) -> (f32, f32) {
    (
        ((b[2] - a[2]) * (c[1] - a[1]) - (c[2] - a[2]) * (b[1] - a[1])) / area,
        ((c[2] - a[2]) * (b[0] - a[0]) - (b[2] - a[2]) * (c[0] - a[0])) / area,
    )
}

/// A row of the pixels whose centres a triangle covers: the first of its
/// pixels in the buffer, how many, and the triangle's depth along it (at
/// pixel `x` of the row, `start + slope * x`, kept within `depths`).
struct Row {
    first: usize,
    count: usize,
    start: f32,
    slope: f32,
    depths: (f32, f32),
}

impl Row {
    #[inline]
    fn depth(&self, x: usize) -> f32 {
        (self.start + self.slope * x as f32).clamp(self.depths.0, self.depths.1)
    }
}

/// The rows of pixels whose centres a triangle of area `area` covers
/// ([`area2`], not zero); false when it covers none. Two triangles that
/// share an edge leave no pixel between them: where the edge crosses a
/// row is worked out from its ends in the same order for both.
#[inline]
fn rows(a: &[f32; 3], b: &[f32; 3], c: &[f32; 3], area: f32, size: usize, mut each: impl FnMut(&Row)) -> bool {
    let last = size as f32 - 1.0;
    let y0 = (a[1].min(b[1]).min(c[1]) - 0.5).ceil().max(0.0);
    let y1 = (a[1].max(b[1]).max(c[1]) - 0.5).floor().min(last);
    if y0 > y1 {
        return false;
    }
    // the depth over the view: a plane
    let (slope_x, slope_y) = slopes(a, b, c, area);
    let depths = (a[2].min(b[2]).min(c[2]), a[2].max(b[2]).max(c[2]));
    // (each edge from its lower end)
    let edge = |p: &[f32; 3], q: &[f32; 3]| if (p[1], p[0]) <= (q[1], q[0]) { (*p, *q) } else { (*q, *p) };
    let edges = [edge(a, b), edge(b, c), edge(c, a)];
    let mut any = false;
    for y in y0 as usize..=y1 as usize {
        let py = y as f32 + 0.5;
        let (mut left, mut right) = (f32::INFINITY, f32::NEG_INFINITY);
        for (p, q) in &edges {
            // (an edge along the row: its ends are those of the two others)
            if py < p[1] || py > q[1] || p[1] == q[1] {
                continue;
            }
            let x = p[0] + (py - p[1]) * (q[0] - p[0]) / (q[1] - p[1]);
            left = left.min(x);
            right = right.max(x);
        }
        let x0 = (left - 0.5).ceil().max(0.0);
        let x1 = (right - 0.5).floor().min(last);
        if x0 > x1 || left > right {
            continue;
        }
        any = true;
        let x0 = x0 as usize;
        each(&Row {
            first: y * size + x0,
            count: x1 as usize - x0 + 1,
            // (the depth at the centre of pixel `x0`, then a slope a pixel)
            start: a[2] + slope_y * (py - a[1]) + slope_x * (x0 as f32 + 0.5 - a[0]),
            slope: slope_x,
            depths,
        });
    }
    any
}

/// One view along `dir`: the depth of the opaque faces drawn, then the
/// depth each triangle keeps under them, the least of it and of what the
/// earlier views gave.
fn view(flat: &Flat, dir: Vec3, size: usize, work: &mut Work) {
    let u = dir.any_orthonormal_vector();
    let v = dir.cross(u);
    let scale = size as f32 / (2.0 * flat.radius);
    work.seen.clear();
    work.seen.extend(flat.vertices.iter().map(|p| {
        let p = *p - flat.centre;
        [(p.dot(u) + flat.radius) * scale, (p.dot(v) + flat.radius) * scale, p.dot(dir)]
    }));
    work.zbuf.clear();
    work.zbuf.resize(size * size, f32::INFINITY);
    let corners = |t: &Tri| (work.seen[t.v[0] as usize], work.seen[t.v[1] as usize], work.seen[t.v[2] as usize]);
    // (a triangle on edge, or without a place in this view, draws nothing)
    let drawn = |t: &Tri, area: f32| area.abs() > 1e-6 && area.is_finite() && (area < 0.0 || t.two_sided);
    // (its area in the view over its own: the cosine of how it faces)
    let judged = |t: &Tri, area: f32| drawn(t, area) && area.abs() >= FACING * t.span * scale * scale;
    for t in flat.triangles.iter().filter(|t| t.opaque) {
        let (a, b, c) = corners(t);
        let area = area2(&a, &b, &c);
        if drawn(t, area) {
            let zbuf = &mut work.zbuf;
            rows(&a, &b, &c, area, size, |row| {
                for (x, nearest) in zbuf[row.first..row.first + row.count].iter_mut().enumerate() {
                    let z = row.depth(x);
                    if z < *nearest {
                        *nearest = z;
                    }
                }
            });
        }
    }
    for (t, least) in flat.triangles.iter().zip(work.depth.iter_mut()) {
        // (seen already: no view takes it back)
        if *least <= 0.0 {
            continue;
        }
        let (a, b, c) = corners(t);
        let area = area2(&a, &b, &c);
        if !judged(t, area) {
            continue;
        }
        let zbuf = &work.zbuf;
        let mut under = f32::INFINITY;
        let covered = rows(&a, &b, &c, area, size, |row| {
            for (x, nearest) in zbuf[row.first..row.first + row.count].iter().enumerate() {
                under = under.min(row.depth(x) - nearest);
            }
        });
        if !covered {
            // thinner than a pixel: the pixel of its middle, where its
            // plane goes on (the surface it belongs to does), so that both
            // depths are read along the same line of sight
            let (x, y) = ((a[0] + b[0] + c[0]) / 3.0, (a[1] + b[1] + c[1]) / 3.0);
            if x >= 0.0 && y >= 0.0 && (x as usize) < size && (y as usize) < size {
                let (slope_x, slope_y) = slopes(&a, &b, &c, area);
                let (px, py) = (x.floor() + 0.5, y.floor() + 0.5);
                let depth = a[2] + slope_x * (px - a[0]) + slope_y * (py - a[1]);
                under = depth - zbuf[y as usize * size + x as usize];
            }
        }
        // (nothing opaque there at all: seen)
        if under < *least || under.is_nan() {
            *least = if under.is_nan() { 0.0 } else { under.max(0.0) };
        }
    }
}

/// For each part, for each of its triangles, the depth in metres it keeps
/// under the nearest opaque surface in the one of `views` directions that
/// shows it best, each view `size` pixels a side: 0 when an eye reaches
/// it.
pub fn depths(parts: &[Part], views: usize, size: usize) -> Vec<Vec<f32>> {
    let flat = Flat::of(parts);
    let (views, size) = (views.max(1), size.clamp(1, 4096));
    let count = flat.triangles.len();
    let fresh = || Work {
        depth: vec![f32::INFINITY; count],
        zbuf: Vec::new(),
        seen: Vec::new(),
    };
    let least = directions(views)
        .into_par_iter()
        .fold(fresh, |mut work, dir| {
            view(&flat, dir, size, &mut work);
            work
        })
        .map(|work| work.depth)
        .reduce(
            || vec![f32::INFINITY; count],
            |mut a, b| {
                for (a, b) in a.iter_mut().zip(b) {
                    *a = a.min(b);
                }
                a
            },
        );
    flat.slots
        .iter()
        .map(|list| {
            list.iter()
                // (a triangle no view draws has no surface: not counted)
                .map(|slot| slot.map(|t| least[t as usize]).filter(|d| d.is_finite()).unwrap_or(0.0))
                .collect()
        })
        .collect()
}

/// For each part, its triangles and those no eye reaches, at each of
/// [`MARGINS`] ([`depths`]).
pub fn hidden(parts: &[Part], views: usize, size: usize) -> Vec<Hidden> {
    depths(parts, views, size)
        .iter()
        .map(|list| {
            let mut h = Hidden {
                triangles: list.len() as u32,
                hidden: [0; MARGINS.len()],
            };
            for &depth in list {
                for (count, margin) in h.hidden.iter_mut().zip(MARGINS) {
                    *count += u32::from(depth > margin);
                }
            }
            h
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_VIEWS: usize = 96;
    const TEST_SIZE: usize = 256;

    /// A box of `size` around `centre`, its 12 triangles turned outwards
    /// (or inwards), the two of its top last; `open` leaves the top out.
    fn cube(centre: Vec3, size: f32, outwards: bool, open: bool) -> Part {
        let corner = |i: u32| centre + (Vec3::new((i & 1) as f32, (i >> 1 & 1) as f32, (i >> 2 & 1) as f32) - 0.5) * size;
        // counter-clockwise seen from outside
        let quads = [[0, 4, 6, 2], [1, 3, 7, 5], [0, 1, 5, 4], [2, 6, 7, 3], [0, 2, 3, 1], [4, 5, 7, 6]];
        let mut indices = Vec::new();
        for q in quads.iter().take(if open { 5 } else { 6 }) {
            for t in [[q[0], q[1], q[2]], [q[0], q[2], q[3]]] {
                indices.extend(if outwards { t } else { [t[0], t[2], t[1]] });
            }
        }
        Part {
            positions: (0..8).map(corner).collect(),
            indices,
            opaque: true,
            two_sided: false,
        }
    }

    fn counts(parts: &[Part]) -> Vec<Hidden> {
        hidden(parts, TEST_VIEWS, TEST_SIZE)
    }

    #[test]
    fn a_box_inside_an_opaque_box_is_hidden_and_the_outer_one_seen() {
        let parts = [cube(Vec3::ZERO, 1.0, true, false), cube(Vec3::ZERO, 0.2, true, false)];
        let found = counts(&parts);
        assert_eq!(
            found[0],
            Hidden {
                triangles: 12,
                hidden: [0; 3]
            }
        );
        assert_eq!(
            found[1],
            Hidden {
                triangles: 12,
                hidden: [12; 3]
            }
        );
        // (0.4 m under the nearest wall, seen straight on)
        let depths = depths(&parts, TEST_VIEWS, TEST_SIZE);
        assert!(depths[1].iter().all(|d| (0.39..0.75).contains(d)), "{:?}", depths[1]);
    }

    #[test]
    fn a_face_that_is_not_opaque_hides_nothing() {
        let mut glass = cube(Vec3::ZERO, 1.0, true, false);
        glass.opaque = false;
        let found = counts(&[glass, cube(Vec3::ZERO, 0.2, true, false)]);
        assert_eq!(found[0].hidden, [0; 3]);
        assert_eq!(found[1].hidden, [0; 3]);
    }

    #[test]
    fn a_face_seen_from_behind_hides_nothing_unless_it_is_two_sided() {
        // the outer box turned inwards: from outside its walls are seen
        // from behind, and show what they hold
        let inwards = cube(Vec3::ZERO, 1.0, false, false);
        let found = counts(&[inwards.clone(), cube(Vec3::ZERO, 0.2, true, false)]);
        assert_eq!(found[1].hidden, [0; 3]);
        // (each wall is seen from the other side of the box, past the
        // small one)
        assert_eq!(found[0].hidden, [0; 3]);
        let both = Part {
            two_sided: true,
            ..inwards
        };
        let found = counts(&[both, cube(Vec3::ZERO, 0.2, true, false)]);
        assert_eq!(found[0].hidden, [0; 3]);
        assert_eq!(found[1].hidden, [12; 3]);
    }

    #[test]
    fn an_open_box_shows_what_the_opening_looks_at() {
        let parts = [cube(Vec3::ZERO, 1.0, true, true), cube(Vec3::ZERO, 0.2, true, false)];
        let depths = depths(&parts, TEST_VIEWS, TEST_SIZE);
        // the top of the small box, under the opening
        assert_eq!(depths[1][10..12], [0.0, 0.0]);
        // its bottom looks at the floor of the large one
        assert!(depths[1][8] > 0.3 && depths[1][9] > 0.3, "{:?}", depths[1]);
        assert_eq!(depths[0].len(), 10);
    }

    #[test]
    fn a_layer_just_under_another_is_counted_by_its_depth() {
        let sheet = |z: f32, half: f32, two_sided: bool| Part {
            positions: vec![
                Vec3::new(-half, -half, z),
                Vec3::new(half, -half, z),
                Vec3::new(half, half, z),
                Vec3::new(-half, half, z),
            ],
            // turned upwards
            indices: vec![0, 1, 2, 0, 2, 3],
            opaque: true,
            two_sided,
        };
        // a skin 3 mm under a cloth that also closes it from below
        let found = counts(&[sheet(0.0, 0.5, true), sheet(-0.003, 0.1, false)]);
        assert_eq!(found[0].hidden, [0; 3]);
        assert_eq!(
            found[1],
            Hidden {
                triangles: 2,
                hidden: [2, 0, 0]
            }
        );
        // 3 cm under it
        let found = counts(&[sheet(0.0, 0.5, true), sheet(-0.03, 0.1, false)]);
        assert_eq!(found[1].hidden, [2, 2, 2]);
    }

    /// A ball of `radius`, `rings` by `2 * rings` quads, turned outwards:
    /// thin triangles at its poles.
    fn ball(radius: f32, rings: u32) -> Part {
        let around = 2 * rings;
        let mut positions = Vec::new();
        for i in 0..=rings {
            let polar = std::f32::consts::PI * i as f32 / rings as f32;
            for j in 0..around {
                let turn = std::f32::consts::TAU * j as f32 / around as f32;
                positions.push(Vec3::new(polar.sin() * turn.cos(), polar.sin() * turn.sin(), polar.cos()) * radius);
            }
        }
        let mut indices = Vec::new();
        for i in 0..rings {
            for j in 0..around {
                let (a, b) = (i * around + j, i * around + (j + 1) % around);
                let (c, d) = (a + around, b + around);
                indices.extend([a, c, d, a, d, b]);
            }
        }
        Part {
            positions,
            indices,
            opaque: true,
            two_sided: false,
        }
    }

    #[test]
    fn a_body_under_a_cloth_is_hidden_by_how_deep_it_lies() {
        let cloth = ball(0.5, 48);
        let count = cloth.indices.len() as u32 / 3;
        // the triangles at a pole have two corners in one place: no
        // surface, not counted
        let flat = 2 * 2 * 48;
        // 3 mm under the cloth: hidden, but not deep
        let found = counts(&[cloth.clone(), ball(0.497, 48)]);
        assert_eq!(
            found[0],
            Hidden {
                triangles: count,
                hidden: [0; 3]
            }
        );
        assert_eq!(
            found[1],
            Hidden {
                triangles: count,
                hidden: [count - flat, 0, 0]
            }
        );
        // 5 cm under it
        let found = counts(&[cloth.clone(), ball(0.45, 48)]);
        assert_eq!(found[1].hidden, [count - flat; 3]);
        // the cloth turned to lace: seen through
        let lace = Part { opaque: false, ..cloth };
        assert_eq!(counts(&[lace, ball(0.45, 48)])[1].hidden, [0; 3]);
    }

    /// Not a check: the time of a measure the size of an avatar's
    /// (`cargo test --workspace the_time_of_a_measure -- --ignored --nocapture`).
    #[test]
    #[ignore = "a timing, a few seconds"]
    fn the_time_of_a_measure() {
        // a body of 400,000 triangles under 3 layers of 100,000 each
        let dense = vec![ball(0.9, 316), ball(0.91, 158), ball(0.93, 158), ball(0.95, 158)];
        let start = std::time::Instant::now();
        let found = hidden(&dense, VIEWS, SIZE);
        eprintln!("dense: {:?} in {:.2} s", found, start.elapsed().as_secs_f32());
        // large panels one behind the other: every pixel 60 times
        let panels: Vec<Part> = (0..30).map(|i| cube(Vec3::ZERO, 1.0 - 0.02 * i as f32, true, false)).collect();
        let start = std::time::Instant::now();
        let found = hidden(&panels, VIEWS, SIZE);
        eprintln!("panels: {:?} in {:.2} s", &found[..3], start.elapsed().as_secs_f32());
    }

    #[test]
    fn unusable_triangles_are_counted_as_seen() {
        let mut inner = cube(Vec3::ZERO, 0.2, true, false);
        inner.positions[7] = Vec3::new(f32::NAN, 0.0, 0.0);
        inner.indices.extend([0, 1, 99]);
        let found = counts(&[cube(Vec3::ZERO, 1.0, true, false), inner]);
        // (corner 7 belongs to 6 of its triangles)
        assert_eq!(
            found[1],
            Hidden {
                triangles: 13,
                hidden: [6; 3]
            }
        );
        assert!(counts(&[]).is_empty());
        assert_eq!(counts(&[Part::default()]), [Hidden::default()]);
    }

    #[test]
    fn the_directions_are_spread_over_the_sphere() {
        let dirs = directions(256);
        assert!(dirs.iter().all(|d| (d.length() - 1.0).abs() < 1e-4));
        let sum: Vec3 = dirs.iter().sum();
        assert!(sum.length() < 1.0, "{sum:?}");
        // no direction far from one of them: about 7 degrees apart
        let probe = Vec3::new(0.3, -0.5, 0.81).normalize();
        let nearest = dirs.iter().map(|d| d.dot(probe)).fold(-1.0, f32::max);
        assert!(nearest > 0.99, "{nearest}");
    }
}
