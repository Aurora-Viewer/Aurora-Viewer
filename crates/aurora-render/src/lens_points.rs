//! Where the pictures of a true lens (true_lens.rs) are taken from: points spread
//! evenly over its opening, whose sides and rim are those of the depth of field's
//! (`shaders/iris.wgsl`). Each stands for the patch of the opening nearer to it
//! than to the others: together they are the whole of it, once. Aurora's own.

use crate::types::{LENS_AROUND, LensPoint};
use glam::{Mat4, Vec2};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

/// The blur each picture has of its own, in distances between two points: enough to
/// join them.
const JOINED: f32 = 1.3;
/// The turn from a point to the next: never twice the same.
const GOLDEN_ANGLE: f32 = 2.399_963_2;

/// The shape of a lens's opening, as `DepthOfField` has it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Opening {
    /// Its sides: round under 3.
    pub blades: u32,
    /// -1 a soft edge, 0 even, 1 a bright ring.
    pub rim: f32,
}

/// The blur each of `count` pictures has of its own, as a share of the lens's.
pub fn own_blur(count: u32) -> f32 {
    JOINED * (PI / count.max(1) as f32).sqrt()
}

/// How many pictures leave each one that blur or less.
pub fn joined_by(own: f32) -> f32 {
    PI * (JOINED / own).powi(2)
}

/// How far an opening of `blades` sides goes at `angle` (y up), as a share of its
/// disk: a corner up, as `iris_edge` has it in an image, whose y goes down.
fn edge(blades: u32, angle: f32) -> f32 {
    if blades < 3 {
        return 1.0;
    }
    let side = TAU / blades as f32;
    let turn = (FRAC_PI_2 - angle).rem_euclid(side);
    (side * 0.5).cos() / (turn - side * 0.5).cos()
}

struct Points {
    count: u32,
    opening: Opening,
    /// How far they go: the lens is as wide as it should once each picture has its
    /// own blur, whose edge is soft.
    wide: f32,
}

impl Points {
    /// Over an even disk, then drawn in to the opening's sides: how far, the angle,
    /// and how far the opening goes there.
    fn polar(&self, k: u32) -> (f32, f32, f32) {
        let r = ((k as f32 + 0.5) / self.count.max(1) as f32).sqrt();
        let angle = k as f32 * GOLDEN_ANGLE;
        (r, angle, edge(self.opening.blades, angle))
    }

    fn at(&self, k: u32) -> Vec2 {
        let (r, angle, side) = self.polar(k);
        Vec2::from_angle(angle) * (r * side * self.wide)
    }

    /// (Drawn in to the sides, the points are closer there: each stands for less.)
    fn area(&self, k: u32) -> f32 {
        self.polar(k).2.powi(2)
    }

    /// (The rim's floor is `iris_light`'s.)
    fn light(&self, k: u32) -> f32 {
        let (r, ..) = self.polar(k);
        (1.0 + self.opening.rim * (2.0 * r * r - 1.0)).max(0.15) * self.area(k)
    }
}

/// How far a lamp of a pixel or two is spread around each of `count` points (one
/// standard deviation, in radii of the lens). It is in some of the pictures only, as it
/// falls between their pixels: on the patches of these alone, its disc has holes.
pub(crate) fn spread(count: u32) -> f32 {
    // (in distances between two points; and what hides a part of the lens still shows)
    const WIDE: f32 = 1.6;
    const MOST: f32 = 0.35;
    (WIDE * (PI / count.max(1) as f32).sqrt()).min(MOST)
}

/// The places a side of [`evenness`] has.
pub(crate) const EVEN: usize = 24;

