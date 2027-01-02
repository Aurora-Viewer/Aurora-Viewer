//! The triangles of a picking face in a bounding volume hierarchy, for the
//! hover search, the foot placement and every other `face_hit_in` mode
//! (picking.rs).
//!
//! `pick::ray_faces` tests every triangle of an object once the ray meets
//! its box: 20,000 to 100,000 for a mesh body, a building or a landscape,
//! 0.1 to 0.5 ms each time. A click pays it once. The hover search pays it
//! again whenever the cursor moves or something moves near its ray, which
//! among dancing avatars is every frame, and the ray meets the same large
//! objects each time.
//!
//! The hierarchy gives the same distance as testing every triangle (the
//! same arithmetic on the triangles it does not rule out, and it only
//! rules out those whose box the ray misses or meets farther than the
//! nearest hit), a few dozen triangles tested instead of all. It is built
//! by a background job when a ray meets a large face and the pool has
//! room ([`PickAccel::for_ray`]). Until it is there, every triangle is
//! tested as before. A click over a many-triangle build pays it again
//! per candidate until then, which is why the click searches
//! go through the hierarchies too; the tests below compare them with
//! testing every triangle.
//!
//! A built hierarchy keeps its nodes and triangle order (about
//! 20 bytes per triangle) for its geometry's lifetime; living inside
//! the geometry-cache entry, that retention is bounded by the same
//! eviction as the triangles themselves.

use super::{GpuGeom, jobs::Jobs};
use crate::media::pick::{TriangleHit, ray_triangle};
use glam::Vec3;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

/// Faces with fewer triangles are tested one by one: the hierarchy would
/// save less than it costs to build and keep.
pub const MIN_TRIANGLES: usize = 512;

/// Triangles of a leaf at most (more when they cannot be told apart).
const LEAF: usize = 4;

#[derive(Clone, Copy, Debug)]
struct Node {
    min: Vec3,
    max: Vec3,
    /// Leaf: its first triangle in `order`. Inner node: its first child
    /// (the second follows it).
    first: u32,
    /// Triangles of a leaf; [`INNER`] for an inner node.
    count: u32,
}

/// `Node::count` of an inner node.
const INNER: u32 = u32::MAX;

/// Bounding volume hierarchy over the triangles of one face.
#[derive(Debug)]
pub struct Accel {
    nodes: Vec<Node>,
    /// Triangle numbers (index / 3), leaf by leaf.
    order: Vec<u32>,
    /// Largest side of the root box.
    extent: f32,
}

