//! What was seen of a region from above (`aurora_render::far_survey`), kept
//! small on this PC like its heights: the colours of its land and of what
//! stands on it, without what hangs over it, and how high the buildings are.
//!
//! A region is surveyed by squares of 64 m, each while it is loaded within
//! the draw distance: a whole region rarely is. Only what this viewer draws
//! is looked at, and nothing leaves this PC.

use super::heights::{Cell, Kept, STEP};
use aurora_render::far_survey::{CUTS, PIXELS, Picture};
use aurora_render::far_terrain::{BLOCKS, FarBlock};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Squares along a region's side, and theirs (m).
pub const SQUARES: u32 = 4;
pub const SQUARE: f32 = 64.0;
/// Colours along a region's side: one a metre, as the map server's.
pub const COLORS: usize = 256;
/// Heights along it: one every two metres.
pub const TOPS: usize = 128;
/// A height's unit (m), and the least that counts as standing (m).
const UNIT: f32 = 0.5;
const STANDS: f32 = 2.5;
/// A cut is gone past only when what it shows reaches that much of it: what
/// hangs higher has air under it.
const FILLED: f32 = 0.65;
/// How far a block's heights may differ (units).
const FLAT: u8 = 3;
/// The most of a square whose textures may still be loading.
const LOADING: f32 = 0.03;
/// The quality of the colours kept (JPEG).
const QUALITY: u8 = 92;

/// A square is surveyed once it has been in range this long, with nothing
/// left to build, and again after that long.
const SETTLED: Duration = Duration::from_secs(12);
const AGAIN: Duration = Duration::from_secs(15 * 60);
const BETWEEN: Duration = Duration::from_millis(1500);
/// A survey that never came back is given up.
const LOST: Duration = Duration::from_secs(10);

/// What is kept of a region.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionSurvey {
    /// The squares surveyed, a bit each, row by row from the south-west.
    pub squares: u16,
    /// When it was last added to (seconds since 1970).
    pub seen: u64,
    /// The colours, north up (JPEG of `COLORS` square).
    jpeg: Vec<u8>,
    /// How high what stands there is over the ground (`UNIT`s), south up.
    tops: Vec<u8>,
}

impl RegionSurvey {
    /// The region's colours (RGB, north up).
    pub fn colors(&self) -> Option<Vec<u8>> {
        let image = image::load_from_memory_with_format(&self.jpeg, image::ImageFormat::Jpeg)
            .ok()?
            .to_rgb8();
        (image.dimensions() == (COLORS as u32, COLORS as u32)).then(|| image.into_raw())
    }

    /// Whether a place of the region (m) was surveyed.
    pub fn has(&self, x: usize, y: usize) -> bool {
        let side = COLORS / SQUARES as usize;
        self.squares & (1 << (y / side * SQUARES as usize + x / side)) != 0
    }

    /// This survey with one more square in it.
    pub fn with(old: Option<&RegionSurvey>, square: (u32, u32), seen: u64, new: &Square) -> Option<RegionSurvey> {
        let mut colors = old.and_then(RegionSurvey::colors).unwrap_or_else(|| vec![0; COLORS * COLORS * 3]);
        let mut tops = old.map_or_else(|| vec![0; TOPS * TOPS], |o| o.tops.clone());
        let side = COLORS / SQUARES as usize;
        // (north up: the square's first row is its north edge)
        let (x0, y0) = (square.0 as usize * side, (SQUARES as usize - 1 - square.1 as usize) * side);
        for row in 0..side {
            let from = row * side * 3;
            let to = ((y0 + row) * COLORS + x0) * 3;
            colors
                .get_mut(to..to + side * 3)?
                .copy_from_slice(new.colors.get(from..from + side * 3)?);
        }
        let half = side / 2;
        let (x0, y0) = (square.0 as usize * half, square.1 as usize * half);
        for row in 0..half {
            let from = row * half;
            let to = (y0 + row) * TOPS + x0;
            tops.get_mut(to..to + half)?.copy_from_slice(new.tops.get(from..from + half)?);
        }
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, QUALITY)
            .encode(&colors, COLORS as u32, COLORS as u32, image::ExtendedColorType::Rgb8)
            .ok()?;
        Some(RegionSurvey {
            squares: old.map_or(0, |o| o.squares) | 1 << (square.1 * SQUARES + square.0),
            seen,
            jpeg,
            tops,
        })
    }

    /// The blocks of what stands on the region, the biggest first; `ground`
    /// gives the land's height at a place of it (m).
    pub fn blocks(&self, ground: impl Fn(f32, f32) -> f32) -> Vec<Block> {
        let mut out = blocks(&self.tops);
        for b in &mut out {
            // the lowest of the land under it: no gap on a slope
            let (x0, y0) = (b.x * 2, b.y * 2);
            let (x1, y1) = (x0 + b.w * 2, y0 + b.h * 2);
            let corners = [(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(|(x, y)| ground(x as f32, y as f32));
            let mean = corners.iter().sum::<f32>() / 4.0;
            b.foot = corners.iter().copied().fold(f32::MAX, f32::min);
            b.top += mean;
        }
        out
    }
}

/// A block on a region: its corner and sides (2 m), its foot and top (m).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Block {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    pub foot: f32,
    pub top: f32,
}

