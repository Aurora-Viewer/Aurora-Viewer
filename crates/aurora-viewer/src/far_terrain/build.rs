//! A patch's data, made in the background: its heights from the regions seen
//! before, or flat land told from sea by the map picture; its compressed
//! picture.

use super::heights::{RegionHeights, SAMPLES};
use super::survey::{self, COLORS, RegionSurvey};
use super::tiles::Pixels;
use super::tree::Key;
use aurora_render::far_terrain::{FarBlock, FarPatch, KEPT, PICTURE, SIDE, at};
use std::sync::Arc;

/// How far under the water what is no land at all lies (m): the sea covers
/// it, and the shader draws nothing that deep.
pub const VOID_DEPTH: f32 = 30.0;
/// A region never seen, where its picture shows land: that much over the water.
const LAND: f32 = 2.5;
/// And where it shows sea: that much under it.
const SEA: f32 = -8.0;

/// A region never seen rises to its neighbours' land over this many samples
/// (of 8 m) from their border.
const RISE: f32 = 20.0;

/// What is known of one region.
#[derive(Clone, Default)]
pub struct Known {
    /// There is a region.
    pub region: bool,
    pub heights: Option<Arc<RegionHeights>>,
    /// Its objects are shown as they are: no blocks for them.
    pub objects: bool,
    /// What was seen of it from above (`SURVEYED` patches only).
    pub survey: Option<Arc<RegionSurvey>>,
}

/// The largest patches (levels) with what was seen of their regions, and
/// with blocks on them: past that neither shows.
pub const SURVEYED: u32 = 3;
pub const BLOCKED: u32 = 2;

/// One patch to make.
pub struct Job {
    pub id: u64,
    pub key: Key,
    /// Its regions and one all around, row by row from the south-west.
    pub cells: Vec<Known>,
    pub pixels: Option<Arc<Pixels>>,
    pub water: f32,
}

/// How much a map pixel looks like open water (0..1): blue over green over
/// red, and dark, as the map server paints the sea.
pub fn sea_share([r, g, b]: [u8; 3]) -> f32 {
    let (r, g, b) = (f32::from(r), f32::from(g), f32::from(b));
    let blue = ((b - r - 18.0) / 30.0).clamp(0.0, 1.0);
    let over_green = ((b - g) / 12.0).clamp(0.0, 1.0);
    let dark = ((150.0 - r) / 30.0).clamp(0.0, 1.0);
    blue * over_green * dark
}

impl Job {
    /// Regions along the side of `cells`.
    fn across(&self) -> usize {
        self.key.side() as usize + 2
    }

    fn cell(&self, x: i64, y: i64) -> Option<&Known> {
        let (x, y) = (usize::try_from(x + 1).ok()?, usize::try_from(y + 1).ok()?);
        (x < self.across()).then(|| self.cells.get(y * self.across() + x))?
    }

    /// The height at a point of the patch's 8 m grid, None in the void. The
    /// vertices on a border belong to the region east or north of it; with
    /// none there they keep the western or southern one's own edge.
    fn sample(&self, i: i64, j: i64) -> Option<f32> {
        let n = SAMPLES as i64 - 1;
        let (cx, cy) = (i.div_euclid(n), j.div_euclid(n));
        let (x, y) = (i.rem_euclid(n), j.rem_euclid(n));
        let mut around = vec![(cx, cy, x, y)];
        if x == 0 {
            around.push((cx - 1, cy, n, y));
        }
        if y == 0 {
            around.push((cx, cy - 1, x, n));
        }
        if x == 0 && y == 0 {
            around.push((cx - 1, cy - 1, n, n));
        }
        let mut flat = false;
        for (cx, cy, x, y) in around {
            let Some(known) = self.cell(cx, cy).filter(|k| k.region) else {
                continue;
            };
            match &known.heights {
                Some(h) => {
                    let land = h.at(x as usize, y as usize);
                    // (a lake held over the sea, filled up to its water)
                    return Some(h.lake(self.water).map_or(land, |lake| land.max(lake)));
                }
                None => flat = true,
            }
        }
        flat.then(|| self.flat(i, j))
    }

