//! Which patches cover the land around the camera: a quadtree over the
//! grid, whose levels are the map server's (a level L picture covers
//! 2^(L-1) regions a side).

use glam::Vec3;

/// The largest patch: 16 regions a side (4 km).
pub const LEVELS: u32 = 5;
/// A patch nearer than this many times its side is split in four.
const SPLIT: f32 = 2.5;

/// A patch: its level and south-west corner (256 m units).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Key {
    pub level: u32,
    pub x: u32,
    pub y: u32,
}

impl Key {
    /// Regions along its side.
    pub fn side(self) -> u32 {
        1 << (self.level - 1)
    }

    /// The patch of `level` a region is in.
    pub fn around(cell: (u32, u32), level: u32) -> Key {
        let n = 1u32 << (level - 1);
        Key {
            level,
            x: cell.0 - cell.0 % n,
            y: cell.1 - cell.1 % n,
        }
    }

    pub fn children(self) -> [Key; 4] {
        let (level, h) = (self.level - 1, self.side() / 2);
        [(0, 0), (h, 0), (0, h), (h, h)].map(|(x, y)| Key {
            level,
            x: self.x + x,
            y: self.y + y,
        })
    }

    /// Side (m).
    pub fn size(self) -> f32 {
        self.side() as f32 * 256.0
    }

    /// South-west corner (m) from `origin`, the agent's region's corner.
    pub fn corner(self, origin: (u32, u32)) -> [f32; 2] {
        [
            (i64::from(self.x) * 256 - i64::from(origin.0)) as f32,
            (i64::from(self.y) * 256 - i64::from(origin.1)) as f32,
        ]
    }

    /// How far it is from `eye`, over land of about `ground` (m).
    pub fn distance(self, origin: (u32, u32), eye: Vec3, ground: f32) -> f32 {
        let [x, y] = self.corner(origin);
        let side = self.size();
        let d = Vec3::new(
            (x - eye.x).max(eye.x - x - side).max(0.0),
            (y - eye.y).max(eye.y - y - side).max(0.0),
            (eye.z - ground).max(0.0),
        );
        d.length()
    }

    /// Whether it is too near to be drawn as one patch.
    pub fn splits(self, distance: f32) -> bool {
        self.level > 1 && distance < SPLIT * self.size()
    }
}

/// The largest patches within `reach` (m) of `eye`.
pub fn roots(origin: (u32, u32), eye: Vec3, reach: f32) -> Vec<Key> {
    let size = (256 << (LEVELS - 1)) as f64;
    let span = |at: f32, o: u32| {
        let at = f64::from(at) + f64::from(o);
        let lo = ((at - f64::from(reach)) / size).floor().max(0.0) as u32;
        let hi = ((at + f64::from(reach)) / size).floor().max(0.0) as u32;
        (lo, hi)
    };
    let ((x0, x1), (y0, y1)) = (span(eye.x, origin.0), span(eye.y, origin.1));
    let n = 1 << (LEVELS - 1);
    (y0..=y1)
        .flat_map(|y| {
            (x0..=x1).map(move |x| Key {
                level: LEVELS,
                x: x * n,
                y: y * n,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_children_cover_their_parent() {
        let key = Key {
            level: 3,
            x: 1000,
            y: 2000,
        };
        assert_eq!(key.side(), 4);
        let cells: u32 = key.children().iter().map(|k| k.side() * k.side()).sum();
        assert_eq!(cells, 16);
        for k in key.children() {
            assert_eq!(Key::around((k.x, k.y), 3), key);
            assert_eq!(Key::around((k.x, k.y), 2), k);
        }
    }

    #[test]
    fn places_are_from_the_agent_s_region() {
        let key = Key { level: 1, x: 999, y: 1002 };
        assert_eq!(key.corner((256_000, 256_000)), [-256.0, 512.0]);
        let eye = Vec3::new(128.0, 128.0, 20.0);
        assert_eq!(
            key.distance((256_000, 256_000), eye, 20.0),
            (128.0f32 * 128.0 + 384.0 * 384.0).sqrt()
        );
        // from high up, the height counts
        let here = Key {
            level: 1,
            x: 1000,
            y: 1000,
        };
        assert_eq!(here.distance((256_000, 256_000), Vec3::new(10.0, 10.0, 520.0), 20.0), 500.0);
    }

    #[test]
    fn near_patches_split_and_the_count_stays_small() {
        let origin = (256_000, 256_000);
        let eye = Vec3::new(128.0, 128.0, 60.0);
        fn count(key: Key, origin: (u32, u32), eye: Vec3, reach: f32) -> usize {
            let d = key.distance(origin, eye, 20.0);
            if d > reach {
                0
            } else if key.splits(d) {
                key.children().into_iter().map(|k| count(k, origin, eye, reach)).sum()
            } else {
                1
            }
        }
        for (reach, most) in [(4_000.0, 320), (8_000.0, 400), (16_000.0, 480)] {
            let n: usize = roots(origin, eye, reach).into_iter().map(|k| count(k, origin, eye, reach)).sum();
            assert!(n <= most, "{n} patches at {reach} m");
        }
    }

    #[test]
    fn the_grid_s_corner_is_no_trouble() {
        let keys = roots((0, 0), Vec3::new(10.0, 10.0, 30.0), 16_000.0);
        assert!(!keys.is_empty() && keys.len() < 64);
    }
}