impl Block {
    fn volume(&self) -> f32 {
        (self.w * self.h) as f32 * (self.top - self.foot)
    }

    /// As its patch draws it: `at` the region's place in the patch, which is
    /// `side` regions wide.
    pub fn on_patch(&self, at: (u32, u32), side: u32) -> Option<FarBlock> {
        let unit = |v: usize| (v * 2) as f32 / side as f32;
        let (x, y) = (
            unit(self.x) + (at.0 * 256) as f32 / side as f32,
            unit(self.y) + (at.1 * 256) as f32 / side as f32,
        );
        let whole = |v: f32| v.round().clamp(0.0, 255.0) as u8;
        let (w, h) = (whole(unit(self.w)), whole(unit(self.h)));
        (w > 0 && h > 0).then(|| FarBlock {
            x: whole(x),
            y: whole(y),
            w,
            h,
            foot: self.foot,
            top: self.top,
        })
    }
}

/// The biggest blocks of several regions, as one patch draws them.
pub fn biggest(mut blocks: Vec<(f32, FarBlock)>) -> Vec<FarBlock> {
    blocks.sort_by(|a, b| b.0.total_cmp(&a.0));
    blocks.truncate(BLOCKS);
    blocks.into_iter().map(|(_, b)| b).collect()
}

/// A block with its volume on the patch (`biggest`).
pub fn weighed(b: &Block, at: (u32, u32), side: u32) -> Option<(f32, FarBlock)> {
    Some((b.volume(), b.on_patch(at, side)?))
}

/// Rectangles of about the same height, the biggest first, with the heights
/// over the ground (m) in `top`.
fn blocks(tops: &[u8]) -> Vec<Block> {
    let least = (STANDS / UNIT) as u8;
    let mut done = vec![false; tops.len()];
    let at = |x: usize, y: usize| tops.get(y * TOPS + x).copied().unwrap_or(0);
    let mut out = Vec::new();
    for y in 0..TOPS {
        for x in 0..TOPS {
            let first = at(x, y);
            if first < least || done[y * TOPS + x] {
                continue;
            }
            let like = |x: usize, y: usize, done: &[bool]| !done[y * TOPS + x] && at(x, y) >= least && at(x, y).abs_diff(first) <= FLAT;
            let mut w = 1;
            while x + w < TOPS && like(x + w, y, &done) {
                w += 1;
            }
            let mut h = 1;
            while y + h < TOPS && (x..x + w).all(|x| like(x, y + h, &done)) {
                h += 1;
            }
            let mut sum = 0u32;
            for by in y..y + h {
                for bx in x..x + w {
                    done[by * TOPS + bx] = true;
                    sum += u32::from(at(bx, by));
                }
            }
            // a post or a lone tree says little from afar
            if w * h < 3 {
                continue;
            }
            out.push(Block {
                x,
                y,
                w,
                h,
                foot: 0.0,
                top: sum as f32 / (w * h) as f32 * UNIT,
            });
        }
    }
    out.sort_by(|a, b| b.volume().total_cmp(&a.volume()));
    out.truncate(BLOCKS * 2);
    out
}

/// One square taken from its pictures: colours (RGB, one a metre, north up)
/// and heights over the ground (two metres, south up).
#[derive(Debug, Clone, PartialEq)]
pub struct Square {
    pub colors: Vec<u8>,
    pub tops: Vec<u8>,
}

