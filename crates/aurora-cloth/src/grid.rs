//! Hash grid rebuilt in place: no allocation once it has grown.
use crate::math::*;

/// A cell and its 26 neighbours: itself, then across faces, edges and corners.
#[rustfmt::skip]
const AROUND: [[i32; 3]; 27] = [
    [0, 0, 0],
    [-1, 0, 0], [1, 0, 0], [0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1],
    [-1, -1, 0], [-1, 1, 0], [1, -1, 0], [1, 1, 0], [-1, 0, -1], [-1, 0, 1],
    [1, 0, -1], [1, 0, 1], [0, -1, -1], [0, -1, 1], [0, 1, -1], [0, 1, 1],
    [-1, -1, -1], [-1, -1, 1], [-1, 1, -1], [-1, 1, 1], [1, -1, -1], [1, -1, 1], [1, 1, -1], [1, 1, 1],
];

#[derive(Default)]
pub struct Grid {
    cell: f32,
    mask: usize,
    start: Vec<u32>,
    ids: Vec<u32>,
    slot: Vec<u32>,
    centre: Vec<V3>,
    radius: Vec<f32>,
    widest: f32,
    lo: V3,
    hi: V3,
}

impl Grid {
    fn key(&self, c: [i32; 3]) -> usize {
        let h = c[0].wrapping_mul(73856093) ^ c[1].wrapping_mul(19349663) ^ c[2].wrapping_mul(83492791);
        (h ^ (h >> 15)) as usize & self.mask
    }
    fn at(&self, p: V3) -> [i32; 3] {
        p.map(|v| (v / self.cell).floor() as i32)
    }
    fn fill(&mut self) {
        let n = self.centre.len();
        self.mask = (n * 2).next_power_of_two().max(16) - 1;
        self.start.clear();
        self.start.resize(self.mask + 2, 0);
        self.slot.clear();
        (self.lo, self.hi) = ([f32::MAX; 3], [f32::MIN; 3]);
        for i in 0..n {
            let c = self.centre[i];
            for ((lo, hi), &v) in self.lo.iter_mut().zip(&mut self.hi).zip(&c) {
                *lo = lo.min(v - self.cell);
                *hi = hi.max(v + self.cell);
            }
            let s = self.key(self.at(c));
            self.slot.push(s as u32);
            self.start[s] += 1;
        }
        for s in 1..=self.mask {
            self.start[s] += self.start[s - 1];
        }
        self.start[self.mask + 1] = n as u32;
        self.ids.clear();
        self.ids.resize(n, 0);
        for i in (0..n).rev() {
            // the end of each slot walks down to its start
            let s = self.slot[i] as usize;
            self.start[s] -= 1;
            self.ids[self.start[s] as usize] = i as u32;
        }
    }
    /// Triangles by centre. The cell is wide enough to find each one within `reach` of its surface, except the few
    /// that are much larger than the rest: one of those must not make every cell huge.
    pub fn triangles(&mut self, x: &[V3], tris: &[[u32; 3]], reach: f32) {
        self.centre.clear();
        self.radius.clear();
        let mut widest: f32 = 0.0;
        for t in tris {
            let [a, b, c] = t.map(|i| x[i as usize]);
            let m = mul(add(add(a, b), c), 1.0 / 3.0);
            let r = dist2(m, a).max(dist2(m, b)).max(dist2(m, c)).sqrt();
            widest = widest.max(r);
            self.centre.push(m);
            self.radius.push(r);
        }
        self.widest = widest;
        let mean = self.radius.iter().sum::<f32>() / self.radius.len().max(1) as f32;
        self.cell = reach + widest.min((2.0 * mean).max(0.04));
        self.fill();
    }
    pub fn points(&mut self, x: &[V3], cell: f32) {
        self.centre.clear();
        self.centre.extend_from_slice(x);
        self.radius.clear();
        self.cell = cell;
        self.fill();
    }
    pub fn covers(&self, p: V3) -> bool {
        (0..3).all(|k| p[k] >= self.lo[k] && p[k] <= self.hi[k])
    }
    /// Whether triangle `t` is certainly at least `d` away from `p`.
    pub fn beyond(&self, t: u32, p: V3, d: f32) -> bool {
        let far = d + self.radius[t as usize];
        dist2(self.centre[t as usize], p) >= far * far
    }
    /// Triangles that may be closer to `p` than `limit`, nearest cells first. `f` returns the limit from then on,
    /// so that cells which can hold nothing better are passed over. An id may come twice.
    pub fn closer(&self, p: V3, mut limit: f32, mut f: impl FnMut(u32) -> f32) {
        let c = self.at(p);
        // how far `p` is from the lower and upper side of its own cell
        let to: [[f32; 2]; 3] = std::array::from_fn(|k| {
            let low = p[k] - c[k] as f32 * self.cell;
            [low, self.cell - low]
        });
        for [i, j, k] in AROUND {
            let gap = |axis: usize, step: i32| match step {
                -1 => to[axis][0],
                1 => to[axis][1],
                _ => 0.0,
            };
            let (x, y, z) = (gap(0, i), gap(1, j), gap(2, k));
            let far = limit + self.widest;
            if x * x + y * y + z * z > far * far {
                continue;
            }
            let s = self.key([c[0] + i, c[1] + j, c[2] + k]);
            for &id in &self.ids[self.start[s] as usize..self.start[s + 1] as usize] {
                limit = f(id);
            }
        }
    }
    /// Everything in the 27 cells around `p`; two cells can share a slot, so an id may come twice.
    pub fn near(&self, p: V3, mut f: impl FnMut(u32)) {
        let c = self.at(p);
        for i in -1..=1 {
            for j in -1..=1 {
                for k in -1..=1 {
                    let s = self.key([c[0] + i, c[1] + j, c[2] + k]);
                    for &id in &self.ids[self.start[s] as usize..self.start[s + 1] as usize] {
                        f(id);
                    }
                }
            }
        }
    }
}
