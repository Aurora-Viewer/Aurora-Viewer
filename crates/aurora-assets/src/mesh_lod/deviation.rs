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

/// Squared distance from `p` to triangle `t` (the closest point by its
/// Voronoi regions: Ericson, Real-Time Collision Detection, 5.1.5).
fn distance2(p: V3, t: &[V3; 3]) -> f32 {
    let [a, b, c] = *t;
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    let closest = 'found: {
        if d1 <= 0.0 && d2 <= 0.0 {
            break 'found a;
        }
        let bp = sub(p, b);
        let (d3, d4) = (dot(ab, bp), dot(ac, bp));
        if d3 >= 0.0 && d4 <= d3 {
            break 'found b;
        }
        let vc = d1 * d4 - d3 * d2;
        if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
            break 'found mix(a, ab, ac, d1 / (d1 - d3).max(f32::MIN_POSITIVE), 0.0);
        }
        let cp = sub(p, c);
        let (d5, d6) = (dot(ab, cp), dot(ac, cp));
        if d6 >= 0.0 && d5 <= d6 {
            break 'found c;
        }
        let vb = d5 * d2 - d1 * d6;
        if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
            break 'found mix(a, ab, ac, 0.0, d2 / (d2 - d6).max(f32::MIN_POSITIVE));
        }
        let va = d3 * d6 - d5 * d4;
        if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
            let w = (d4 - d3) / ((d4 - d3) + (d5 - d6)).max(f32::MIN_POSITIVE);
            break 'found mix(a, ab, ac, 1.0 - w, w);
        }
        let sum = va + vb + vc;
        if sum.abs() <= f32::MIN_POSITIVE {
            // (a sliver: one of its corners is as close as anything)
            break 'found a;
        }
        mix(a, ab, ac, vb / sum, vc / sum)
    };
    let d = sub(p, closest);
    dot(d, d)
}

/// The triangles of a surface, in the frame of the high level: its box
/// centred on the origin, its largest dimension 1.
struct Surface {
    triangles: Vec<[V3; 3]>,
    /// The triangles of each cell: `cells[starts[c]..starts[c + 1]]`.
    starts: Vec<u32>,
    cells: Vec<u32>,
}

/// The frame of the high level: the creator's proportions, the centre of
/// the box and the inverse of its largest dimension (as the simplifier).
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
    fn build(faces: &[MeshFace], frame: &Frame) -> Option<Surface> {
        let mut triangles = Vec::new();
        for f in faces {
            for t in f.indices.as_chunks::<3>().0 {
                let corner = |i: u16| f.positions.get(usize::from(i)).map(|p| frame.point(*p));
                let (Some(a), Some(b), Some(c)) = (corner(t[0]), corner(t[1]), corner(t[2])) else {
                    continue;
                };
                if [a, b, c].iter().flatten().all(|v| v.is_finite()) {
                    triangles.push([a, b, c]);
                }
            }
        }
        // the cells the box of each triangle touches: counted, then filled
        let range = |t: &[V3; 3], k: usize| {
            let (lo, hi) = t
                .iter()
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), p| (lo.min(p[k]), hi.max(p[k])));
            cell(lo)..=cell(hi)
        };
        let index = |x: i32, y: i32, z: i32| (x as usize * GRID + y as usize) * GRID + z as usize;
        let mut starts = vec![0u32; GRID * GRID * GRID + 1];
        let mut entries = 0usize;
        for t in &triangles {
            for x in range(t, 0) {
                for y in range(t, 1) {
                    for z in range(t, 2) {
                        starts[index(x, y, z) + 1] += 1;
                        entries += 1;
                    }
                }
            }
            if entries > MAX_ENTRIES {
                return None;
            }
        }
        for c in 1..starts.len() {
            starts[c] += starts[c - 1];
        }
        let mut next = starts.clone();
        let mut cells = vec![0u32; entries];
        for (i, t) in triangles.iter().enumerate() {
            for x in range(t, 0) {
                for y in range(t, 1) {
                    for z in range(t, 2) {
                        let slot = &mut next[index(x, y, z)];
                        cells[*slot as usize] = i as u32;
                        *slot += 1;
                    }
                }
            }
        }
        Some(Surface { triangles, starts, cells })
    }

    /// Distance from `p` to the surface, `REACH` cells at most.
    fn distance(&self, p: V3) -> f32 {
        let size = cell_size();
        let far = REACH as f32 * size;
        let at = [cell(p[0]), cell(p[1]), cell(p[2])];
        let mut best = far * far;
        let grid = GRID as i32;
        for ring in 0..=REACH {
            // what is not looked at yet is at least `ring` cells away, less
            // what `p` stands off the grid
            let reached = (ring - 1).max(0) as f32 * size;
            if best <= reached * reached {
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
                        for &t in &self.cells[self.starts[c] as usize..self.starts[c + 1] as usize] {
                            best = best.min(distance2(p, &self.triangles[t as usize]));
                        }
                    }
                }
            }
        }
        best.sqrt().min(far)
    }

    /// `SAMPLES` points spread over the surface by area.
    fn samples(&self) -> Vec<V3> {
        let areas: Vec<f32> = self
            .triangles
            .iter()
            .map(|[a, b, c]| {
                let n = cross(sub(*b, *a), sub(*c, *a));
                let area = dot(n, n).sqrt() * 0.5;
                if area.is_finite() { area } else { 0.0 }
            })
            .collect();
        let total: f32 = areas.iter().sum();
        if total <= 0.0 || !total.is_finite() {
            // (no area at all: its corners stand for it)
            return self.triangles.iter().take(SAMPLES).map(|t| t[0]).collect();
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
            let [a, b, c] = self.triangles[i];
            out.push(mix(a, sub(b, a), sub(c, a), u, v));
        }
        out
    }

    /// Mean distance from this surface to `other`.
    fn mean_to(&self, other: &Surface) -> f32 {
        let samples = self.samples();
        samples.iter().map(|p| other.distance(*p)).sum::<f32>() / samples.len().max(1) as f32
    }
}

/// The mean distance between the surfaces of `level` and of the `high`
/// level it stands for, the larger of the two ways, as a fraction of the
/// largest dimension of `high`. Distances count up to `REACH` cells: a
/// level with nothing to draw is that far. None when there is no measure
/// (no high level to compare with, a surface too large for the grid).
pub fn deviation(level: &[MeshFace], high: &[MeshFace]) -> Option<f32> {
    let frame = Frame::of(high)?;
    let high = Surface::build(high, &frame).filter(|s| !s.triangles.is_empty())?;
    let level = Surface::build(level, &frame)?;
    if level.triangles.is_empty() {
        return Some(REACH as f32 * cell_size());
    }
    Some(level.mean_to(&high).max(high.mean_to(&level)))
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
    fn the_distance_to_a_triangle_is_exact() {
        let t = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
        let near = |p: V3, d: f32| assert!((distance2(p, &t).sqrt() - d).abs() < 1e-6, "{p:?}");
        near([0.25, 0.25, 0.5], 0.5); // over the inside
        near([0.25, 0.25, 0.0], 0.0);
        near([-1.0, -1.0, 0.0], 2f32.sqrt()); // a corner
        near([2.0, 0.0, 0.0], 1.0);
        near([0.5, -1.0, 0.0], 1.0); // an edge
        near([1.0, 1.0, 0.0], 0.5f32.sqrt()); // the long edge
        // a triangle without area is a point or a segment
        let flat = [[0.0; 3], [0.0; 3], [0.0; 3]];
        assert!((distance2([0.0, 3.0, 4.0], &flat).sqrt() - 5.0).abs() < 1e-6);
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
}