/// How high what stands at a pixel is (m), and the layer its colour is of:
/// from the lowest cut up, as long as what is under fills it.
fn standing(base: f32, tops: &[f32]) -> (f32, usize) {
    let (mut height, mut layer) = (0.0, 0);
    for (k, (&cut, &top)) in CUTS.iter().zip(tops).enumerate() {
        let over = top - base;
        if over > height && over >= 0.25 {
            (height, layer) = (over, k + 1);
        }
        if height < cut * FILLED {
            break;
        }
    }
    (height, layer)
}

impl Square {
    /// None when the pictures are not the size asked, the ground is not all
    /// there, or too much of it is still loading.
    pub fn of(picture: &Picture) -> Option<Square> {
        let side = PIXELS as usize;
        let ground = picture.layers.first()?;
        let whole = |l: &aurora_render::far_survey::Layer| l.rgba.len() == side * side * 4 && l.heights.len() == side * side;
        if picture.layers.len() != CUTS.len() + 1 || !picture.layers.iter().all(whole) {
            return None;
        }
        if ground.heights.iter().any(|h| !(-1000.0..10_000.0).contains(h)) {
            return None;
        }
        let mut heights = Vec::with_capacity(side * side);
        let mut rgb = Vec::with_capacity(side * side);
        let mut loading = 0;
        for p in 0..side * side {
            let base = ground.heights[p].max(picture.water);
            let mut tops = [0.0f32; CUTS.len()];
            for (top, layer) in tops.iter_mut().zip(&picture.layers[1..]) {
                *top = layer.heights[p];
            }
            let (height, layer) = standing(base, &tops);
            heights.push(height);
            let c = &picture.layers[layer].rgba[p * 4..p * 4 + 4];
            loading += u32::from(c[3] == 0);
            rgb.push([c[0], c[1], c[2]]);
        }
        if loading as f32 > LOADING * (side * side) as f32 {
            return None;
        }
        // two pixels a metre
        let half = side / 2;
        let mut colors = Vec::with_capacity(half * half * 3);
        for y in 0..half {
            for x in 0..half {
                let mut sum = [0u32; 3];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    for (s, c) in sum.iter_mut().zip(rgb[(y * 2 + dy) * side + x * 2 + dx]) {
                        *s += u32::from(c);
                    }
                }
                colors.extend(sum.map(|s| ((s + 2) / 4) as u8));
            }
        }
        // four pixels by four a height: most of them standing, or nothing
        let cells = side / 4;
        let mut tops = Vec::with_capacity(cells * cells);
        for y in 0..cells {
            for x in 0..cells {
                let row = cells - 1 - y;
                let mut seen: Vec<f32> = (0..16)
                    .map(|k| heights[(row * 4 + k / 4) * side + x * 4 + k % 4])
                    .filter(|h| *h >= STANDS)
                    .collect();
                if seen.len() < 8 {
                    tops.push(0);
                    continue;
                }
                seen.sort_by(f32::total_cmp);
                tops.push((seen[seen.len() / 2] / UNIT).round().min(255.0) as u8);
            }
        }
        Some(Square { colors, tops })
    }
}

const MAGIC: [u8; 4] = *b"AFSV";
const VERSION: u16 = 1;

impl Kept for RegionSurvey {
    const EXTENSION: &'static str = "survey";

    fn encode(&self, key: u64, handle: u64) -> Vec<u8> {
        let mut out = Vec::with_capacity(40 + self.tops.len() + self.jpeg.len());
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&self.squares.to_le_bytes());
        out.extend_from_slice(&key.to_le_bytes());
        out.extend_from_slice(&handle.to_le_bytes());
        out.extend_from_slice(&self.seen.to_le_bytes());
        out.extend_from_slice(&self.tops);
        out.extend_from_slice(&self.jpeg);
        out
    }

    fn decode(data: &[u8], key: u64, handle: u64) -> Option<RegionSurvey> {
        let u16_at = |at: usize| Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?));
        let u64_at = |at: usize| Some(u64::from_le_bytes(data.get(at..at + 8)?.try_into().ok()?));
        if data.get(..4)? != MAGIC || u16_at(4)? != VERSION || u64_at(8)? != key || u64_at(16)? != handle {
            return None;
        }
        let body = 32 + TOPS * TOPS;
        let survey = RegionSurvey {
            squares: u16_at(6)?,
            seen: u64_at(24)?,
            tops: data.get(32..body)?.to_vec(),
            jpeg: data.get(body..)?.to_vec(),
        };
        // (a picture cut short is found here, not at each patch)
        survey.colors().is_some().then_some(survey)
    }

    fn same(&self, other: &Self) -> bool {
        self.squares == other.squares && self.tops == other.tops && self.jpeg == other.jpeg
    }
}

