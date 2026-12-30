//! Turns any garment mesh into a net the engine can solve, and carries the net's motion back.
//!
//! Finished garments have split seams, linings, buttons and far more points than cloth needs. The net does not
//! care: seeds are spread over the vertices, every vertex joins its nearest seed, and three seeds make a triangle
//! where a triangle of the garment touches all three. Two sheets close together therefore become one.
use crate::grid::Grid;
use crate::math::*;
use crate::{Capsule, Layer};
use std::collections::HashMap;

pub struct Wrap {
    /// Seed of each garment vertex, and how many vertices a seed has.
    seed: Vec<u32>,
    share: Vec<f32>,
    /// Net triangle and weights that move each garment vertex.
    bind: Vec<([u32; 3], V3)>,
}

impl Wrap {
    /// `size`: distance between net points, about 0.035 m. `hold`: per garment vertex, see [`Layer::hold`].
    pub fn new(name: &'static str, rest: &[V3], tris: &[[u32; 3]], hold: &[f32], body: &[Capsule], size: f32) -> (Wrap, Layer) {
        // hash grids keep this linear in the vertices: a bought hair has a hundred thousand
        let mut picked = Spread::new(size);
        for &p in rest {
            picked.add_if_apart(p, size * size * 0.8);
        }
        let mut seeds = picked.points;
        let mut seed = Vec::new();
        let mut share = Vec::new();
        let mut grid = Grid::default();
        // evens the net out: each seed moves to the middle of its vertices, twice
        for _ in 0..3 {
            grid.points(&seeds, size);
            seed = rest.iter().map(|&p| nearest(&grid, &seeds, p)).collect::<Vec<u32>>();
            share = vec![0.0; seeds.len()];
            seed.iter().for_each(|&s| share[s as usize] += 1.0);
            let mut middle = vec![[0.0; 3]; seeds.len()];
            for (&s, &p) in seed.iter().zip(rest) {
                middle[s as usize] = add(middle[s as usize], p);
            }
            for ((s, &n), &m) in seeds.iter_mut().zip(&share).zip(&middle) {
                if n > 0.0 {
                    *s = mul(m, 1.0 / n);
                }
            }
        }
        // fixed where most of its vertices are, or a lining would pin the cloth over it; else as firm as the rest are
        let mut net_hold = vec![0.0f32; seeds.len()];
        let mut pinned = vec![0.0f32; seeds.len()];
        for (&s, &h) in seed.iter().zip(hold) {
            let s = s as usize;
            if h >= 1.0 {
                pinned[s] += 1.0;
            } else {
                net_hold[s] = net_hold[s].max(h);
            }
        }
        for ((h, &fixed), &n) in net_hold.iter_mut().zip(&pinned).zip(&share) {
            if fixed >= 0.5 * n {
                *h = 1.0;
            }
        }
        let mut net: HashMap<[u32; 3], ()> = HashMap::new();
        let mut net_tris = Vec::new();
        for t in tris {
            let mut k = t.map(|i| seed[i as usize]);
            k.sort_unstable();
            if k[0] == k[1] || k[1] == k[2] || net.insert(k, ()).is_some() {
                continue;
            }
            net_tris.push(k);
        }
        face_out(&seeds, &mut net_tris, body);
        let mut edges: Vec<[u32; 2]> = tris
            .iter()
            .flat_map(|t| {
                let k = t.map(|i| seed[i as usize]);
                [[k[0], k[1]], [k[1], k[2]], [k[2], k[0]]]
            })
            .filter(|e| e[0] != e[1])
            .map(|e| [e[0].min(e[1]), e[0].max(e[1])])
            .collect();
        edges.sort_unstable();
        edges.dedup();
        // each vertex follows the closest net triangle among those of the seeds round it
        let mut at: Vec<Vec<u32>> = vec![Vec::new(); seeds.len()];
        for (i, t) in net_tris.iter().enumerate() {
            t.iter().for_each(|&s| at[s as usize].push(i as u32));
        }
        grid.points(&seeds, size);
        let bind = rest
            .iter()
            .zip(&seed)
            .map(|(&p, &s)| {
                let mut best = (f32::MAX, [s; 3], [1.0, 0.0, 0.0]);
                grid.near(p, |j| {
                    for &t in &at[j as usize] {
                        let t = net_tris[t as usize];
                        let [a, b, c] = t.map(|i| seeds[i as usize]);
                        let w = closest(p, a, b, c);
                        let d = dist2(p, add(add(mul(a, w[0]), mul(b, w[1])), mul(c, w[2])));
                        if d < best.0 {
                            best = (d, t, w);
                        }
                    }
                });
                // a triangle far off would carry the vertex along with cloth it is not part of
                if best.0 > size * size {
                    best = (0.0, [s; 3], [1.0, 0.0, 0.0]);
                }
                (best.1, best.2)
            })
            .collect();
        (
            Wrap { seed, share, bind },
            Layer::with_edges(name, seeds, net_tris, &edges, net_hold),
        )
    }