impl Accel {
    /// Over the triangles of `indices` whose three positions exist (the
    /// others are never hit).
    pub fn build(positions: &[[f32; 3]], indices: &[u16]) -> Accel {
        struct Tri {
            number: u32,
            min: Vec3,
            max: Vec3,
            center: Vec3,
        }
        let mut tris: Vec<Tri> = indices
            .as_chunks::<3>()
            .0
            .iter()
            .enumerate()
            .filter_map(|(number, t)| {
                let p = |i: u16| positions.get(i as usize).map(|p| Vec3::from_array(*p));
                let (p0, p1, p2) = (p(t[0])?, p(t[1])?, p(t[2])?);
                let (min, max) = (p0.min(p1).min(p2), p0.max(p1).max(p2));
                Some(Tri {
                    number: number as u32,
                    min,
                    max,
                    center: (min + max) * 0.5,
                })
            })
            .collect();
        let bounds = |tris: &[Tri]| {
            tris.iter()
                .fold((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), |(lo, hi), t| {
                    (lo.min(t.min), hi.max(t.max))
                })
        };
        let (min, max) = if tris.is_empty() { (Vec3::ZERO, Vec3::ZERO) } else { bounds(&tris) };
        let mut nodes = vec![Node {
            min,
            max,
            first: 0,
            count: tris.len() as u32,
        }];
        // (node, its triangles as a range of `tris`)
        let mut todo = vec![(0usize, 0usize, tris.len())];
        while let Some((node, start, end)) = todo.pop() {
            let slice = &mut tris[start..end];
            if slice.len() <= LEAF {
                continue;
            }
            let (lo, hi) = slice
                .iter()
                .fold((Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)), |(lo, hi), t| {
                    (lo.min(t.center), hi.max(t.center))
                });
            let spread = hi - lo;
            let axis = if spread.x >= spread.y && spread.x >= spread.z {
                0
            } else if spread.y >= spread.z {
                1
            } else {
                2
            };
            // (all at the same place: nothing to tell them apart by)
            if spread[axis].partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
                continue;
            }
            let half = slice.len() / 2;
            slice.select_nth_unstable_by(half, |a, b| a.center[axis].total_cmp(&b.center[axis]));
            let mid = start + half;
            let first = nodes.len();
            for (s, e) in [(start, mid), (mid, end)] {
                let (min, max) = bounds(&tris[s..e]);
                todo.push((nodes.len(), s, e));
                nodes.push(Node {
                    min,
                    max,
                    first: s as u32,
                    count: (e - s) as u32,
                });
            }
            nodes[node].first = first as u32;
            nodes[node].count = INNER;
        }
        Accel {
            nodes,
            order: tris.iter().map(|t| t.number).collect(),
            extent: (max - min).max_element(),
        }
    }

    /// The distance of the nearest triangle the ray `o + t d` (object
    /// space) meets nearer than `best`, or `best`: what testing every
    /// triangle of `indices` in turn gives, with the same back-face policy.
    pub fn nearest(&self, positions: &[[f32; 3]], indices: &[u16], o: Vec3, d: Vec3, two_sided: bool, best: f32) -> f32 {
        self.nearest_filtered(positions, indices, o, d, two_sided, best, |_, _| true)
    }

    /// Reject texture holes without pruning the triangles behind them,
    /// including folds of the same face. Used by the left-click hover.
    #[allow(clippy::too_many_arguments)]
    pub fn nearest_filtered(
        &self,
        positions: &[[f32; 3]],
        indices: &[u16],
        o: Vec3,
        d: Vec3,
        two_sided: bool,
        best: f32,
        accepts: impl Fn([u16; 3], &TriangleHit) -> bool,
    ) -> f32 {
        self.search_filtered(positions, indices, o, d, two_sided, best, accepts)
            .map_or(best, |(hit, _)| hit.t)
    }

    /// The nearest triangle the ray `o + t d` (object space) meets
    /// nearer than `best`, with its hit and indices: `nearest_filtered`
    /// without a filter, keeping the hit (the support traces and the
    /// other `face_hit_in` modes need its barycentric coordinates for
    /// the uv and the normal).
    pub fn nearest_hit(
        &self,
        positions: &[[f32; 3]],
        indices: &[u16],
        o: Vec3,
        d: Vec3,
        two_sided: bool,
        best: f32,
    ) -> Option<(TriangleHit, [u16; 3])> {
        self.nearest_hit_filtered(positions, indices, o, d, two_sided, best, |_, _| true)
    }

    /// `nearest_hit` keeping only hits `accepts` takes: a rejected hit
    /// tightens nothing, so the search goes on behind it, including
    /// folds of the same face (as `nearest_filtered` and the full
    /// search's filter do).
    #[allow(clippy::too_many_arguments)]
    pub fn nearest_hit_filtered(
        &self,
        positions: &[[f32; 3]],
        indices: &[u16],
        o: Vec3,
        d: Vec3,
        two_sided: bool,
        best: f32,
        accepts: impl Fn([u16; 3], &TriangleHit) -> bool,
    ) -> Option<(TriangleHit, [u16; 3])> {
        self.search_filtered(positions, indices, o, d, two_sided, best, accepts)
    }

    /// The shared hierarchy walk behind `nearest_filtered` and
    /// `nearest_hit_filtered`: each node's box is tested once, when its
    /// parent is expanded (the root's on entry), and the entry distance
    /// travels with the node on the stack, so a pop only compares it
    /// with the bound the walk has since tightened. Children are pushed
    /// far-first so the nearer one is visited first and its hit prunes
    /// the farther side; a hit `accepts` rejects tightens nothing, so
    /// the search continues behind it, folds included. Of two triangles
    /// at the same distance the earlier in the face wins (by number, so
    /// the visit order cannot change the winner, and a node entered
    /// exactly at the bound is still visited).
    #[allow(clippy::too_many_arguments)]
    fn search_filtered<A: Fn([u16; 3], &TriangleHit) -> bool>(
        &self,
        positions: &[[f32; 3]],
        indices: &[u16],
        o: Vec3,
        d: Vec3,
        two_sided: bool,
        best: f32,
        accepts: A,
    ) -> Option<(TriangleHit, [u16; 3])> {
        // The triangle test accepts a ray that passes a hair outside a
        // triangle, by rounding: up to about 1e-6 of the distances it
        // handles. The boxes are widened by a hundred times that, so that a
        // triangle it would accept is never ruled out by its box.
        let pad = 1e-4 * (o.abs().max_element() + self.extent);
        let inv = d.recip();
        let (root_entry, _) = Self::ray_interval(self.nodes.first()?, o, d, inv, pad)?;
        if root_entry > best {
            return None;
        }
        let mut stack = [(0u32, root_entry); 64];
        let mut top = 1;
        let mut bound = best;
        // of two triangles at the same distance the earlier in the
        // face wins, as in the full search (a finite bound from an
        // earlier face keeps its hit: no ordinal is below 0)
        let mut best_number = if best.is_finite() { 0 } else { u32::MAX };
        let mut found: Option<(TriangleHit, [u16; 3])> = None;
        while top > 0 {
            top -= 1;
            let (index, entry) = stack[top];
            if entry > bound {
                continue;
            }
            let Some(node) = self.nodes.get(index as usize).copied() else {
                continue;
            };
            if node.count == INNER {
                // (the depth is bounded: a node holds half its parent's
                // triangles)
                if top + 2 <= stack.len() {
                    let mut children = [(0u32, f32::MAX); 2];
                    let mut count = 0;
                    for child in [node.first, node.first + 1] {
                        let Some(child_node) = self.nodes.get(child as usize) else {
                            continue;
                        };
                        let Some((child_entry, _)) = Self::ray_interval(child_node, o, d, inv, pad) else {
                            continue;
                        };
                        if child_entry > bound {
                            continue;
                        }
                        children[count] = (child, child_entry);
                        count += 1;
                    }
                    // far first, so the nearer child pops first (the
                    // first child wins an equal entry, as before)
                    if count == 2 && children[0].1 > children[1].1 {
                        children.swap(0, 1);
                    }
                    for &(child, child_entry) in children[..count].iter().rev() {
                        stack[top] = (child, child_entry);
                        top += 1;
                    }
                }
                continue;
            }
            let leaf = self.order.get(node.first as usize..(node.first + node.count) as usize);
            for &number in leaf.unwrap_or_default() {
                let Some(t) = indices.get(number as usize * 3..number as usize * 3 + 3) else {
                    continue;
                };
                let p = |i: u16| positions.get(i as usize).map(|p| Vec3::from_array(*p));
                let (Some(p0), Some(p1), Some(p2)) = (p(t[0]), p(t[1]), p(t[2])) else {
                    continue;
                };
                if let Some(hit) = ray_triangle(o, d, p0, p1, p2, two_sided)
                    && hit.t > 0.0
                    && (hit.t < bound || (hit.t == bound && number < best_number))
                    && accepts([t[0], t[1], t[2]], &hit)
                {
                    bound = hit.t;
                    best_number = number;
                    found = Some((hit, [t[0], t[1], t[2]]));
                }
            }
        }
        found
    }

    /// The interval `(entry, exit)` of the ray `o + t d` through `node`'s
    /// box widened by `pad`, entry clamped at 0; `None` when the ray
    /// misses the box (outside a slab its direction is parallel to, or
    /// the box entirely behind it).
    fn ray_interval(node: &Node, o: Vec3, d: Vec3, inv: Vec3, pad: f32) -> Option<(f32, f32)> {
        let (mut near, mut far) = (0.0f32, f32::INFINITY);
        for axis in 0..3 {
            let (lo, hi) = (node.min[axis] - pad, node.max[axis] + pad);
            if d[axis] == 0.0 {
                if o[axis] < lo || o[axis] > hi {
                    return None;
                }
            } else {
                let (a, b) = ((lo - o[axis]) * inv[axis], (hi - o[axis]) * inv[axis]);
                near = near.max(a.min(b));
                far = far.min(a.max(b));
            }
        }
        (far >= near).then_some((near, far))
    }

    /// Where the segment `o + t d`, `t0 < t < t1` (object space), crosses
    /// triangles, into `out` (`t`, in no order): what testing every
    /// triangle of `indices` in turn finds (sound occlusion,
    /// scene/sound_occlusion.rs).
    pub fn crossings(&self, positions: &[[f32; 3]], indices: &[u16], o: Vec3, d: Vec3, (t0, t1): (f32, f32), out: &mut Vec<f32>) {
        // (the padding of `nearest`)
        let pad = 1e-4 * (o.abs().max_element() + self.extent);
        let inv = d.recip();
        let mut stack = [0u32; 64];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let Some(node) = self.nodes.get(stack[top] as usize) else {
                continue;
            };
            let (mut near, mut far) = (t0, t1);
            let mut miss = false;
            for axis in 0..3 {
                let (lo, hi) = (node.min[axis] - pad, node.max[axis] + pad);
                if d[axis] == 0.0 {
                    miss |= o[axis] < lo || o[axis] > hi;
                } else {
                    let (a, b) = ((lo - o[axis]) * inv[axis], (hi - o[axis]) * inv[axis]);
                    near = near.max(a.min(b));
                    far = far.min(a.max(b));
                }
            }
            if miss || far < near {
                continue;
            }
            if node.count == INNER {
                if top + 2 <= stack.len() {
                    stack[top] = node.first;
                    stack[top + 1] = node.first + 1;
                    top += 2;
                }
                continue;
            }
            let leaf = self.order.get(node.first as usize..(node.first + node.count) as usize);
            for &number in leaf.unwrap_or_default() {
                let Some(t) = indices.get(number as usize * 3..number as usize * 3 + 3) else {
                    continue;
                };
                let p = |i: u16| positions.get(i as usize).map(|p| Vec3::from_array(*p));
                let (Some(p0), Some(p1), Some(p2)) = (p(t[0]), p(t[1]), p(t[2])) else {
                    continue;
                };
                if let Some(hit) = ray_triangle(o, d, p0, p1, p2, true)
                    && hit.t > t0
                    && hit.t < t1
                {
                    out.push(hit.t);
                }
            }
        }
    }

    /// Visit every triangle of `indices` whose bounding box overlaps
    /// `min`..`max` (object space), for close-range soft-tissue and appendage
    /// Euclidean surface contact queries.
    pub fn for_each_in_box(
        &self,
        positions: &[[f32; 3]],
        indices: &[u16],
        min: Vec3,
        max: Vec3,
        mut visit: impl FnMut(Vec3, Vec3, Vec3),
    ) {
        let pad = 1e-4 * (min.abs().max(max.abs()).max_element() + self.extent);
        let q_min = min - Vec3::splat(pad);
        let q_max = max + Vec3::splat(pad);
        let mut stack = [0u32; 64];
        let mut top = 1;
        while top > 0 {
            top -= 1;
            let Some(node) = self.nodes.get(stack[top] as usize) else {
                continue;
            };
            if node.max.cmplt(q_min).any() || node.min.cmpgt(q_max).any() {
                continue;
            }
            if node.count == INNER {
                if top + 2 <= stack.len() {
                    stack[top] = node.first;
                    stack[top + 1] = node.first + 1;
                    top += 2;
                }
                continue;
            }
            let leaf = self.order.get(node.first as usize..(node.first + node.count) as usize);
            for &number in leaf.unwrap_or_default() {
                let Some(t) = indices.get(number as usize * 3..number as usize * 3 + 3) else {
                    continue;
                };
                let p = |i: u16| positions.get(i as usize).map(|p| Vec3::from_array(*p));
                if let (Some(p0), Some(p1), Some(p2)) = (p(t[0]), p(t[1]), p(t[2])) {
                    let tri_min = p0.min(p1).min(p2);
                    let tri_max = p0.max(p1).max(p2);
                    if !tri_max.cmplt(q_min).any() && !tri_min.cmpgt(q_max).any() {
                        visit(p0, p1, p2);
                    }
                }
            }
        }
    }
}

