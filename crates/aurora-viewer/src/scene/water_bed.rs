//! The ground under the waves round the camera (`WaterGround::heights`),
//! eased: the waves shrink over shallow ground, and ground that loaded in
//! (or scrolled onto other samples) changed under them from one frame to the
//! next, the whole sea dropping or rising to its new height at once (the
//! human, 2026-12-03). Each height moves to its new value over some 4 s,
//! starting and stopping gently.

use glam::Vec2;
use std::sync::Arc;

/// The samples along a side of the ground grid (`ground_grid`).
const SIDE: usize = 64;
/// How quick the heights follow (1/s): a critically damped spring, 90 % of
/// the way in 3.2 s, its speed never jumping.
const FOLLOW: f32 = 1.2;
/// A height this near its value (m, and m/s) is there.
const THERE: f32 = 0.004;

/// The ground and water heights shown, on their way to those sampled last.
#[derive(Default)]
pub(super) struct Bed {
    origin: Vec2,
    extent: f32,
    target: Vec<[f32; 2]>,
    shown: Vec<[f32; 2]>,
    speed: Vec<[f32; 2]>,
    moving: bool,
    at: f32,
}

impl Bed {
    /// The heights sampled at `time` on the grid at `origin`. What is shown
    /// there goes on from where it was; where nothing was, from them.
    pub fn sampled(&mut self, origin: Vec2, extent: f32, heights: Vec<[f32; 2]>, time: f32) {
        let n = SIDE * SIDE;
        let known = self.shown.len() == n && self.extent == extent && heights.len() == n;
        let (mut shown, mut speed) = (heights.clone(), vec![[0.0; 2]; heights.len()]);
        if known {
            for i in 0..n {
                let p = origin + (Vec2::new((i % SIDE) as f32, (i / SIDE) as f32) + Vec2::splat(0.5)) * extent / SIDE as f32;
                let uv = (p - self.origin) / extent;
                if uv.cmplt(Vec2::ZERO).any() || uv.cmpgt(Vec2::ONE).any() {
                    continue;
                }
                let s = read(&self.shown, uv);
                if s.iter().all(|v| v.is_finite()) {
                    shown[i] = s;
                    speed[i] = read(&self.speed, uv);
                }
            }
        }
        (self.origin, self.extent, self.at) = (origin, extent, if known { self.at } else { time });
        let off = |a: &[f32; 2], b: &[f32; 2]| (0..2).any(|k| (a[k] - b[k]).abs() > THERE);
        self.moving = known && (shown.iter().zip(&heights).any(|(a, b)| off(a, b)) || speed.iter().any(|v| off(v, &[0.0; 2])));
        (self.target, self.shown, self.speed) = (heights, shown, speed);
    }

    /// The world's coordinates moved `by` (m: our region changed).
    pub fn shift(&mut self, by: Vec2) {
        self.origin += by;
    }

    /// On to `time`; whether what is shown changed.
    pub fn advance(&mut self, time: f32) -> bool {
        let dt = (time - self.at).clamp(0.0, 0.1);
        self.at = time;
        if !self.moving || dt <= 0.0 {
            return false;
        }
        let e = (-FOLLOW * dt).exp();
        let mut moving = false;
        for ((shown, speed), target) in self.shown.iter_mut().zip(&mut self.speed).zip(&self.target) {
            for k in 0..2 {
                let off = shown[k] - target[k];
                let push = speed[k] + FOLLOW * off;
                let (next, v) = ((off + push * dt) * e, (speed[k] - FOLLOW * push * dt) * e);
                if next.abs() > THERE || v.abs() > THERE {
                    moving = true;
                    (shown[k], speed[k]) = (target[k] + next, v);
                } else {
                    (shown[k], speed[k]) = (target[k], 0.0);
                }
            }
        }
        self.moving = moving;
        true
    }

    pub fn shown(&self) -> Arc<[[f32; 2]]> {
        self.shown.as_slice().into()
    }
}