/// What all the points of a picture give together of a lamp they are spread for, at
/// `EVEN` x `EVEN` places of the square around the lens, row by row from below: each
/// one's share there is out of this.
pub(crate) fn evenness(count: u32, opening: Opening) -> [f32; EVEN * EVEN] {
    let points: Vec<LensPoint> = (0..count).map(|k| lens_point(count, k, opening)).collect();
    let steep = 0.5 / spread(count).powi(2);
    std::array::from_fn(|i| {
        let place = |i: usize| i as f32 / (EVEN - 1) as f32 * 2.0 - 1.0;
        let e = Vec2::new(place(i % EVEN), place(i / EVEN));
        points
            .iter()
            .map(|p| p.area * (-steep * e.distance_squared(p.at.into())).exp())
            .sum()
    })
}

/// The `nth` of `count` points of a lens; its `highlights`, `circle`, `pixel` and
/// `middle` are left to say.
pub fn lens_point(count: u32, nth: u32, opening: Opening) -> LensPoint {
    let own = own_blur(count);
    // (from the rim to the middle: what is drawn over the picture is, with the last)
    let nth = count.saturating_sub(1).saturating_sub(nth);
    let points = Points {
        count,
        opening,
        wide: (1.0 - own * own * 2.0 / 3.0).max(0.25).sqrt(),
    };
    let light: f32 = (0..count).map(|k| points.light(k)).sum();
    // (as they fall, their middle is a little off the lens's: what is out of focus
    // would shift)
    let middle = (0..count).map(|k| points.at(k) * points.light(k)).sum::<Vec2>() / light;
    let me = points.at(nth) - middle;
    let mut others: Vec<Vec2> = (0..count).filter(|k| *k != nth).map(|k| points.at(k) - middle).collect();
    others.sort_by(|a, b| me.distance_squared(*a).total_cmp(&me.distance_squared(*b)));
    LensPoint {
        count,
        at: me.to_array(),
        weight: points.light(nth) / light,
        // (fewer than there are places: the rest is out of every patch)
        around: std::array::from_fn::<_, LENS_AROUND, _>(|k| others.get(k).map_or([9.0; 2], Vec2::to_array)),
        area: points.area(nth),
        blades: opening.blades,
        rim: opening.rim,
        highlights: 0.0,
        circle: [0.0; 2],
        pixel: 1.0,
        middle: Mat4::IDENTITY,
        middle_proj: Mat4::IDENTITY,
        radius: 0.0,
    }
}

/// How far the patch of `point` goes from it at most, in radii of the lens: nearer
/// to it than to each of its neighbours, within the opening.
pub(crate) fn patch_reach(point: &LensPoint) -> f32 {
    let me = Vec2::from(point.at);
    // From the point: a square around the whole lens, cut by the middle line of each
    // neighbour.
    let mut patch: Vec<Vec2> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
        .map(|c| Vec2::from(c) * 2.5)
        .into();
    let lines = point
        .around
        .iter()
        .map(|a| Vec2::from(*a) - me)
        .filter(|to| to.length_squared() > 0.0);
    for to in lines.clone() {
        patch = cut(&patch, |p| to.length_squared() * 0.5 - to.dot(p));
    }
    // The farthest place in it and in the disk the opening is in: a corner, where a side
    // leaves the disk, or the disk's own farthest one.
    let mut most = 0.0f32;
    for (k, &a) in patch.iter().enumerate() {
        let way = patch[(k + 1) % patch.len()] - a;
        if (me + a).length_squared() <= 1.0 {
            most = most.max(a.length());
        }
        let (square, half) = (way.length_squared(), way.dot(me + a));
        let root = half * half - square * ((me + a).length_squared() - 1.0);
        if square > 0.0 && root >= 0.0 {
            let ends = [-root.sqrt(), root.sqrt()].map(|r| (r - half) / square);
            for t in ends.into_iter().filter(|t| (0.0..=1.0).contains(t)) {
                most = most.max((a + way * t).length());
            }
        }
    }
    let across = -me - me.try_normalize().unwrap_or(Vec2::X);
    if lines.clone().all(|to| to.dot(across) <= to.length_squared() * 0.5) {
        most = most.max(across.length());
    }
    most
}