    /// Up to `per_seed` vertices of every net point, evenly taken: skinning these alone poses the net, so the
    /// cost does not grow with the mesh.
    pub fn samples(&self, per_seed: usize) -> Vec<(u32, u32)> {
        let mut seen = vec![0usize; self.share.len()];
        let mut out = Vec::new();
        for (v, &s) in self.seed.iter().enumerate() {
            let k = s as usize;
            let every = (self.share[k] as usize).div_ceil(per_seed.max(1)).max(1);
            if seen[k].is_multiple_of(every) {
                out.push((v as u32, s));
            }
            seen[k] += 1;
        }
        out
    }

    /// The net's pose from the skinned places of [`Wrap::samples`], in their order.
    pub fn pose_samples(&self, samples: &[(u32, u32)], skinned: &[V3], to: &mut [V3]) {
        let mut sum = vec![([0.0; 3], 0.0f32); to.len()];
        for (&(_, s), &p) in samples.iter().zip(skinned) {
            let e = &mut sum[s as usize];
            *e = (add(e.0, p), e.1 + 1.0);
        }
        for (t, (p, n)) in to.iter_mut().zip(sum) {
            if n > 0.0 {
                *t = mul(p, 1.0 / n);
            }
        }
    }

    /// Per garment vertex: the three net points that move it and their weights. Fixed, so a renderer can keep it
    /// and take only [`Wrap::offsets`] each frame.
    pub fn bind(&self) -> &[([u32; 3], V3)] {
        &self.bind
    }

    /// What the solver moved each net point away from the skinned pose.
    pub fn offsets(&self, net: &Layer, out: &mut Vec<V3>) {
        out.clear();
        out.extend(net.x.iter().zip(&net.to).map(|(&x, &to)| sub(x, to)));
    }

    /// The net's pose for this frame: the middle of the skinned vertices of each seed.
    pub fn pose(&self, skinned: &[V3], to: &mut [V3]) {
        to.fill([0.0; 3]);
        for (&s, &p) in self.seed.iter().zip(skinned) {
            to[s as usize] = add(to[s as usize], p);
        }
        for (p, &n) in to.iter_mut().zip(&self.share) {
            *p = mul(*p, 1.0 / n.max(1.0));
        }
    }

    /// Garment vertices after the step: the skinned place plus what the net moved. A shader can do this.
    pub fn apply(&self, skinned: &[V3], net: &Layer, out: &mut Vec<V3>) {
        out.clear();
        out.extend(skinned.iter().zip(&self.bind).map(|(&p, (t, w))| {
            (0..3).fold(p, |p, k| {
                let i = t[k] as usize;
                add(p, mul(sub(net.x[i], net.to[i]), w[k]))
            })
        }));
    }
}

/// The state of one net ([`crate::Engine::state`]) for another net of the same garment, as after a change of its
/// detail: each point takes the nearest one's. Both by their rest places.
pub fn carry(from: &[V3], state: &[(V3, V3)], to: &[V3]) -> Vec<(V3, V3)> {
    const REACH: f32 = 0.12;
    let mut grid = Grid::default();
    grid.points(from, REACH);
    let one = |&p: &V3| {
        let mut best = (REACH * REACH, None);
        grid.near(p, |i| {
            let d = dist2(from[i as usize], p);
            if d < best.0 {
                best = (d, state.get(i as usize));
            }
        });
        best.1.copied().unwrap_or_default()
    };
    to.iter().map(one).collect()
}