/// Holds a slot from admission until the job finishes or is discarded
/// (including a queued job skipped at quit). Only admitted jobs retain a mesh.
struct Build {
    slots: Arc<AtomicUsize>,
    geom: Arc<GpuGeom>,
    face: usize,
}

impl Build {
    fn run(self) {
        if let Some(Some(f)) = self.geom.pick_faces.get(self.face) {
            f.accel.build(&f.positions, &f.indices);
        }
    }
}

impl Drop for Build {
    fn drop(&mut self) {
        if let Some(Some(f)) = self.geom.pick_faces.get(self.face)
            && f.accel.built.get().is_none()
        {
            f.accel.asked.store(false, Ordering::Relaxed);
        }
        self.slots.fetch_add(1, Ordering::Relaxed);
    }
}

/// The hierarchy of a picking face, built on demand off the main thread.
#[derive(Default)]
pub struct PickAccel {
    built: OnceLock<Accel>,
    asked: AtomicBool,
}

impl PickAccel {
    pub(super) fn ready(&self) -> Option<&Accel> {
        self.built.get()
    }

    /// A frame never waits for a slot. Both ray paths keep their exact
    /// linear fallback and the next ray can ask again if the pool was full.
    /// While admission is paused (`Jobs::pick_paused`, the demo
    /// benchmark's saturated round) nothing is asked for at all, however
    /// many slots completed builds hand back meanwhile.
    pub(super) fn for_ray(&self, jobs: &Jobs, geom: &Arc<GpuGeom>, face: usize) -> Option<&Accel> {
        let built = self.ready();
        if built.is_none()
            && !jobs.pick_paused.load(Ordering::Relaxed)
            && let Some(build) = self.reserve(&jobs.pick_slots, geom, face)
        {
            jobs.run_skipped_at_quit(move || build.run());
        }
        built
    }