/// A square of the grid: its region and its place there.
pub type Place = (Cell, (u32, u32));

/// Chooses the squares to survey, one at a time.
#[derive(Default)]
pub struct Rounds {
    /// Since when each square is in range.
    in_range: HashMap<Place, Instant>,
    /// When each was last surveyed, this session.
    done: HashMap<Place, Instant>,
    last: Option<Instant>,
    /// The one asked for: its number, its place, when.
    asked: Option<(u64, Place, Instant)>,
    next: u64,
}

/// What `Rounds` goes by.
pub struct Around<'a> {
    pub now: Instant,
    /// The camera's place on the grid (m), and how high it is over the sea.
    pub eye: (f64, f64),
    pub over_sea: f32,
    pub draw_distance: f32,
    /// The real land (`Scene::land_chunks`).
    pub land: &'a HashMap<Cell, [u32; 2]>,
    /// Nothing is left to build around.
    pub quiet: bool,
}

impl Rounds {
    /// The next square to survey, with its number.
    pub fn next(&mut self, a: &Around) -> Option<(u64, Place)> {
        if self.asked.is_some_and(|(_, _, t)| a.now.duration_since(t) > LOST) {
            self.asked = None;
        }
        if self.asked.is_some() || self.last.is_some_and(|t| a.now.duration_since(t) < BETWEEN) {
            return None;
        }
        self.last = Some(a.now);
        let near = self.near(a);
        self.in_range.retain(|place, _| near.iter().any(|(_, p)| p == place));
        for (_, place) in &near {
            self.in_range.entry(*place).or_insert(a.now);
        }
        if !a.quiet {
            return None;
        }
        let place = near
            .into_iter()
            .filter(|(_, p)| self.in_range.get(p).is_some_and(|t| a.now.duration_since(*t) >= SETTLED))
            .filter(|(_, p)| self.done.get(p).is_none_or(|t| a.now.duration_since(*t) >= AGAIN))
            .min_by(|a, b| a.0.total_cmp(&b.0))?
            .1;
        self.next += 1;
        self.asked = Some((self.next, place, a.now));
        Some((self.next, place))
    }

    /// The squares wholly within the draw distance, with all their land.
    fn near(&self, a: &Around) -> Vec<(f64, Place)> {
        let mut out = Vec::new();
        for (&cell, mask) in a.land {
            for k in 0..SQUARES * SQUARES {
                let (sx, sy) = (k % SQUARES, k / SQUARES);
                let x = f64::from(cell.0 * 256) + f64::from(sx) * f64::from(SQUARE);
                let y = f64::from(cell.1 * 256) + f64::from(sy) * f64::from(SQUARE);
                let side = f64::from(SQUARE);
                let farthest =
                    ((x - a.eye.0).abs().max((x + side - a.eye.0).abs())).hypot((y - a.eye.1).abs().max((y + side - a.eye.1).abs()));
                if farthest.hypot(f64::from(a.over_sea)) > f64::from(a.draw_distance) {
                    continue;
                }
                // its four chunks of 32 m
                let whole = [(0, 0), (1, 0), (0, 1), (1, 1)].iter().all(|(dx, dy)| {
                    let bit = (sy * 2 + dy) * 8 + sx * 2 + dx;
                    mask[(bit / 32) as usize] & (1 << (bit % 32)) != 0
                });
                if whole {
                    out.push((farthest, (cell, (sx, sy))));
                }
            }
        }
        out
    }

    /// A square came back of no use: later.
    pub fn put_off(&mut self, place: Place, now: Instant) {
        self.done.remove(&place);
        self.in_range.insert(place, now);
    }

    /// A survey came back: the square it is of.
    pub fn back(&mut self, tag: u64, now: Instant) -> Option<Place> {
        let (_, place, _) = self.asked.filter(|(t, _, _)| *t == tag)?;
        self.asked = None;
        self.done.insert(place, now);
        Some(place)
    }
}