    /// The height of a region never seen: land or sea from the map picture
    /// around the point, the land rising to what is known beside it (a
    /// mountain would end in a cliff).
    fn flat(&self, i: i64, j: i64) -> f32 {
        let n = SAMPLES as i64 - 1;
        let (cx, cy) = (i.div_euclid(n), j.div_euclid(n));
        let (x, y) = (i.rem_euclid(n), j.rem_euclid(n));
        let sea = self.sea(i, j);
        let plain = self.water + LAND + (SEA - LAND) * sea;
        let sides = [
            (cx - 1, cy, n, y, x),
            (cx + 1, cy, 0, y, n - x),
            (cx, cy - 1, x, n, y),
            (cx, cy + 1, x, 0, n - y),
        ];
        let (mut rise, mut weights) = (0.0, 0.0f32);
        for (cx, cy, x, y, away) in sides {
            let Some(h) = self.cell(cx, cy).and_then(|k| k.heights.as_ref()) else {
                continue;
            };
            let near = (1.0 - away as f32 / RISE).max(0.0);
            let weight = near * near * (3.0 - 2.0 * near);
            rise += weight * (h.at(x as usize, y as usize) - plain);
            weights += weight;
        }
        plain + rise / weights.max(1.0) * (1.0 - sea)
    }

    /// How much of the map picture around a point is sea (0..1).
    fn sea(&self, i: i64, j: i64) -> f32 {
        let Some(pixels) = &self.pixels else {
            return 1.0;
        };
        let n = i64::from(self.key.side()) * (SAMPLES as i64 - 1);
        let side = i64::from(PICTURE);
        let (px, py) = (i * side / n, side - j * side / n);
        let (mut sea, mut count) = (0.0, 0.0);
        for dy in -2..=2 {
            for dx in -2..=2 {
                sea += sea_share(pixels.at((px + dx).clamp(0, side - 1) as usize, (py + dy).clamp(0, side - 1) as usize));
                count += 1.0;
            }
        }
        sea / count
    }

    /// A vertex's height: the mean around it, as far as the next vertices.
    fn vertex(&self, i: i64, j: i64) -> Option<f32> {
        let step = 1i64 << (self.key.level - 1);
        let reach = step / 2;
        let stride = (step / 4).max(1) as usize;
        let (mut sum, mut count) = (0.0, 0u32);
        for dj in (-reach..=reach).step_by(stride) {
            for di in (-reach..=reach).step_by(stride) {
                if let Some(h) = self.sample(i * step + di, j * step + dj) {
                    sum += h;
                    count += 1;
                }
            }
        }
        // the void only where it has the most of it
        let of = (-reach..=reach).step_by(stride).count().pow(2) as u32;
        (count * 2 > of).then(|| sum / count as f32)
    }

    /// Anything to draw: a picture, or heights seen before.
    fn drawable(&self) -> bool {
        self.pixels.is_some() || self.cells.iter().any(|k| k.heights.is_some() || k.survey.is_some())
    }

    pub fn run(self) -> Option<FarPatch> {
        if !self.drawable() {
            return None;
        }
        let mut heights = Vec::with_capacity(KEPT * KEPT);
        for j in -1..=SIDE as i64 {
            for i in -1..=SIDE as i64 {
                heights.push(self.vertex(i, j).unwrap_or(self.water - VOID_DEPTH));
            }
        }
        let mut rgba = match &self.pixels {
            Some(p) => p.rgba().to_vec(),
            None => painted(&heights, self.water),
        };
        self.paste(&mut rgba);
        let blocks = self.blocks();
        let mips = aurora_render::build_mips(PICTURE, PICTURE, rgba, u32::MAX);
        FarPatch::new(self.id, heights, aurora_render::bc7::encode_opaque(&mips)?, blocks)
    }