/// A grid of samples at its cells' centres read at `uv` (0..1), bilinear.
fn read(grid: &[[f32; 2]], uv: Vec2) -> [f32; 2] {
    let at = (uv * SIDE as f32 - Vec2::splat(0.5)).clamp(Vec2::ZERO, Vec2::splat(SIDE as f32 - 1.0));
    let (i, f) = (at.floor(), at.fract());
    let (x, y) = (i.x as usize, i.y as usize);
    let (x1, y1) = ((x + 1).min(SIDE - 1), (y + 1).min(SIDE - 1));
    std::array::from_fn(|k| {
        let row = |y: usize| grid[y * SIDE + x][k] + (grid[y * SIDE + x1][k] - grid[y * SIDE + x][k]) * f.x;
        row(y) + (row(y1) - row(y)) * f.y
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(g: f32) -> Vec<[f32; 2]> {
        vec![[g, 20.0]; SIDE * SIDE]
    }

    /// Shallow ground loads in under deep water: the bed rises to it gently,
    /// never faster than a swell's own water, and gets there.
    #[test]
    fn ground_that_loads_in_rises_gently_under_the_waves() {
        let mut bed = Bed::default();
        bed.sampled(Vec2::ZERO, 192.0, flat(0.0), 10.0);
        assert!(!bed.advance(10.1), "the first ground is there at once");
        // (the viewer advances it every frame)
        bed.advance(10.5);
        bed.sampled(Vec2::ZERO, 192.0, flat(15.0), 10.5);
        assert_eq!(bed.shown()[0], [0.0, 20.0], "no jump");
        let (mut last, mut speed, mut time) = (0.0f32, 0.0f32, 10.5);
        let (mut fastest, mut kick) = (0.0f32, 0.0f32);
        while time < 20.0 {
            time += 1.0 / 60.0;
            bed.advance(time);
            let now = bed.shown()[2000][0];
            let v = (now - last) * 60.0;
            fastest = fastest.max(v.abs());
            kick = kick.max((v - speed).abs());
            assert!(now >= last - 1e-4 && now <= 15.001, "{now}");
            // (sampled again and again on the way: no start over)
            if (time * 60.0) as i32 % 30 == 0 {
                bed.sampled(Vec2::ZERO, 192.0, flat(15.0), time);
            }
            (last, speed) = (now, v);
        }
        assert_eq!(bed.shown()[2000], [15.0, 20.0]);
        assert!(fastest < 7.5 && kick < 0.5, "{fastest} m/s, steps of {kick}");
        assert!(!bed.advance(21.0), "there: nothing more to send");
    }

    /// Scrolled by a camera, or moved by a region border, it stays in place.
    #[test]
    fn the_bed_stays_where_it_is_in_the_world() {
        let slope = |o: Vec2| -> Vec<[f32; 2]> { (0..SIDE * SIDE).map(|i| [o.x + (i % SIDE) as f32 * 3.0 + 1.5, 20.0]).collect() };
        let mut bed = Bed::default();
        bed.sampled(Vec2::ZERO, 192.0, slope(Vec2::ZERO), 1.0);
        bed.sampled(Vec2::new(8.0, 0.0), 192.0, slope(Vec2::new(8.0, 0.0)), 1.5);
        for i in 0..SIDE {
            let want = 8.0 + i as f32 * 3.0 + 1.5;
            assert!((bed.shown()[i][0] - want).abs() < 1.6, "{i}");
        }
        bed.shift(Vec2::new(-256.0, 0.0));
        let same: Vec<_> = slope(Vec2::new(8.0, 0.0));
        bed.sampled(Vec2::new(-248.0, 0.0), 192.0, same, 2.0);
        assert!((bed.shown()[20][0] - (8.0 + 61.5)).abs() < 0.1, "{}", bed.shown()[20][0]);
        // another quality's grid, or ground that is no number: as sampled
        bed.sampled(Vec2::ZERO, 256.0, flat(3.0), 3.0);
        assert_eq!(bed.shown()[0], [3.0, 20.0]);
    }
}