/// The part of a convex `patch` where `side` is not negative.
fn cut(patch: &[Vec2], side: impl Fn(Vec2) -> f32) -> Vec<Vec2> {
    let mut left = Vec::with_capacity(patch.len() + 1);
    for (k, &a) in patch.iter().enumerate() {
        let b = patch[(k + 1) % patch.len()];
        let (x, y) = (side(a), side(b));
        if x >= 0.0 {
            left.push(a);
        }
        if (x >= 0.0) != (y >= 0.0) {
            left.push(a + (b - a) * (x / (x - y)));
        }
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All that is nearer to a point than to the others is within its reach: past it, a
    /// lamp's patch was cut at a corner.
    #[test]
    fn a_patch_is_within_its_reach() {
        for (count, opening) in [
            (32, Opening::default()),
            (128, Opening { blades: 5, rim: 0.0 }),
            (256, Opening::default()),
        ] {
            let points: Vec<LensPoint> = (0..count).map(|k| lens_point(count, k, opening)).collect();
            let at = |p: &LensPoint| Vec2::from(p.at);
            let mut farthest = vec![0.0f32; points.len()];
            for i in 0..900 * 900 {
                let place = Vec2::new((i % 900) as f32, (i / 900) as f32) / 899.0 * 2.0 - 1.0;
                if place.length() > 1.0 {
                    continue;
                }
                let near = (0..points.len()).min_by(|a, b| {
                    let far = |k: usize| at(&points[k]).distance_squared(place);
                    far(*a).total_cmp(&far(*b))
                });
                let k = near.expect("points");
                farthest[k] = farthest[k].max(at(&points[k]).distance(place));
            }
            for (p, far) in points.iter().zip(farthest) {
                let reach = patch_reach(p);
                assert!(reach >= far - 1e-4, "{count}: {far} at {:?}, past {reach}", p.at);
                // (nor much more than there is: it is what is drawn for each lamp)
                assert!(reach < far + 0.01, "{count}: {reach} for {far} at {:?}", p.at);
            }
        }
    }

    const SHAPES: [Opening; 5] = [
        Opening { blades: 0, rim: 0.0 },
        Opening { blades: 6, rim: 0.0 },
        Opening { blades: 5, rim: 0.6 },
        Opening { blades: 0, rim: -1.0 },
        Opening { blades: 9, rim: 1.0 },
    ];

    #[test]
    fn the_points_share_the_light_out() {
        for opening in SHAPES {
            for n in [32, 128, 256] {
                let all: Vec<LensPoint> = (0..n).map(|k| lens_point(n, k, opening)).collect();
                let light: f32 = all.iter().map(|p| p.weight).sum();
                assert!((light - 1.0).abs() < 1e-4, "{opening:?}, {n}: {light}");
                assert!(all.iter().all(|p| p.weight > 0.0 && p.count == n));
                assert!(all.iter().all(|p| (p.blades, p.rim) == (opening.blades, opening.rim)));
                // what is out of focus does not shift
                let middle = all.iter().map(|p| Vec2::from(p.at) * p.weight).sum::<Vec2>();
                assert!(middle.length() < 1e-3, "{opening:?}, {n}: {middle}");
            }
        }
    }

    /// What is drawn over the picture is drawn with its last point: by the view of the
    /// middle, or nearly.
    #[test]
    fn the_last_point_is_in_the_middle() {
        for count in [32, 128, 256] {
            let far = |nth| Vec2::from(lens_point(count, nth, Opening::default()).at).length();
            let last = far(count - 1);
            assert!(last < 0.2 && (0..count - 1).all(|k| far(k) > last), "{count}: {last}");
        }
    }

    #[test]
    fn the_points_reach_the_edge_of_the_lens() {
        for n in [32, 128, 256] {
            let all = || (0..n).map(|k| lens_point(n, k, Opening::default()));
            let far = all().map(|p| Vec2::from(p.at).length()).fold(0.0, f32::max);
            assert!((0.9..=1.0).contains(&far), "{n}: {far}");
            // as wide, once each has its own soft blur, as an even disk of radius 1
            let own = own_blur(n);
            let spread: f32 = all()
                .map(|p| p.weight * (Vec2::from(p.at).length_squared() + own * own / 3.0))
                .sum();
            assert!((spread - 0.5).abs() < 0.02, "{n}: {spread}");
        }
        // a corner up, as the depth of field's: none of five sides is as far down
        let five = Opening { blades: 5, rim: 0.0 };
        let ys: Vec<f32> = (0..256).map(|k| lens_point(256, k, five).at[1]).collect();
        let (low, high) = ys.iter().fold((0.0f32, 0.0f32), |(l, h), y| (l.min(*y), h.max(*y)));
        assert!(high > 0.88 && low > -0.85, "from {low} to {high}");
    }

    /// A lamp spread around each point is as bright all over the opening, whatever its
    /// sides, read from the table as the shader does.
    #[test]
    fn a_lamp_that_is_spread_is_even() {
        for opening in SHAPES {
            for n in [32, 128, 256] {
                let all: Vec<LensPoint> = (0..n).map(|k| lens_point(n, k, opening)).collect();
                let (table, wide) = (evenness(n, opening), spread(n));
                let read = |e: Vec2| {
                    let p = ((e * 0.5 + 0.5) * (EVEN - 1) as f32).clamp(Vec2::ZERO, Vec2::splat(EVEN as f32 - 1.001));
                    let (c, f) = (p.floor(), p - p.floor());
                    let at = |x: usize, y: usize| table[(c.y as usize + y) * EVEN + c.x as usize + x];
                    let row = |y: usize| at(0, y) * (1.0 - f.x) + at(1, y) * f.x;
                    row(0) * (1.0 - f.y) + row(1) * f.y
                };
                for k in 0..400 {
                    let angle = k as f32 * 1.7;
                    let e = Vec2::from_angle(angle) * ((k as f32 / 400.0).sqrt() * 0.98 * edge(opening.blades, angle));
                    let share = |p: &LensPoint| {
                        let far = e.distance_squared(p.at.into());
                        if far > (3.0 * wide).powi(2) {
                            0.0
                        } else {
                            p.area * (-0.5 * far / (wide * wide)).exp()
                        }
                    };
                    let light = all.iter().map(share).sum::<f32>() / read(e);
                    assert!((0.97..1.02).contains(&light), "{opening:?}, {n}: {light} at {e}");
                }
            }
        }
    }

    #[test]
    fn a_point_knows_its_neighbours() {
        let n = 64;
        let all: Vec<LensPoint> = (0..n).map(|k| lens_point(n, k, Opening::default())).collect();
        for p in &all {
            let me = Vec2::from(p.at);
            let told: Vec<f32> = p.around.iter().map(|a| me.distance(Vec2::from(*a))).collect();
            let mut near: Vec<f32> = all.iter().map(|a| me.distance(a.at.into())).filter(|d| *d > 0.0).collect();
            near.sort_by(f32::total_cmp);
            for (told, near) in told.iter().zip(&near) {
                assert!((told - near).abs() < 1e-5, "{told} for {near}");
            }
        }
    }

    /// A place of the opening is in one patch, no farther from its point than it is
    /// told.
    #[test]
    fn the_patches_cover_the_lens() {
        for n in [32, 128] {
            let all: Vec<(LensPoint, f32)> = (0..n)
                .map(|k| lens_point(n, k, Opening::default()))
                .map(|p| (p, patch_reach(&p)))
                .collect();
            for k in 0..500 {
                let e = Vec2::from_angle(k as f32 * 1.7) * (k as f32 / 500.0).sqrt();
                let far = |p: &LensPoint| e.distance(p.at.into());
                let (own, reach) = all.iter().min_by(|a, b| far(&a.0).total_cmp(&far(&b.0))).expect("some");
                assert!(far(own) <= reach + 0.02, "{n}: {} of {reach} at {e}", far(own));
                let nearer = own.around.iter().any(|a| e.distance(Vec2::from(*a)) < far(own) - 1e-6);
                assert!(!nearer, "its neighbours say so too");
            }
        }
    }
}