    /// What was seen of the regions, over the map server's picture.
    fn paste(&self, rgba: &mut [u8]) {
        let side = self.key.side() as usize;
        let across = PICTURE as usize / side;
        for dy in 0..side {
            for dx in 0..side {
                let Some(seen) = self.cell(dx as i64, dy as i64).and_then(|k| k.survey.as_ref()) else {
                    continue;
                };
                let Some(colors) = seen.colors() else { continue };
                let (left, top) = (dx * across, (side - 1 - dy) * across);
                for row in 0..across {
                    for column in 0..across {
                        // (north up, the survey's squares south up)
                        if !seen.has(column * side, COLORS - 1 - row * side) {
                            continue;
                        }
                        let mut sum = [0u32; 3];
                        for y in 0..side {
                            for x in 0..side {
                                let from = ((row * side + y) * COLORS + column * side + x) * 3;
                                for (s, c) in sum.iter_mut().zip(&colors[from..from + 3]) {
                                    *s += u32::from(*c);
                                }
                            }
                        }
                        let to = ((top + row) * PICTURE as usize + left + column) * 4;
                        let count = (side * side) as u32;
                        for (k, s) in sum.into_iter().enumerate() {
                            rgba[to + k] = ((s + count / 2) / count) as u8;
                        }
                    }
                }
            }
        }
    }

    /// The blocks for what stands on the regions.
    fn blocks(&self) -> Vec<FarBlock> {
        if self.key.level > BLOCKED {
            return Vec::new();
        }
        let side = self.key.side();
        let mut all = Vec::new();
        for dy in 0..side {
            for dx in 0..side {
                let Some(known) = self.cell(i64::from(dx), i64::from(dy)) else {
                    continue;
                };
                let Some(seen) = known.survey.as_ref().filter(|_| !known.objects) else {
                    continue;
                };
                // (what stands in the sea stands on the sea)
                let ground = |x: f32, y: f32| {
                    let lake = known.heights.as_ref().and_then(|h| h.lake(self.water)).unwrap_or(self.water);
                    known.heights.as_ref().map_or(self.water, |h| h.between(x, y)).max(lake)
                };
                all.extend(seen.blocks(ground).iter().filter_map(|b| survey::weighed(b, (dx, dy), side)));
            }
        }
        survey::biggest(all)
    }
}