    fn reserve(&self, slots: &Arc<AtomicUsize>, geom: &Arc<GpuGeom>, face: usize) -> Option<Build> {
        // Check the budget before claiming the face. A refusal must never
        // leave it marked as requested. OnceLock publishes the actual data.
        if self.asked.load(Ordering::Relaxed) {
            return None;
        }
        let Ok(free) = slots.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1)) else {
            log::trace!("pick hierarchy deferred: no slot");
            return None;
        };
        if self.asked.swap(true, Ordering::Relaxed) {
            slots.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        log::trace!("pick hierarchy admitted: {} slots left", free - 1);
        Some(Build {
            slots: slots.clone(),
            geom: geom.clone(),
            face,
        })
    }

    /// Build the hierarchy of the face (from a background job).
    pub fn build(&self, positions: &[[f32; 3]], indices: &[u16]) {
        // Sound occlusion can have started the same build on another worker.
        self.get_or_build(positions, indices);
    }

    /// The hierarchy, built here if it is not there yet: for a caller that
    /// already runs in a background job (sound occlusion).
    pub fn get_or_build(&self, positions: &[[f32; 3]], indices: &[u16]) -> &Accel {
        self.asked.store(true, Ordering::Relaxed);
        self.built.get_or_init(|| Accel::build(positions, indices))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::media::pick::{FaceTris, ray_faces_with_sidedness};
    use glam::Mat4;

    struct Rng(u64);

    impl Rng {
        fn unit(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (self.0 >> 40) as f32 / (1u64 << 24) as f32
        }

        fn point(&mut self, size: f32) -> Vec3 {
            Vec3::new(self.unit() - 0.5, self.unit() - 0.5, self.unit() - 0.5) * size
        }
    }

    /// Every triangle in turn, as the full search does.
    fn brute(positions: &[[f32; 3]], indices: &[u16], o: Vec3, d: Vec3, two_sided: bool) -> Option<f32> {
        let face = FaceTris {
            face: 0,
            positions,
            uvs: &[],
            indices,
            accel: None,
        };
        ray_faces_with_sidedness(std::iter::once(face), Mat4::IDENTITY, o, d, |_| two_sided).map(|h| h.t)
    }

    fn check(positions: &[[f32; 3]], indices: &[u16], rng: &mut Rng, rays: usize, far: f32) -> usize {
        let accel = Accel::build(positions, indices);
        let mut hits = 0;
        for _ in 0..rays {
            // toward the object, from near and from far, and along the axes
            let target = rng.point(1.2);
            let o = rng.point(2.0) + rng.point(2.0).normalize_or(Vec3::X) * far * rng.unit();
            let mut d = (target - o).normalize_or(Vec3::X) * (0.2 + rng.unit() * 3.0);
            if rng.unit() < 0.1 {
                d = Vec3::AXES[(rng.unit() * 2.99) as usize] * if rng.unit() < 0.5 { 1.0 } else { -1.0 };
            }
            for two_sided in [false, true] {
                let expected = brute(positions, indices, o, d, two_sided);
                let got = accel.nearest(positions, indices, o, d, two_sided, f32::INFINITY);
                assert_eq!(
                    (got < f32::INFINITY).then_some(got).map(f32::to_bits),
                    expected.map(f32::to_bits),
                    "ray {o} {d}, two_sided={two_sided}: {got} for {expected:?}"
                );
                // the hit-keeping search finds the same nearest triangle,
                // with the same normal (its barycentric coordinates give
                // the same uv in the caller)
                let kept = accel.nearest_hit(positions, indices, o, d, two_sided, f32::INFINITY);
                assert_eq!(
                    kept.as_ref().map(|(h, _)| h.t.to_bits()),
                    expected.map(f32::to_bits),
                    "ray {o} {d}, two_sided={two_sided}: kept hit for {expected:?}"
                );
                let brute_hit = ray_faces_with_sidedness(
                    std::iter::once(FaceTris {
                        face: 0,
                        positions,
                        uvs: &[],
                        indices,
                        accel: None,
                    }),
                    Mat4::IDENTITY,
                    o,
                    d,
                    |_| two_sided,
                );
                match (kept, brute_hit) {
                    (Some((_, tri)), Some(eh)) => {
                        let p = |i: u16| Vec3::from_array(positions[i as usize]);
                        let normal = (p(tri[1]) - p(tri[0])).cross(p(tri[2]) - p(tri[0])).normalize_or_zero();
                        assert_eq!(normal, eh.normal, "ray {o} {d}, two_sided={two_sided}");
                    }
                    (kept, brute_hit) => {
                        assert_eq!(kept.is_some(), brute_hit.is_some(), "ray {o} {d}, two_sided={two_sided}");
                    }
                }
                // A hit beyond the current nearest distance cannot replace it.
                if let Some(t) = expected {
                    hits += 1;
                    assert_eq!(accel.nearest(positions, indices, o, d, two_sided, t), t);
                    assert_eq!(accel.nearest(positions, indices, o, d, two_sided, t * 0.5), t * 0.5);
                }
            }
        }
        hits
    }

    #[test]
    fn nearest_hit_keeps_the_first_of_two_equal_triangles() {
        // two copies of one triangle at the same distance: the earlier
        // triangle in the face wins, as in the full search, whatever
        // order the hierarchy visits them in
        let positions = [
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
            [0.0, 1.0, 1.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
            [0.0, 1.0, 1.0],
        ];
        let indices = [0u16, 1, 2, 3, 4, 5];
        let accel = Accel::build(&positions, &indices);
        let kept = accel.nearest_hit(&positions, &indices, Vec3::new(0.25, 0.25, -2.0), Vec3::Z, true, f32::INFINITY);
        assert_eq!(kept.map(|(_, tri)| tri), Some([0, 1, 2]));
    }

    #[test]
    fn nearest_hit_keeps_the_first_of_two_equal_triangles_in_a_large_face() {
        // The same pair at the head of a 512-triangle face: the filler
        // triangles put the pair deep in the hierarchy, where the walk
        // reaches the second triangle first (its leaf is stored first,
        // or visited first). The earlier triangle still wins, with its
        // upward normal; the reversed copy would give a downward one.
        let mut positions = vec![
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
            [0.0, 1.0, 1.0],
            [0.0, 0.0, 1.0],
            [0.0, 1.0, 1.0],
            [1.0, 0.0, 1.0],
        ];
        let mut indices: Vec<u16> = vec![0, 1, 2, 3, 4, 5];
        for i in 0..510u16 {
            let base = positions.len() as u16;
            let x = -11.0 - i as f32;
            positions.push([x, 0.0, 5.0]);
            positions.push([x + 1.0, 0.0, 5.0]);
            positions.push([x, 1.0, 5.0]);
            indices.extend([base, base + 1, base + 2]);
        }
        let accel = Accel::build(&positions, &indices);
        let (o, d) = (Vec3::new(0.25, 0.25, -2.0), Vec3::Z);
        let kept = accel.nearest_hit(&positions, &indices, o, d, true, f32::INFINITY);
        let Some((hit, tri)) = kept else {
            panic!("the overlapping pair must be hit");
        };
        assert_eq!(tri, [0, 1, 2]);
        let p = |i: u16| Vec3::from_array(positions[i as usize]);
        assert_eq!((p(tri[1]) - p(tri[0])).cross(p(tri[2]) - p(tri[0])).normalize_or_zero(), Vec3::Z);
        // an equal-distance hit cannot replace one a previous face kept
        assert!(accel.nearest_hit(&positions, &indices, o, d, true, hit.t).is_none());
    }

    #[test]
    fn rejected_front_triangles_do_not_prune_a_folded_faces_rear_surface() {
        let positions = [
            [-1.0, -1.0, 1.0],
            [1.0, -1.0, 1.0],
            [0.0, 1.0, 1.0],
            [-1.0, -1.0, 2.0],
            [1.0, -1.0, 2.0],
            [0.0, 1.0, 2.0],
        ];
        // Enough duplicate triangles to put the layers in different leaves.
        let indices: Vec<u16> = (0..20).flat_map(|_| [0, 1, 2, 3, 4, 5]).collect();
        let accel = Accel::build(&positions, &indices);
        let t = accel.nearest_filtered(&positions, &indices, Vec3::ZERO, Vec3::Z, true, f32::INFINITY, |tri, hit| {
            assert!(hit.u >= 0.0 && hit.v >= 0.0);
            tri[0] >= 3
        });
        assert_eq!(t, 2.0);
        assert_eq!(
            accel.nearest_filtered(&positions, &indices, Vec3::ZERO, Vec3::Z, true, 1.5, |tri, _| tri[0] >= 3),
            1.5
        );
    }

    #[test]
    fn same_distance_as_every_triangle_in_turn() {
        let mut rng = Rng(7);
        // a soup of triangles of every size
        let positions: Vec<[f32; 3]> = (0..3000).map(|_| rng.point(1.0).to_array()).collect();
        let mut indices: Vec<u16> = Vec::new();
        for _ in 0..4000 {
            let a = (rng.unit() * 2999.0) as u16;
            let size = if rng.unit() < 0.9 { 30.0 } else { 2999.0 };
            let near = |rng: &mut Rng| ((a as f32 + rng.unit() * size) as usize % 3000) as u16;
            indices.extend([a, near(&mut rng), near(&mut rng)]);
        }
        // (an index without a position, and a leftover index)
        indices.extend([1, 2, 60000, 5]);
        let hits = check(&positions, &indices, &mut rng, 3000, 3.0) + check(&positions, &indices, &mut rng, 1500, 2000.0);
        assert!(hits > 1000, "{hits} rays hit");
    }

    #[test]
    fn flat_and_repeated_triangles() {
        let mut rng = Rng(11);
        // a grid in the plane z = 0.25: boxes without thickness, edges
        // and corners shared, rays along the axes
        const N: u16 = 40;
        let mut positions = Vec::new();
        for y in 0..=N {
            for x in 0..=N {
                positions.push([x as f32 / N as f32 - 0.5, y as f32 / N as f32 - 0.5, 0.25]);
            }
        }
        let mut indices = Vec::new();
        for y in 0..N {
            for x in 0..N {
                let a = y * (N + 1) + x;
                let b = a + N + 1;
                indices.extend([a, b, a + 1, a + 1, b, b + 1]);
            }
        }
        // the same triangle many times: nothing to split by
        for _ in 0..40 {
            indices.extend([0, 1, N + 1]);
        }
        let hits = check(&positions, &indices, &mut rng, 3000, 5.0);
        assert!(hits > 500, "{hits} rays hit");
        // straight down onto shared edges and corners
        let accel = Accel::build(&positions, &indices);
        for i in 0..=N {
            let o = Vec3::new(i as f32 / N as f32 - 0.5, 0.1, 3.0);
            for two_sided in [false, true] {
                let got = accel.nearest(&positions, &indices, o, -Vec3::Z, two_sided, f32::INFINITY);
                assert_eq!(
                    Some(got).filter(|t| *t < f32::INFINITY),
                    brute(&positions, &indices, o, -Vec3::Z, two_sided)
                );
            }
        }
    }

    #[test]
    fn crossings_count_what_every_triangle_counts() {
        let mut rng = Rng(23);
        let positions: Vec<[f32; 3]> = (0..2000).map(|_| rng.point(1.0).to_array()).collect();
        let indices: Vec<u16> = (0..9000).map(|_| (rng.unit() * 1999.0) as u16).collect();
        let accel = Accel::build(&positions, &indices);
        let mut crossed = 0;
        for _ in 0..800 {
            let (from, to) = (rng.point(3.0), rng.point(3.0));
            let d = to - from;
            let range = (0.05, 0.95);
            let mut expected: Vec<f32> = indices
                .as_chunks::<3>()
                .0
                .iter()
                .filter_map(|t| {
                    let p = |i: u16| Vec3::from_array(positions[i as usize]);
                    ray_triangle(from, d, p(t[0]), p(t[1]), p(t[2]), true)
                        .map(|h| h.t)
                        .filter(|t| *t > range.0 && *t < range.1)
                })
                .collect();
            let mut got = Vec::new();
            accel.crossings(&positions, &indices, from, d, range, &mut got);
            expected.sort_by(f32::total_cmp);
            got.sort_by(f32::total_cmp);
            assert_eq!(got, expected, "{from} → {to}");
            crossed += expected.len();
        }
        assert!(crossed > 1000, "{crossed} crossings");
        // built on demand by the caller's own job, and kept
        let face = PickAccel::default();
        let built = face.get_or_build(&positions, &indices) as *const Accel;
        assert!(std::ptr::eq(face.ready().unwrap(), built));
    }

    #[test]
    fn nearest_hit_filtered_skips_rejected_front_triangles() {
        // two layers, the front one (met first on this ray, from above)
        // rejected: the kept hit is the rear layer's at t=4, as testing
        // every triangle with the same filter finds. The traversal also
        // visits the nearer layer first here, so a rejected hit that
        // wrongly tightened the bound would lose the rear hit.
        let positions = [
            [-1.0, -1.0, 1.0],
            [1.0, -1.0, 1.0],
            [0.0, 1.0, 1.0],
            [-1.0, -1.0, 2.0],
            [1.0, -1.0, 2.0],
            [0.0, 1.0, 2.0],
        ];
        // (enough copies to put the layers in different leaves)
        let indices: Vec<u16> = (0..20).flat_map(|_| [0, 1, 2, 3, 4, 5]).collect();
        let accel = Accel::build(&positions, &indices);
        let (o, d) = (Vec3::new(0.0, 0.0, 5.0), -Vec3::Z);
        let kept = accel.nearest_hit_filtered(&positions, &indices, o, d, true, f32::INFINITY, |tri, hit| {
            assert!(hit.u >= 0.0 && hit.v >= 0.0);
            tri[0] < 3
        });
        assert_eq!(kept.map(|(h, _)| h.t), Some(4.0));
        // nothing accepted: no hit. A bound beyond the rear layer
        // still finds it (the rejected front layer tightens nothing),
        // and one before it finds nothing nearer than the bound.
        assert!(
            accel
                .nearest_hit_filtered(&positions, &indices, o, d, true, f32::INFINITY, |_, _| false)
                .is_none()
        );
        assert_eq!(
            accel
                .nearest_hit_filtered(&positions, &indices, o, d, true, 4.5, |tri, _| tri[0] < 3)
                .map(|(h, _)| h.t),
            Some(4.0)
        );
        assert!(
            accel
                .nearest_hit_filtered(&positions, &indices, o, d, true, 3.5, |tri, _| tri[0] < 3)
                .is_none()
        );
    }

    #[test]
    fn empty_and_small_faces() {
        let accel = Accel::build(&[], &[]);
        assert_eq!(accel.nearest(&[], &[], Vec3::ZERO, Vec3::X, false, 5.0), 5.0);
        let positions = [[1.0, -1.0, -1.0], [1.0, 1.0, -1.0], [1.0, 0.0, 1.0]];
        let accel = Accel::build(&positions, &[0, 1, 2]);
        assert_eq!(accel.nearest(&positions, &[0, 1, 2], Vec3::ZERO, Vec3::X, true, f32::INFINITY), 1.0);
        assert_eq!(
            accel.nearest(&positions, &[0, 1, 2], Vec3::ZERO, Vec3::X, false, f32::INFINITY),
            f32::INFINITY
        );
        assert_eq!(
            accel.nearest(&positions, &[0, 1, 2], Vec3::X * 2.0, -Vec3::X, false, f32::INFINITY),
            1.0
        );
        assert_eq!(
            accel.nearest(&positions, &[0, 1, 2], Vec3::ZERO, -Vec3::X, true, f32::INFINITY),
            f32::INFINITY
        );
    }

    fn mesh(count: usize) -> Arc<GpuGeom> {
        let pick_faces = (0..count)
            .map(|_| {
                let points = vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]];
                Some(crate::scene::picking::PickFace::new(
                    points,
                    vec![[0.0; 2]; 3],
                    [0, 1, 2].repeat(MIN_TRIANGLES),
                ))
            })
            .collect();
        Arc::new(GpuGeom {
            faces: (0..count).map(|_| None).collect(),
            min: Vec3::ZERO,
            max: Vec3::ONE,
            joint_bounds: Vec::new(),
            pick_faces,
        })
    }

    #[test]
    fn concurrent_rays_bound_the_queue_and_retry_deferred_faces() {
        use rayon::prelude::*;
        let geom = mesh(48);
        let slots = Arc::new(AtomicUsize::new(3));
        // Even when several slots are free, a face only gets one.
        let first = &geom.pick_faces[0].as_ref().unwrap().accel;
        let same: Vec<_> = (0..128).into_par_iter().filter_map(|_| first.reserve(&slots, &geom, 0)).collect();
        assert_eq!(same.len(), 1);
        assert_eq!(slots.load(Ordering::Relaxed), 2);
        drop(same);
        // Hold all admitted builds while 48 different faces compete.
        let mut queued: Vec<_> = geom
            .pick_faces
            .par_iter()
            .enumerate()
            .filter_map(|(face, f)| f.as_ref().unwrap().accel.reserve(&slots, &geom, face))
            .collect();
        assert_eq!(queued.len(), 3);
        assert_eq!(slots.load(Ordering::Relaxed), 0);
        assert_eq!(Arc::strong_count(&geom), 4, "only admitted jobs hold the geometry");
        // Finish one and discard the others before they run.
        queued.pop().unwrap().run();
        drop(queued);
        assert_eq!(slots.load(Ordering::Relaxed), 3);
        let mut retried = 0;
        for (face, f) in geom.pick_faces.iter().enumerate() {
            let accel = &f.as_ref().unwrap().accel;
            if let Some(job) = accel.reserve(&slots, &geom, face) {
                retried += 1;
                job.run();
            }
            assert!(accel.ready().is_some());
        }
        assert_eq!(retried, 47);
        assert_eq!(slots.load(Ordering::Relaxed), 3);
    }

    #[test]
    fn skipped_pick_build_releases_its_slot_and_sound_can_supply_the_same_face() {
        let (jobs, _rx) = Jobs::new();
        let other = jobs.clone();
        let slots = &other.pick_slots;
        let initial = slots.load(Ordering::Relaxed);
        assert!(initial >= 1);
        let geom = mesh(1);
        let f = geom.pick_faces[0].as_ref().unwrap();
        jobs.no_more_frames();
        assert!(f.accel.for_ray(&jobs, &geom, 0).is_none());
        assert_eq!(slots.load(Ordering::Relaxed), initial);
        let build = f.accel.reserve(slots, &geom, 0).expect("discarded request can retry");
        assert!(f.accel.reserve(slots, &geom, 0).is_none());
        assert_eq!(jobs.pick_slots.load(Ordering::Relaxed), initial - 1);
        let sound = f.accel.get_or_build(&f.positions, &f.indices);
        build.run();
        assert!(std::ptr::eq(f.accel.for_ray(&other, &geom, 0).unwrap(), sound));
        assert_eq!(slots.load(Ordering::Relaxed), initial);
    }
}