/// Winds all triangles the same way, sheet by sheet, then turns each sheet so that most of it faces away from the
/// body. Asking the body triangle by triangle is wrong wherever a hand hangs beside a skirt.
fn face_out(x: &[V3], tris: &mut [[u32; 3]], body: &[Capsule]) {
    let mut edges: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    for (i, t) in tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            edges.entry((a.min(b), a.max(b))).or_default().push(i);
        }
    }
    let normal = |t: [u32; 3]| {
        let [a, b, c] = t.map(|i| x[i as usize]);
        cross(sub(b, a), sub(c, a))
    };
    // from the edge to the third corner, square to the edge
    let arm = |t: [u32; 3], a: u32, b: u32| {
        let c = t.into_iter().find(|&c| c != a && c != b).unwrap_or(a);
        let (e, d) = (sub(x[b as usize], x[a as usize]), sub(x[c as usize], x[a as usize]));
        sub(d, mul(e, dot(d, e) / dot(e, e).max(1e-12)))
    };
    let mut seen = vec![false; tris.len()];
    for start in 0..tris.len() {
        if seen[start] {
            continue;
        }
        seen[start] = true;
        let mut sheet = vec![start];
        let mut at = 0;
        while at < sheet.len() {
            let t = tris[sheet[at]];
            at += 1;
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                for &o in &edges[&(a.min(b), a.max(b))] {
                    if seen[o] {
                        continue;
                    }
                    seen[o] = true;
                    sheet.push(o);
                    let u = tris[o];
                    let same_way = (0..3).any(|k| u[k] == a && u[(k + 1) % 3] == b);
                    // side by side: the shared edge runs the other way. Lying on each other: the same way.
                    let beside = dot(arm(t, a, b), arm(u, a, b)) < 0.0;
                    if same_way == beside {
                        tris[o].swap(1, 2);
                    }
                }
            }
        }
        let vote: f32 = sheet
            .iter()
            .map(|&i| {
                let m = mul(tris[i].iter().fold([0.0; 3], |s, &v| add(s, x[v as usize])), 1.0 / 3.0);
                let off = |c: &Capsule| sub(m, lerp(c.a, c.b, c.along(m)));
                let out = body.iter().map(|c| (len(off(c)) - c.r, off(c))).min_by(|a, b| a.0.total_cmp(&b.0));
                let out = out.map_or([0.0, 0.0, 1.0], |v| v.1);
                dot(normal(tris[i]), out) / len(out).max(1e-6)
            })
            .sum();
        if vote < 0.0 {
            sheet.iter().for_each(|&i| tris[i].swap(1, 2));
        }
    }
}

/// Points kept at least a distance apart, found through cells so that adding stays constant time.
struct Spread {
    cell: f32,
    cells: HashMap<[i32; 3], Vec<u32>>,
    points: Vec<V3>,
}

impl Spread {
    fn new(cell: f32) -> Spread {
        Spread {
            cell,
            cells: HashMap::new(),
            points: Vec::new(),
        }
    }
    fn add_if_apart(&mut self, p: V3, apart2: f32) {
        let c = p.map(|v| (v / self.cell).floor() as i32);
        for i in -1..=1 {
            for j in -1..=1 {
                for k in -1..=1 {
                    let Some(ids) = self.cells.get(&[c[0] + i, c[1] + j, c[2] + k]) else {
                        continue;
                    };
                    if ids.iter().any(|&n| dist2(self.points[n as usize], p) <= apart2) {
                        return;
                    }
                }
            }
        }
        self.cells.entry(c).or_default().push(self.points.len() as u32);
        self.points.push(p);
    }
}

fn nearest(grid: &Grid, seeds: &[V3], p: V3) -> u32 {
    let mut best = (f32::MAX, u32::MAX);
    grid.near(p, |i| {
        let d = dist2(seeds[i as usize], p);
        if d < best.0 || (d == best.0 && i < best.1) {
            best = (d, i);
        }
    });
    if best.1 != u32::MAX {
        return best.1;
    }
    let d = |i: &usize| dist2(seeds[*i], p);
    (0..seeds.len()).min_by(|a, b| d(a).total_cmp(&d(b))).unwrap_or(0) as u32
}