/// A picture for land the map server has none of: sand, grass and rock by
/// height.
fn painted(heights: &[f32], water: f32) -> Vec<u8> {
    let side = PICTURE as usize;
    let mut out = Vec::with_capacity(side * side * 4);
    for y in 0..side {
        for x in 0..side {
            let (i, j) = (x * (SIDE - 1) / side, (side - 1 - y) * (SIDE - 1) / side);
            let over = heights[at(i, j)] - water;
            let rgb: [u8; 3] = match over {
                h if h < 0.5 => [29, 71, 95],
                h if h < 3.0 => [158, 140, 102],
                h if h < 45.0 => [62, 86, 45],
                _ => [108, 106, 104],
            };
            out.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAND: [u8; 3] = [196, 180, 140];
    const WATER: [u8; 3] = [29, 71, 95];

    fn pixels(color: impl Fn(usize, usize) -> [u8; 3]) -> Option<Arc<Pixels>> {
        let side = PICTURE as usize;
        let mut rgba = Vec::new();
        for y in 0..side {
            for x in 0..side {
                let [r, g, b] = color(x, y);
                rgba.extend_from_slice(&[r, g, b, 255]);
            }
        }
        Pixels::new(rgba).map(Arc::new)
    }

    fn hill(h: f32) -> Known {
        Known {
            region: true,
            heights: RegionHeights::new(&[h; SAMPLES * SAMPLES], 20.0, 0).map(Arc::new),
            survey: None,
            objects: false,
        }
    }

    fn flat() -> Known {
        Known {
            region: true,
            heights: None,
            survey: None,
            objects: false,
        }
    }

    fn job(key: Key, cells: Vec<Known>, pixels: Option<Arc<Pixels>>) -> Job {
        Job {
            id: 1,
            key,
            cells,
            pixels,
            water: 20.0,
        }
    }

    const ONE: Key = Key { level: 1, x: 0, y: 0 };

    #[test]
    fn the_map_s_sea_is_told_from_its_land() {
        assert!(sea_share(WATER) > 0.9);
        assert!(sea_share([20, 60, 100]) > 0.9);
        for land in [SAND, [62, 86, 45], [120, 120, 120], [240, 240, 245], [60, 40, 30]] {
            assert!(sea_share(land) < 0.1, "{land:?}");
        }
    }

    #[test]
    fn neighbours_share_the_heights_of_their_border() {
        // a region and the one east of it, seen from both patches
        let mut west = vec![Known::default(); 9];
        west[4] = hill(50.0);
        west[5] = hill(90.0);
        let mut east = vec![Known::default(); 9];
        east[3] = hill(50.0);
        east[4] = hill(90.0);
        let (west, east) = (job(ONE, west, None), job(ONE, east, None));
        for j in 0..33 {
            assert_eq!(west.vertex(32, j), east.vertex(0, j), "{j}");
        }
        assert_eq!(west.vertex(32, 10), Some(90.0));
        assert_eq!(west.vertex(0, 10), Some(50.0));
    }

    #[test]
    fn a_lake_held_over_the_sea_is_filled_up_to_its_water() {
        // a lake bed at 30 m under its own water at 40 m, the sea at 20 m
        let lake = |sea: f32| {
            let mut cells = vec![Known::default(); 9];
            cells[4] = Known {
                heights: RegionHeights::new(&[30.0; SAMPLES * SAMPLES], 40.0, 0).map(Arc::new),
                ..hill(0.0)
            };
            Job {
                water: sea,
                ..job(ONE, cells, None)
            }
        };
        assert_eq!(lake(20.0).vertex(10, 10), Some(40.0));
        // its own sea: the bed as it is, under the water drawn there
        assert_eq!(lake(40.0).vertex(10, 10), Some(30.0));
        // land at the sea's level keeps its shore
        let mut cells = vec![Known::default(); 9];
        cells[4] = hill(15.0);
        assert_eq!(job(ONE, cells, None).vertex(10, 10), Some(15.0));
    }

    #[test]
    fn a_region_by_the_void_keeps_its_own_edge() {
        let mut cells = vec![Known::default(); 9];
        cells[4] = hill(50.0);
        let patch = job(ONE, cells, None).run().expect("patch");
        assert!(patch.range.iter().all(|h| (h - 50.0).abs() < 0.01), "{:?}", patch.range);
    }

    #[test]
    fn a_region_never_seen_is_a_plain_drawn_by_its_map() {
        // the west half is land
        let picture = pixels(|x, _| if x < 128 { SAND } else { WATER });
        let mut cells = vec![Known::default(); 9];
        cells[4] = flat();
        let patch = job(ONE, cells.clone(), picture).run().expect("patch");
        assert!((patch.heights[at(4, 16)] - 22.5).abs() < 0.1);
        assert!(patch.heights[at(28, 16)] < 20.0 - 4.0);
        // and nothing at all before its map has come
        assert!(job(ONE, cells, None).run().is_none());
    }

    #[test]
    fn a_region_never_seen_rises_to_the_land_beside_it() {
        let mut cells = vec![Known::default(); 9];
        cells[4] = flat();
        cells[3] = hill(120.0);
        let patch = job(ONE, cells.clone(), pixels(|_, _| SAND)).run().expect("patch");
        let row = |i: usize| patch.heights[at(i, 16)];
        assert!(row(0) > 119.0 && row(1) > 110.0, "{} {}", row(0), row(1));
        assert!((1..32).all(|i| row(i) <= row(i - 1) + 0.01), "down to the plain");
        assert!((row(30) - 22.5).abs() < 0.1);
        // the sea stays the sea
        let patch = job(ONE, cells, pixels(|_, _| WATER)).run().expect("patch");
        assert!(patch.heights[at(8, 16)] < 20.0);
    }

    #[test]
    fn north_is_at_the_top_of_the_picture() {
        let picture = pixels(|_, y| if y < 128 { SAND } else { WATER });
        let mut cells = vec![Known::default(); 9];
        cells[4] = flat();
        let patch = job(ONE, cells, picture).run().expect("patch");
        assert!(patch.heights[at(16, 28)] > 20.0, "the north is land");
        assert!(patch.heights[at(16, 4)] < 20.0, "the south is sea");
    }

    #[test]
    fn a_merged_patch_takes_each_of_its_regions() {
        let key = Key { level: 2, x: 0, y: 0 };
        let mut cells = vec![Known::default(); 16];
        cells[4 + 1] = hill(40.0);
        cells[8 + 2] = hill(80.0);
        let patch = job(key, cells, None).run().expect("patch");
        assert!((patch.heights[at(4, 4)] - 40.0).abs() < 0.1, "south-west");
        assert!((patch.heights[at(24, 24)] - 80.0).abs() < 0.1, "north-east");
        assert!(patch.heights[at(28, 4)] < 0.0, "the void, south-east");
    }
}