/// Metres of a region under a place of the 8 m grid.
pub fn sample_at(x: f32) -> (usize, f32) {
    let at = (x / STEP as f32).clamp(0.0, 32.0);
    let whole = (at as usize).min(31);
    (whole, at - whole as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_render::far_survey::Layer;

    #[test]
    fn what_hangs_in_the_air_is_left_out_and_towers_are_kept() {
        let none = -1.0e9;
        // a sign 60 m over bare land: only in the highest cut
        assert_eq!(standing(20.0, &[none, none, none, 80.0]), (0.0, 0));
        // a house, and a skybox over it
        assert_eq!(standing(20.0, &[26.0, 26.0, 26.0, 100.0]), (6.0, 1));
        // a tower of 80 m, floor by floor
        assert_eq!(standing(20.0, &[31.0, 43.0, 67.0, 100.0]), (80.0, 4));
        // a tower of 20 m
        assert_eq!(standing(20.0, &[31.5, 40.0, 40.0, 40.0]), (20.0, 2));
        // bare land, the sea
        assert_eq!(standing(20.0, &[none; 4]), (0.0, 0));
        assert_eq!(standing(20.0, &[20.1; 4]), (0.0, 0));
    }

    const SIDE: usize = PIXELS as usize;

    /// Green land at 22 m; a red box of 10 m over its west half, a blue sign
    /// hanging 70 m over the north-east.
    fn picture() -> Picture {
        let layer = |f: &dyn Fn(usize, usize) -> Option<([u8; 3], f32)>| {
            let mut l = Layer {
                rgba: Vec::new(),
                heights: Vec::new(),
            };
            for y in 0..SIDE {
                for x in 0..SIDE {
                    match f(x, y) {
                        Some(([r, g, b], h)) => {
                            l.rgba.extend_from_slice(&[r, g, b, 255]);
                            l.heights.push(h);
                        }
                        None => {
                            l.rgba.extend_from_slice(&[0; 4]);
                            l.heights.push(-1.0e9);
                        }
                    }
                }
            }
            l
        };
        let house = |x: usize, _: usize| (x < SIDE / 2).then_some(([200, 20, 20], 32.0));
        let high = |x: usize, y: usize| {
            if x >= SIDE / 2 && y < SIDE / 2 {
                Some(([20, 20, 220], 92.0))
            } else {
                house(x, y)
            }
        };
        Picture {
            tag: 1,
            water: 20.0,
            layers: vec![
                layer(&|_, _| Some(([20, 160, 20], 22.0))),
                layer(&house),
                layer(&house),
                layer(&house),
                layer(&high),
            ],
        }
    }

    #[test]
    fn a_square_keeps_the_house_and_the_land_under_the_sign() {
        let s = Square::of(&picture()).expect("square");
        let color = |x: usize, y: usize| {
            let k = (y * 64 + x) * 3;
            [s.colors[k], s.colors[k + 1], s.colors[k + 2]]
        };
        assert_eq!(color(5, 5), [200, 20, 20]);
        assert_eq!(color(50, 5), [20, 160, 20], "the land, not the sign");
        assert_eq!(color(50, 60), [20, 160, 20]);
        assert_eq!(s.tops[3], 20, "10 m");
        assert_eq!(s.tops[31 * 32 + 30], 0);
        // broken pictures are no square
        let mut p = picture();
        p.layers.pop();
        assert!(Square::of(&p).is_none());
        let mut p = picture();
        p.layers[0].heights[7] = -1.0e9;
        assert!(Square::of(&p).is_none(), "land missing");
        let mut p = picture();
        for c in p.layers[0].rgba.as_chunks_mut::<4>().0.iter_mut().skip(SIDE * 100) {
            c[3] = 0;
        }
        assert!(Square::of(&p).is_none(), "the land's textures still loading");
    }

    #[test]
    fn squares_add_up_in_their_place_and_come_back_from_their_file() {
        let square = Square::of(&picture()).expect("square");
        let one = RegionSurvey::with(None, (3, 0), 10, &square).expect("survey");
        let two = RegionSurvey::with(Some(&one), (0, 2), 20, &square).expect("survey");
        assert_eq!(two.squares, 1 << 3 | 1 << 8);
        assert!(two.has(200, 10) && two.has(10, 140) && !two.has(100, 100));
        let colors = two.colors().expect("colours");
        // the south-east square, north up: in the bottom right corner
        let at = |x: usize, y: usize| colors[(y * COLORS + x) * 3..(y * COLORS + x) * 3 + 3].to_vec();
        let red = at(192 + 8, 255 - 8);
        assert!(red[0] > 150 && red[1] < 70, "{red:?}");
        let data = two.encode(7, 9);
        assert!(data.len() < 120_000, "{}", data.len());
        assert_eq!(RegionSurvey::decode(&data, 7, 9), Some(two));
        assert_eq!(RegionSurvey::decode(&data, 8, 9), None);
        assert_eq!(RegionSurvey::decode(&data, 7, 8), None);
        assert_eq!(RegionSurvey::decode(&data[..data.len() / 2], 7, 9), None);
        assert_eq!(RegionSurvey::decode(&[], 7, 9), None);
    }

    #[test]
    fn a_house_is_one_block_on_the_land_under_it() {
        let mut tops = vec![0u8; TOPS * TOPS];
        for y in 10..20 {
            for x in 30..36 {
                tops[y * TOPS + x] = 16 + (x % 2) as u8;
            }
        }
        // a post, too small
        tops[100 * TOPS + 100] = 40;
        let survey = RegionSurvey {
            squares: u16::MAX,
            seen: 0,
            jpeg: Vec::new(),
            tops,
        };
        let blocks = survey.blocks(|x, _| 20.0 + x * 0.01);
        assert_eq!(blocks.len(), 1);
        let b = blocks[0];
        assert_eq!((b.x, b.y, b.w, b.h), (30, 10, 6, 10));
        assert!((b.foot - 20.6).abs() < 1e-3 && (b.top - (20.66 + 8.25)).abs() < 0.01, "{b:?}");
        // alone on its region's patch, then in the north-east quarter of a merged one
        let alone = b.on_patch((0, 0), 1).expect("block");
        assert_eq!((alone.x, alone.y, alone.w, alone.h), (60, 20, 12, 20));
        let merged = b.on_patch((1, 1), 2).expect("block");
        assert_eq!((merged.x, merged.y, merged.w, merged.h), (158, 138, 6, 10));
    }

    #[test]
    fn the_nearest_settled_square_is_surveyed_once_at_a_time() {
        let land = HashMap::from([((1000, 1000), [u32::MAX; 2])]);
        let start = Instant::now();
        let around = |secs: u64, quiet: bool| Around {
            now: start + Duration::from_secs(secs),
            eye: (256_000.0 + 96.0, 256_000.0 + 96.0),
            over_sea: 10.0,
            draw_distance: 128.0,
            land: &land,
            quiet,
        };
        let mut rounds = Rounds::default();
        assert_eq!(rounds.next(&around(0, true)), None, "just come");
        assert_eq!(rounds.next(&around(20, false)), None, "still building");
        let (tag, place) = rounds.next(&around(30, true)).expect("settled");
        assert_eq!(place, ((1000, 1000), (1, 1)), "the one around the camera");
        assert_eq!(rounds.next(&around(33, true)), None, "one at a time");
        assert_eq!(rounds.back(tag + 1, start), None, "another's");
        assert_eq!(rounds.back(tag, start + Duration::from_secs(34)), Some(place));
        let (_, second) = rounds.next(&around(36, true)).expect("another");
        assert_ne!(second, place);
        // the answer never comes: given up, and asked again
        let (third, place) = rounds.next(&around(50, true)).expect("again");
        // it was still loading: not before it has settled once more
        assert_eq!(rounds.back(third, start + Duration::from_secs(51)), Some(place));
        rounds.put_off(place, start + Duration::from_secs(51));
        assert_ne!(rounds.next(&around(55, true)).map(|n| n.1), Some(place));
        // far up, nothing is in range
        let mut high = around(200, true);
        high.over_sea = 300.0;
        assert_eq!(Rounds::default().next(&high), None);
        // land not all there
        let half = HashMap::from([((1000, 1000), [0, 0])]);
        let mut none = Rounds::default();
        for t in [0, 60] {
            let a = Around {
                land: &half,
                ..around(t, true)
            };
            assert_eq!(none.next(&a), None);
        }
    }
}
