//! What was seen of a region from above (`aurora_render::far_survey`), kept
//! small on this PC like its heights: the colours of its land and of what
//! stands on it, without what hangs over it, and how high the buildings are.
//!
//! A region is surveyed by squares of 64 m, each while it is loaded within
//! the draw distance: a whole region rarely is. For the maps alone, a square
//! is surveyed as soon as some of it is, by parts of 16 m, and the rest
//! added as the camera comes nearer. Only what this viewer draws is looked
//! at, and nothing leaves this PC.

use super::heights::{Cell, Kept, STEP};
use aurora_render::far_survey::{CUTS, PIXELS, Picture};
use aurora_render::far_terrain::{BLOCKS, FarBlock};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Squares along a region's side, and theirs (m).
pub const SQUARES: u32 = 4;
pub const SQUARE: f32 = 64.0;
/// Parts along a square's side, and theirs (m); every part of a square.
pub const PARTS: u32 = 4;
pub const PART: f32 = 16.0;
pub const ALL: u16 = u16::MAX;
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
/// How far under the ground (m) what lies flat on it may be and still show:
/// a road, a floor, a rug.
const FLUSH: f32 = 0.1;
/// How far over the ground (m) what is there must be to count as standing
/// or floating, not lying on it.
const STANDS_OUT: f32 = 0.25;
/// How far a block's heights may differ (units).
const FLAT: u8 = 3;
/// The most of a square whose textures may still be loading.
pub(super) const LOADING: f32 = 0.03;
/// The quality of the colours kept (JPEG).
pub(super) const QUALITY: u8 = 92;

/// A square is surveyed once it has been in range this long, with nothing
/// left to build, and again after that long.
pub(super) const SETTLED: Duration = Duration::from_secs(12);
const AGAIN: Duration = Duration::from_secs(15 * 60);
pub(super) const BETWEEN: Duration = Duration::from_millis(1500);
/// A survey that never came back is given up.
pub(super) const LOST: Duration = Duration::from_secs(10);
/// A square put off that many times for its textures is taken as it is:
/// one the server refuses stays grey, in the world too.
pub(super) const PATIENCE: u8 = 3;
/// How often the squares' objects are compared with what was pictured.
pub const PRINTS_EVERY: Duration = Duration::from_secs(5);

/// One object's share of its square's print (`FarTerrain::square_prints`):
/// where it stands to the metre, how big it is to the half metre, how it is
/// turned to about a tenth (`turn`, the rotation in the region) and its
/// shape (`shape_print`), so that what sways in place counts for nothing.
/// The same data as the mini-map's object marks take their outlines from
/// (ui/minimap/prims.rs): all of it in the object's update, nothing to
/// download. The shares are added, in any order.
pub fn object_print(global: (f64, f64), z: f32, scale: [f32; 3], turn: [f32; 4], shape: u64) -> u64 {
    // q and -q are the same turn: the first of w, x, y, z that is not
    // zero is made positive (w alone leaves a half turn two ways)
    let lead = [turn[3], turn[0], turn[1], turn[2]].into_iter().find(|v| *v != 0.0).unwrap_or(1.0);
    let sign = if lead < 0.0 { -1.0 } else { 1.0 };
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let values = [
        global.0.round() as i64,
        global.1.round() as i64,
        z.round() as i64,
        (scale[0] * 2.0).round() as i64,
        (scale[1] * 2.0).round() as i64,
        (scale[2] * 2.0).round() as i64,
        (turn[0] * sign * 10.0).round() as i64,
        (turn[1] * sign * 10.0).round() as i64,
        (turn[2] * sign * 10.0).round() as i64,
        (turn[3] * sign * 10.0).round() as i64,
        shape as i64,
    ];
    for v in values {
        for b in v.to_le_bytes() {
            h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

/// An object's shape for its print: its profile and path to the
/// hundredth, its sculpt map or mesh.
pub fn shape_print(volume: &aurora_prim::params::VolumeParams) -> u64 {
    let (pr, pa) = (&volume.profile, &volume.path);
    let hundredths = [
        pr.begin,
        pr.end,
        pr.hollow,
        pa.begin,
        pa.end,
        pa.scale[0],
        pa.scale[1],
        pa.shear[0],
        pa.shear[1],
        pa.twist_begin,
        pa.twist_end,
        pa.radius_offset,
        pa.taper[0],
        pa.taper[1],
        pa.revolutions,
        pa.skew,
    ];
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut add = |b: u8| h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    add(pr.curve_type);
    add(pa.curve_type);
    for v in hundredths {
        for b in ((v * 100.0).round() as i32).to_le_bytes() {
            add(b);
        }
    }
    if let Some(sculpt) = volume.sculpt {
        add(sculpt.sculpt_type);
        for b in sculpt.texture.as_bytes() {
            add(*b);
        }
    }
    h
}

/// A square's objects are compared with its saved print once a visit (from
/// the moment it comes in range: a teleport, a login, the user coming
/// back), once they stayed as they are this long: what is still loading,
/// or someone building, is not taken for a change.
pub const CHANGED_STILL: Duration = Duration::from_secs(60);
/// For the maps alone (far land off): a part kept on this PC is surveyed
/// again only once its region's survey is this old, across sessions. A
/// safety net only: a square whose objects changed is pictured again by its
/// print (`RegionSurvey::prints`), and this catches what a print cannot see
/// (a texture or a colour changed, the land terraformed).
pub const MAPS_AGAIN: Duration = Duration::from_secs(7 * 24 * 3600);

/// Whether an object with these update flags moves or goes by itself
/// (physical, temporary): left out of a square's print and of its picture
/// alike, so that a picture never shows what its print does not count (a
/// temporary object pictured would stay on the map once gone).
pub fn left_out(update_flags: u32) -> bool {
    use crate::build::edits::{FLAGS_TEMPORARY_ON_REZ, FLAGS_USE_PHYSICS};
    update_flags & (FLAGS_USE_PHYSICS | FLAGS_TEMPORARY_ON_REZ) != 0
}

/// Whether a square's print counts an object with these update flags,
/// `moving` or not (`Object::has_motion`: a spin or a speed reported, a
/// correction still fading). What moves now is left out of the picture
/// (`Scene::survey`), so it is left out of the print too: a prim that spins
/// reports the same place and turn once stopped, and a print that counted
/// it while it spun would stay the same, the picture kept without it. Out
/// of the print while it moves, it changes the print when it stops, and the
/// square is pictured again with it.
pub fn in_print(update_flags: u32, moving: bool) -> bool {
    !left_out(update_flags) && !moving
}

/// The print to keep with a square's picture: that of its objects as they
/// are (`print`), unless one was left out or drawn with the shape it had
/// before (`old_shape`: its sync or its shape still to come, not waited
/// for any longer, `Scene::survey`). The picture then shows what the print does
/// not: it is kept under a print that matches nothing (never 0, which is
/// "no print" and takes the next one), so that the square's next comparison
/// pictures it again.
pub fn print_taken(print: u64, old_shape: bool) -> u64 {
    if old_shape { (!print).max(1) } else { print }
}
/// For the maps alone: the fewest new parts worth surveying a square again
/// for, unless they are all it misses (its first survey takes any).
const FEW: u32 = 4;

/// What is kept of a region.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionSurvey {
    /// The squares surveyed whole, a bit each, row by row from the
    /// south-west.
    pub squares: u16,
    /// The parts of each square surveyed, the same way.
    pub parts: [u16; 16],
    /// When it was last added to (seconds since 1970).
    pub seen: u64,
    /// The print of each square's objects when it was last added to
    /// (`object_print`, the same way as `parts`), 0 if not known: a square
    /// whose objects changed since is pictured again on the next visit.
    pub prints: [u64; 16],
    /// The colours, north up (JPEG of `COLORS` square).
    jpeg: Vec<u8>,
    /// How high what stands there is over the ground (`UNIT`s), south up.
    tops: Vec<u8>,
}

impl RegionSurvey {
    /// An empty survey, for the tests of its users.
    #[cfg(test)]
    pub(crate) fn blank() -> Self {
        RegionSurvey {
            squares: 0,
            parts: [0; 16],
            seen: 0,
            prints: [0; 16],
            jpeg: Vec::new(),
            tops: Vec::new(),
        }
    }

    /// The region's colours (RGB, north up).
    pub fn colors(&self) -> Option<Vec<u8>> {
        let image = image::load_from_memory_with_format(&self.jpeg, image::ImageFormat::Jpeg)
            .ok()?
            .to_rgb8();
        (image.dimensions() == (COLORS as u32, COLORS as u32)).then(|| image.into_raw())
    }

    /// The parts of each square kept, if the region's survey is less than
    /// `within` old at `now` (seconds since 1970); none else. The time is
    /// the region's last addition: when it is older, the next one starts
    /// the region over (`with`).
    pub fn fresh_parts(&self, now: u64, within: Duration) -> [u16; 16] {
        if now.saturating_sub(self.seen) < within.as_secs() {
            self.parts
        } else {
            [0; 16]
        }
    }

    /// How high what stands at a place of the region is over the ground
    /// (m; `x`, `y` in `TOPS` texels, south up); 0 out of the region.
    pub fn top(&self, x: usize, y: usize) -> f32 {
        self.tops
            .get(y * TOPS + x)
            .filter(|_| x < TOPS)
            .map_or(0.0, |t| f32::from(*t) * UNIT)
    }

    /// Whether a place of the region (m, south up) was surveyed.
    pub fn has(&self, x: usize, y: usize) -> bool {
        let side = COLORS / SQUARES as usize;
        let part = side / PARTS as usize;
        let (sx, sy) = (x / side, y / side);
        let (px, py) = (x % side / part, y % side / part);
        self.parts
            .get(sy * SQUARES as usize + sx)
            .is_some_and(|p| p & 1 << (py * PARTS as usize + px) != 0)
    }

    /// This survey with the parts of one more square in it; the parts
    /// of `old` count only if `keep` (else only its colours stay, unshown,
    /// and its heights go). `fresh`: the square's objects changed since it
    /// was pictured, so its old parts and heights go and only the new parts
    /// count; the others are pictured again when they come in range.
    pub fn with(old: Option<&RegionSurvey>, square: (u32, u32), seen: u64, new: &Square, keep: bool, fresh: bool) -> Option<RegionSurvey> {
        let mut colors = old.and_then(RegionSurvey::colors).unwrap_or_else(|| vec![0; COLORS * COLORS * 3]);
        let mut tops = old.filter(|_| keep).map_or_else(|| vec![0; TOPS * TOPS], |o| o.tops.clone());
        let at = (square.1 * SQUARES + square.0) as usize;
        // its objects changed since its other parts were pictured: those go,
        // to be pictured again once in range, not shown as current under
        // the new print
        let was = old.filter(|_| keep).and_then(|o| o.prints.get(at).copied()).unwrap_or(0);
        let stale = was != 0 && new.print != 0 && was != new.print;
        let side = COLORS / SQUARES as usize;
        let part = side / PARTS as usize;
        let ours = |px: usize, py: usize| new.parts & 1 << (py * PARTS as usize + px) != 0;
        // (north up: the square's first row is its north edge)
        let (x0, y0) = (square.0 as usize * side, (SQUARES as usize - 1 - square.1 as usize) * side);
        for row in 0..side {
            let py = PARTS as usize - 1 - row / part;
            for px in (0..PARTS as usize).filter(|px| ours(*px, py)) {
                let from = (row * side + px * part) * 3;
                let to = ((y0 + row) * COLORS + x0 + px * part) * 3;
                colors
                    .get_mut(to..to + part * 3)?
                    .copy_from_slice(new.colors.get(from..from + part * 3)?);
            }
        }
        let (half, quarter) = (side / 2, part / 2);
        let (x0, y0) = (square.0 as usize * half, square.1 as usize * half);
        if stale || fresh {
            for row in 0..half {
                let to = (y0 + row) * TOPS + x0;
                tops.get_mut(to..to + half)?.fill(0);
            }
        }
        for row in 0..half {
            let py = row / quarter;
            for px in 0..PARTS as usize {
                let to = (y0 + row) * TOPS + x0 + px * quarter;
                if ours(px, py) {
                    let from = row * half + px * quarter;
                    tops.get_mut(to..to + quarter)?.copy_from_slice(new.tops.get(from..from + quarter)?);
                }
            }
        }
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, QUALITY)
            .encode(&colors, COLORS as u32, COLORS as u32, image::ExtendedColorType::Rgb8)
            .ok()?;
        let mut parts = old.filter(|_| keep).map_or([0; 16], |o| o.parts);
        if stale || fresh {
            *parts.get_mut(at)? = 0;
        }
        *parts.get_mut(at)? |= new.parts;
        let mut prints = old.filter(|_| keep).map_or([0; 16], |o| o.prints);
        *prints.get_mut(at)? = new.print;
        Some(RegionSurvey {
            squares: whole_squares(&parts),
            parts,
            seen,
            prints,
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

/// The squares all of whose parts are surveyed.
fn whole_squares(parts: &[u16; 16]) -> u16 {
    parts.iter().enumerate().fold(0, |m, (k, p)| if *p == ALL { m | 1 << k } else { m })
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
    /// The parts of it surveyed (`RegionSurvey::parts`): what lies outside
    /// them is left as it was.
    pub parts: u16,
    /// The print of its objects as it was pictured, 0 if not known
    /// (`RegionSurvey::prints`).
    pub print: u64,
}

/// How high what stands at a pixel is (m), and the layer its colour is of:
/// from the lowest cut up, as long as what is under fills it.
fn standing(base: f32, tops: &[f32]) -> (f32, usize) {
    let (mut height, mut layer) = (0.0, 0);
    for (k, (&cut, &top)) in CUTS.iter().zip(tops).enumerate() {
        let over = top - base;
        if over > height && over >= STANDS_OUT {
            (height, layer) = (over, k + 1);
        }
        if height < cut * FILLED {
            break;
        }
    }
    (height, layer)
}

/// The layer whose colour a pixel takes: the one of the highest thing up to
/// the last cut, standing or with air under it (a sky platform, seen from
/// above, hides what is under it, as on the live minimap); the lowest cut's
/// when only something lying flat on the ground is there (too low to stand,
/// `standing`, yet over the ground: a road on the terrain). Its height stays
/// `standing`'s: the far land raises no block under what floats.
fn shown(layer: usize, base: f32, tops: &[f32]) -> usize {
    // (the lowest cut that holds the highest thing: the cuts above hold it too)
    let (mut highest, mut seen) = (f32::NEG_INFINITY, 0);
    for (k, &top) in tops.iter().enumerate() {
        if top - base >= STANDS_OUT && top > highest {
            (highest, seen) = (top, k + 1);
        }
    }
    if seen > 0 {
        seen.max(layer)
    } else if layer == 0 && tops.first().is_some_and(|top| *top >= base - FLUSH) {
        1
    } else {
        layer
    }
}

/// A colour seen through `depth` metres of water (none at 0 or less): the
/// minimap's own water (`ui/minimap.rs`, `terrain_color`), deeper the
/// darker, over a little of what lies under it. The far land draws its sea
/// over these, so only the maps show it.
fn under_water(rgb: [u8; 3], depth: f32) -> [u8; 3] {
    if depth <= 0.0 {
        return rgb;
    }
    let d = (depth / 12.0).clamp(0.0, 1.0);
    let water = [58.0 - 30.0 * d, 98.0 - 40.0 * d, 128.0 - 30.0 * d];
    let a = 0.6 + 0.3 * d;
    std::array::from_fn(|i| (water[i] * a + rgb[i] as f32 * (1.0 - a)).round() as u8)
}

/// `rgb` under a see-through face of colour `face` (`Layer::veil`'s alpha
/// `opacity`, out of 254, 0 none). Seen from above a lake's water, mostly
/// see-through in the world, reads as water, not as its bed: the face shows
/// more than its opacity, a 30 % one two-thirds, one half opaque or more
/// (blended metal, far_survey.wgsl's `survey_sheen`) 85 %.
pub(super) fn see_through(rgb: [u8; 3], face: [u8; 3], opacity: u8) -> [u8; 3] {
    if opacity == 0 {
        return rgb;
    }
    let a = (f32::from(opacity) / 127.0).clamp(0.0, 1.0).sqrt() * 0.85;
    std::array::from_fn(|i| (f32::from(face[i]) * a + f32::from(rgb[i]) * (1.0 - a)).round() as u8)
}

impl Square {
    /// The `parts` of a square; None when the pictures are not the size
    /// asked, the ground is not all there, or too much of those parts is
    /// still loading, unless the patience for it is `spent` (`PATIENCE`).
    pub fn of(picture: &Picture, parts: u16, spent: bool) -> Option<Square> {
        let side = PIXELS as usize;
        if parts == 0 {
            return None;
        }
        let part = side / PARTS as usize;
        // (north up: the first row is the north edge)
        let ours = |p: usize| parts & 1 << ((PARTS as usize - 1 - p / side / part) * PARTS as usize + p % side / part) != 0;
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
            let layer = shown(layer, base, &tops);
            heights.push(height);
            let c = &picture.layers[layer].rgba[p * 4..p * 4 + 4];
            // what shows lies under the water: the water's colour over it
            let surface = if layer == 0 { ground.heights[p] } else { tops[layer - 1] };
            // the topmost see-through face over it, up to the last cut (a
            // glass floor hanging over bare land is in the highest cuts'
            // only): the highest cut whose solid is not above what shows
            let lowest = layer.max(1);
            let veil = (lowest + 1..=CUTS.len())
                .rev()
                .filter(|k| tops[k - 1] <= surface + FLUSH)
                .filter_map(|k| picture.layers[k].veil.get(p * 4..p * 4 + 4))
                .find(|v| v[3] != 0)
                .or_else(|| picture.layers[lowest].veil.get(p * 4..p * 4 + 4));
            loading += u32::from((c[3] == 0 || veil.is_some_and(|v| v[3] == 255)) && ours(p));
            let under = under_water([c[0], c[1], c[2]], picture.water - surface);
            rgb.push(match veil {
                Some(v) if v[3] != 255 => see_through(under, [v[0], v[1], v[2]], v[3]),
                _ => under,
            });
        }
        let area = (side * side) as f32 * parts.count_ones() as f32 / (PARTS * PARTS) as f32;
        if !spent && loading as f32 > LOADING * area {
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
        Some(Square {
            colors,
            tops,
            parts,
            print: 0,
        })
    }
}

const MAGIC: [u8; 4] = *b"AFSV";
/// 7: the cuts up to 450 m over the ground (96 m before);
/// 6: what floats up to the last cut (a sky platform) in the pictures;
/// 5: blended metal among the see-through faces (a lake's water made with a
/// glTF material); 4: see-through faces in the pictures; 3: the prints of
/// the squares' objects; 2: the parts of the squares (1
/// kept whole squares only).
const VERSION: u16 = 7;

/// Whose a survey file is, without the rest of it: the grid's mark, the
/// region and when it was last added to (`heights::heights_header`'s for
/// the maps' pictures kept without far land). None for another file.
pub(super) fn survey_header(data: &[u8]) -> Option<(u64, super::heights::Cell, u64)> {
    let u16_at = |at: usize| Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?));
    let u64_at = |at: usize| Some(u64::from_le_bytes(data.get(at..at + 8)?.try_into().ok()?));
    if data.get(..4)? != MAGIC || !(1..=VERSION).contains(&u16_at(4)?) {
        return None;
    }
    let (x, y) = aurora_net::handle_to_origin(u64_at(16)?);
    Some((u64_at(8)?, (x / 256, y / 256), u64_at(24)?))
}

impl Kept for RegionSurvey {
    const EXTENSION: &'static str = "survey";

    fn encode(&self, key: u64, handle: u64) -> Vec<u8> {
        let mut out = Vec::with_capacity(192 + self.tops.len() + self.jpeg.len());
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&self.squares.to_le_bytes());
        out.extend_from_slice(&key.to_le_bytes());
        out.extend_from_slice(&handle.to_le_bytes());
        out.extend_from_slice(&self.seen.to_le_bytes());
        for p in self.parts {
            out.extend_from_slice(&p.to_le_bytes());
        }
        for p in self.prints {
            out.extend_from_slice(&p.to_le_bytes());
        }
        out.extend_from_slice(&self.tops);
        out.extend_from_slice(&self.jpeg);
        out
    }

    fn decode(data: &[u8], key: u64, handle: u64) -> Option<RegionSurvey> {
        let u16_at = |at: usize| Some(u16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?));
        let u64_at = |at: usize| Some(u64::from_le_bytes(data.get(at..at + 8)?.try_into().ok()?));
        let version = u16_at(4)?;
        if data.get(..4)? != MAGIC || !(1..=VERSION).contains(&version) || u64_at(8)? != key || u64_at(16)? != handle {
            return None;
        }
        let squares = u16_at(6)?;
        let mut parts = [0; 16];
        for (k, p) in parts.iter_mut().enumerate() {
            *p = match version {
                1 if squares & 1 << k != 0 => ALL,
                1 => 0,
                _ => u16_at(32 + k * 2)?,
            };
        }
        // (a picture of before the seventh version, without what floats or
        // without what is more than 96 m up, keeps no print: pictured again
        // once, on the next visit)
        let mut prints = [0; 16];
        if version >= 7 {
            for (k, p) in prints.iter_mut().enumerate() {
                *p = u64_at(64 + k * 8)?;
            }
        }
        let start = match version {
            1 => 32,
            2 => 64,
            _ => 192,
        };
        let body = start + TOPS * TOPS;
        let survey = RegionSurvey {
            squares: whole_squares(&parts),
            parts,
            // (a file of the first version is pictured anew for the maps:
            // `fresh_parts`)
            seen: if version == 1 { 0 } else { u64_at(24)? },
            prints,
            tops: data.get(start..body)?.to_vec(),
            jpeg: data.get(body..)?.to_vec(),
        };
        // (a picture cut short is found here, not at each patch)
        survey.colors().is_some().then_some(survey)
    }

    fn same(&self, other: &Self) -> bool {
        self.parts == other.parts && self.prints == other.prints && self.tops == other.tops && self.jpeg == other.jpeg
    }
}

/// A square of the grid: its region and its place there.
pub type Place = (Cell, (u32, u32));

/// Chooses the squares to survey, one at a time.
#[derive(Default)]
pub struct Rounds {
    /// Since when each part of each square is in range.
    in_range: HashMap<Place, [Option<Instant>; 16]>,
    /// When each was last surveyed this session, and its parts surveyed.
    done: HashMap<Place, (Instant, u16)>,
    /// When each was last asked for whole and came back: `done`'s parts add
    /// up over captures of some parts each, which is not a whole capture.
    whole_at: HashMap<Place, Instant>,
    last: Option<Instant>,
    /// The one asked for: its number, its place, its parts, when.
    asked: Option<(u64, Place, u16, Instant)>,
    next: u64,
    /// How many times each square came back of no use in a row.
    tries: HashMap<Place, u8>,
}

/// How high the eye is over what lies under it: the sea, or the land where
/// it stands higher. The range of a survey is counted down to there: from a
/// plateau far above the sea, the land underfoot is as near as it looks,
/// while from a skybox nothing down there is in range.
pub fn over(eye: f32, water: f32, ground: Option<f32>) -> f32 {
    let under = ground.filter(|g| g.is_finite()).map_or(water, |g| g.max(water));
    (eye - under).max(0.0)
}

/// What `Rounds` goes by.
pub struct Around<'a> {
    pub now: Instant,
    /// The camera's place on the grid (m), and how high it is over the sea
    /// or over the land under it, the higher of the two (`over`).
    pub eye: (f64, f64),
    pub over_sea: f32,
    pub draw_distance: f32,
    /// The real land (`Scene::land_chunks`).
    pub land: &'a HashMap<Cell, [u32; 2]>,
    /// Nothing is left to build around: what a whole square for the far
    /// land waits for. The maps' parts do not (only their own square's
    /// objects hold them back, `Scene::survey`).
    pub quiet: bool,
    /// For the maps (their pictures on): the parts of the regions' squares
    /// kept less than `MAPS_AGAIN` ago (`RegionSurvey::fresh_parts`), None
    /// while read. A square is then surveyed as soon as some of it lies
    /// within the draw distance, those parts, and again as more of it does;
    /// else only once it all does, whole.
    pub kept: Option<&'a HashMap<Cell, Option<[u16; 16]>>>,
    /// The far land is on too: with `kept`, a square all within the draw
    /// distance is still taken whole every `AGAIN`, as without the maps.
    pub whole: bool,
    /// No square is asked for now (a photo job has the renderer, which
    /// draws no survey then): the range is still followed, so that a square
    /// left and come back to meanwhile settles anew.
    pub hold: bool,
}

impl Rounds {
    /// Everything starts over (another grid), but the request numbers go
    /// on, so that a late picture answers no new request.
    pub fn reset(&mut self) {
        *self = Rounds {
            next: self.next,
            ..Rounds::default()
        };
    }

    /// A region forgotten (Saved regions › Forget): its squares start over,
    /// as if never surveyed this session.
    pub fn forget(&mut self, cell: Cell) {
        self.in_range.retain(|place, _| place.0 != cell);
        self.done.retain(|place, _| place.0 != cell);
        self.whole_at.retain(|place, _| place.0 != cell);
        self.tries.retain(|place, _| place.0 != cell);
        if self.asked.is_some_and(|(_, place, ..)| place.0 == cell) {
            self.asked = None;
        }
    }

    /// Whether `next` is to be called now: the time between two rounds
    /// passed (what it needs is made only then, not at every frame). While
    /// a square is asked and waited for too: it asks for none then, but
    /// still follows what leaves the range.
    pub fn due(&self, now: Instant) -> bool {
        self.last.is_none_or(|t| now.duration_since(t) >= BETWEEN)
    }

    /// The next square to survey: its number, its place and its parts.
    pub fn next(&mut self, a: &Around) -> Option<(u64, Place, u16)> {
        if self.asked.is_some_and(|(_, _, _, t)| a.now.duration_since(t) > LOST) {
            self.asked = None;
        }
        if self.last.is_some_and(|t| a.now.duration_since(t) < BETWEEN) {
            return None;
        }
        self.last = Some(a.now);
        // (followed while a square is waited for too: a part that leaves
        // the range then and comes back settles anew, not from its first
        // coming)
        let near = self.near(a);
        self.in_range.retain(|place, _| near.iter().any(|(_, p, _)| p == place));
        for (_, place, parts) in &near {
            let since = self.in_range.entry(*place).or_default();
            for (k, s) in since.iter_mut().enumerate() {
                if parts & 1 << k == 0 {
                    *s = None;
                } else if s.is_none() {
                    *s = Some(a.now);
                }
            }
        }
        if a.hold || self.asked.is_some() || (!a.quiet && a.kept.is_none()) {
            return None;
        }
        let (_, place, parts) = near
            .into_iter()
            .filter_map(|(far, place, _)| Some((far, place, self.wanted(a, place)?)))
            .min_by(|a, b| a.0.total_cmp(&b.0))?;
        self.next += 1;
        self.asked = Some((self.next, place, parts, a.now));
        Some((self.next, place, parts))
    }

    /// The parts of a square to survey now, None for none.
    fn wanted(&self, a: &Around, place: Place) -> Option<u16> {
        let settled = self
            .in_range
            .get(&place)?
            .iter()
            .enumerate()
            .filter(|(_, s)| s.is_some_and(|t| a.now.duration_since(t) >= SETTLED))
            .fold(0u16, |m, (k, _)| m | 1 << k);
        let done = self.done.get(&place);
        let Some(kept) = a.kept else {
            // (a capture for the maps alone, of some parts, does not put
            // off the whole square's)
            return self.whole(a, place, settled).then_some(ALL);
        };
        if a.whole && a.quiet && self.whole(a, place, settled) {
            return Some(ALL);
        }
        let square = (place.1.1 * SQUARES + place.1.0) as usize;
        let kept = kept.get(&place.0).copied().flatten()?[square];
        let lately = done.filter(|(t, _)| a.now.duration_since(*t) < MAPS_AGAIN).map_or(0, |d| d.1);
        let have = kept | lately;
        let new = settled & !have;
        (new != 0 && (have == 0 || new.count_ones() >= FEW || new == !have)).then_some(settled)
    }

    /// Whether a square all settled is due whole, for the far land: never
    /// taken whole, or `AGAIN` ago.
    fn whole(&self, a: &Around, place: Place, settled: u16) -> bool {
        let again = self.whole_at.get(&place).is_none_or(|t| a.now.duration_since(*t) >= AGAIN);
        settled == ALL && again
    }

    /// The number of the square asked for and waited for, if any.
    pub fn asked(&self) -> Option<u64> {
        self.asked.map(|(tag, ..)| tag)
    }

    /// The squares with all their land and some of them within the draw
    /// distance, how far each reaches, and its parts within it; for the far
    /// land, only those wholly within it.
    fn near(&self, a: &Around) -> Vec<(f64, Place, u16)> {
        let reach = |x: f64, y: f64, side: f64| {
            let dx = (x - a.eye.0).abs().max((x + side - a.eye.0).abs());
            let dy = (y - a.eye.1).abs().max((y + side - a.eye.1).abs());
            dx.hypot(dy)
        };
        let within = |far: f64| far.hypot(f64::from(a.over_sea)) <= f64::from(a.draw_distance);
        let mut out = Vec::new();
        for (&cell, mask) in a.land {
            for k in 0..SQUARES * SQUARES {
                let (sx, sy) = (k % SQUARES, k / SQUARES);
                let x = f64::from(cell.0 * 256) + f64::from(sx) * f64::from(SQUARE);
                let y = f64::from(cell.1 * 256) + f64::from(sy) * f64::from(SQUARE);
                let farthest = reach(x, y, f64::from(SQUARE));
                let parts = if within(farthest) {
                    ALL
                } else if a.kept.is_some() {
                    (0..PARTS * PARTS)
                        .filter(|p| {
                            let (px, py) = (f64::from(p % PARTS), f64::from(p / PARTS));
                            within(reach(x + px * f64::from(PART), y + py * f64::from(PART), f64::from(PART)))
                        })
                        .fold(0u16, |m, p| m | 1 << p)
                } else {
                    0
                };
                if parts == 0 {
                    continue;
                }
                // its four chunks of 32 m
                let whole = [(0, 0), (1, 0), (0, 1), (1, 1)].iter().all(|(dx, dy)| {
                    let bit = (sy * 2 + dy) * 8 + sx * 2 + dx;
                    mask[(bit / 32) as usize] & (1 << (bit % 32)) != 0
                });
                if whole {
                    out.push((farthest, (cell, (sx, sy)), parts));
                }
            }
        }
        out
    }

    /// Parts of a square came back of no use: later, once settled again.
    pub fn put_off(&mut self, place: Place, parts: u16, now: Instant) {
        let tries = self.tries.entry(place).or_default();
        *tries = tries.saturating_add(1);
        self.whole_at.remove(&place);
        if let Some((_, done)) = self.done.get_mut(&place) {
            *done &= !parts;
            if *done == 0 {
                self.done.remove(&place);
            }
        }
        if let Some(since) = self.in_range.get_mut(&place) {
            for (k, s) in since.iter_mut().enumerate() {
                if parts & 1 << k != 0 && s.is_some() {
                    *s = Some(now);
                }
            }
        }
    }

    /// The square just asked for could not be surveyed now (its objects
    /// still loading): put off like a survey of no use, so that the other
    /// settled squares go first instead of this one again at each round;
    /// once the patience for it is spent, it is taken without what is
    /// still to come (`waits`).
    pub fn not_ready(&mut self, tag: u64, now: Instant) {
        if let Some((t, place, parts, _)) = self.asked
            && t == tag
        {
            self.asked = None;
            self.put_off(place, parts, now);
        }
    }

    /// Whether a survey of the square still waits for the shapes of its
    /// objects to come: not once it was put off `PATIENCE` times.
    pub fn waits(&self, place: Place) -> bool {
        self.tries.get(&place).is_none_or(|t| *t < PATIENCE)
    }

    /// A square's survey was kept, with `has` the parts of it the region's
    /// survey now holds: a part surveyed this session that it no longer
    /// holds (dropped because the square's objects changed, or the region
    /// started over) is surveyed again once in range, not only after
    /// `MAPS_AGAIN`.
    pub fn kept(&mut self, place: Place, has: u16) {
        self.tries.remove(&place);
        if has != ALL {
            self.whole_at.remove(&place);
        }
        if let Some((_, done)) = self.done.get_mut(&place) {
            *done &= has;
            if *done == 0 {
                self.done.remove(&place);
            }
        }
    }

    /// A square whose objects changed since it was surveyed: it is surveyed
    /// again as soon as it is in range, as one never surveyed this session.
    pub fn changed(&mut self, place: Place) {
        self.done.remove(&place);
        self.whole_at.remove(&place);
        self.tries.remove(&place);
    }

    /// A survey came back: the square it is of, its parts, and whether to
    /// take it whatever is still loading in it (`PATIENCE`).
    pub fn back(&mut self, tag: u64, now: Instant) -> Option<(Place, u16, bool)> {
        let (_, place, parts, _) = self.asked.filter(|(t, _, _, _)| *t == tag)?;
        self.asked = None;
        let lately = self
            .done
            .get(&place)
            .filter(|(t, _)| now.duration_since(*t) < MAPS_AGAIN)
            .map_or(0, |d| d.1);
        self.done.insert(place, (now, lately | parts));
        if parts == ALL {
            self.whole_at.insert(place, now);
        }
        Some((place, parts, self.tries.get(&place).is_some_and(|t| *t >= PATIENCE)))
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
    fn what_lies_under_water_takes_its_colour() {
        let sand = [200, 180, 120];
        assert_eq!(under_water(sand, 0.0), sand, "at the surface");
        assert_eq!(under_water(sand, -3.0), sand, "over it");
        let shallow = under_water(sand, 1.0);
        let deep = under_water(sand, 20.0);
        assert!(shallow[2] > shallow[0], "blue: {shallow:?}");
        assert!(
            deep.iter().zip(&shallow).all(|(d, s)| d <= s),
            "deeper is darker: {deep:?} {shallow:?}"
        );
    }
    #[test]
    fn what_hangs_in_the_air_shows_but_stands_on_nothing_and_towers_are_kept() {
        let none = -1.0e9;
        // a sign 60 m over bare land: only in the highest cut, no height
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
        // a road on the land shows, though it does not stand; one under it not
        assert_eq!(shown(0, 20.0, &[20.05; 4]), 1);
        // what floats shows over what is under it, its height left out: a
        // platform 40 m over bare land, over a house, a skybox over 96 m
        let platform = [none, none, 60.0, 60.0];
        assert_eq!((standing(20.0, &platform), shown(0, 20.0, &platform)), ((0.0, 0), 3));
        let over_house = [26.0, 26.0, 60.0, 60.0];
        assert_eq!((standing(20.0, &over_house), shown(1, 20.0, &over_house)), ((6.0, 1), 3));
        assert_eq!(shown(1, 20.0, &[26.0; 4]), 1, "the house alone");
        assert_eq!(shown(4, 20.0, &[31.0, 43.0, 67.0, 100.0]), 4, "the tower");
        // a sky platform 300 m over bare land, in the last cut only: shown,
        // with no height
        let sky = [none, none, none, none, none, 320.0];
        assert_eq!((standing(20.0, &sky), shown(0, 20.0, &sky)), ((0.0, 0), 6));
        // the same over a tower of 100 m: the tower's height, the
        // platform's colour
        let over_tower = [32.0, 44.0, 68.0, 116.0, 120.0, 320.0];
        assert_eq!((standing(20.0, &over_tower), shown(5, 20.0, &over_tower)), ((100.0, 5), 6));
        // a tower of 300 m stands that high
        assert_eq!(standing(20.0, &[32.0, 44.0, 68.0, 116.0, 212.0, 320.0]), (300.0, 6));
        assert_eq!(shown(0, 20.0, &[19.95; 4]), 1);
        assert_eq!(shown(0, 20.0, &[19.5; 4]), 0);
        assert_eq!(shown(0, 20.0, &[none; 4]), 0);
        assert_eq!(shown(2, 20.0, &[26.0, 31.0, 31.0, 31.0]), 2);
    }

    const SIDE: usize = PIXELS as usize;

    /// Green land at 22 m; a red box of 10 m over its west half, a blue sign
    /// hanging 70 m over the north-east.
    fn picture() -> Picture {
        let layer = |f: &dyn Fn(usize, usize) -> Option<([u8; 3], f32)>| {
            let mut l = Layer {
                rgba: Vec::new(),
                heights: Vec::new(),
                veil: Vec::new(),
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
                layer(&high),
                layer(&high),
            ],
        }
    }

    #[test]
    fn a_square_keeps_the_house_and_shows_the_sign_with_no_height() {
        let s = Square::of(&picture(), ALL, false).expect("square");
        let color = |x: usize, y: usize| {
            let k = (y * 64 + x) * 3;
            [s.colors[k], s.colors[k + 1], s.colors[k + 2]]
        };
        assert_eq!(color(5, 5), [200, 20, 20]);
        assert_eq!(color(50, 5), [20, 20, 220], "the sign over the land");
        assert_eq!(color(50, 60), [20, 160, 20]);
        assert_eq!(s.tops[3], 20, "10 m");
        assert_eq!(s.tops[31 * 32 + 30], 0, "nothing standing under the sign");
        // broken pictures are no square
        let mut p = picture();
        p.layers.pop();
        assert!(Square::of(&p, ALL, false).is_none());
        let mut p = picture();
        p.layers[0].heights[7] = -1.0e9;
        assert!(Square::of(&p, ALL, false).is_none(), "land missing");
        let mut p = picture();
        for c in p.layers[0].rgba.as_chunks_mut::<4>().0.iter_mut().skip(SIDE * 100) {
            c[3] = 0;
        }
        assert!(Square::of(&p, ALL, false).is_none(), "the land's textures still loading");
        // (the southern parts are the ones still loading: the rest is kept)
        let north = Square::of(&p, ALL & !0xF, false).expect("the northern parts");
        assert_eq!(north.parts, ALL & !0xF);
        assert!(Square::of(&picture(), 0, false).is_none(), "no part");
        assert!(Square::of(&p, ALL, true).is_some(), "taken as it is once the patience is spent");
    }

    #[test]
    fn a_see_through_lake_shows_over_its_bed() {
        let mut p = picture();
        // a blue lake 30 % opaque over the land of the south-east quarter
        // (the house stands over it in the west: the shader leaves it out
        // there), under the lowest cut; its south-east corner still loading
        let mut veil = vec![0; SIDE * SIDE * 4];
        for (k, v) in veil.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let (x, y) = (k % SIDE, k / SIDE);
            if x >= SIDE / 2 && y >= SIDE / 2 {
                *v = if x >= SIDE - 8 && y >= SIDE - 8 {
                    [0, 0, 0, 255]
                } else {
                    [20, 60, 200, 76]
                };
            }
        }
        p.layers[1].veil = veil;
        let s = Square::of(&p, ALL, false).expect("square");
        let color = |x: usize, y: usize| {
            let k = (y * 64 + x) * 3;
            [s.colors[k], s.colors[k + 1], s.colors[k + 2]]
        };
        assert_eq!(color(50, 5), [20, 20, 220], "the sign, no lake under it");
        let lake = color(50, 50);
        assert!(lake[2] > 120 && lake[1] < 110, "water, not its bed: {lake:?}");
        assert_eq!(color(5, 50), [200, 20, 20], "the house");
        assert_eq!(see_through([10, 10, 10], [200, 200, 200], 0), [10, 10, 10], "no face");
        // (its texture still loading: the parts under it are not taken
        // until the patience is spent)
        assert!(Square::of(&p, 1 << 3, false).is_none());
        assert!(Square::of(&p, 1 << 3, true).is_some());
        assert!(Square::of(&p, 1 << 15, false).is_some(), "elsewhere");
    }

    #[test]
    fn a_glass_floor_high_over_bare_land_shows_and_not_over_a_roof_above_it() {
        let mut p = picture();
        // a purple glass floor 30 % opaque, 40 m up over the whole square:
        // in the 48 m and 96 m cuts' see-through faces only, and not in the
        // 96 m cut's where the sign stands over it (north-east)
        let floor = [200, 20, 200, 76];
        let mut veil = vec![0; SIDE * SIDE * 4];
        for v in veil.as_chunks_mut::<4>().0 {
            *v = floor;
        }
        p.layers[3].veil = veil.clone();
        for (k, v) in veil.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            if k % SIDE >= SIDE / 2 && k / SIDE < SIDE / 2 {
                *v = [0; 4];
            }
        }
        p.layers[4].veil = veil;
        let s = Square::of(&p, ALL, false).expect("square");
        let color = |x: usize, y: usize| {
            let k = (y * 64 + x) * 3;
            [s.colors[k], s.colors[k + 1], s.colors[k + 2]]
        };
        let bare = color(50, 50);
        assert!(bare[0] > 90 && bare[2] > 90, "the floor over the land: {bare:?}");
        let house = color(5, 50);
        assert!(house[2] > 90, "the floor over the house under it: {house:?}");
        assert_eq!(color(50, 5), [20, 20, 220], "the sign over the floor");
    }

    #[test]
    fn squares_add_up_in_their_place_and_come_back_from_their_file() {
        let mut square = Square::of(&picture(), ALL, false).expect("square");
        square.print = 77;
        let one = RegionSurvey::with(None, (3, 0), 10, &square, true, false).expect("survey");
        square.print = 88;
        let two = RegionSurvey::with(Some(&one), (0, 2), 20, &square, true, false).expect("survey");
        assert_eq!(two.squares, 1 << 3 | 1 << 8);
        assert_eq!((two.prints[3], two.prints[8], two.prints[0]), (77, 88, 0), "each square's print");
        assert_eq!(two.parts[3], ALL);
        assert!(two.has(200, 10) && two.has(10, 140) && !two.has(100, 100));
        let colors = two.colors().expect("colours");
        // the south-east square, north up: in the bottom right corner
        let at = |x: usize, y: usize| colors[(y * COLORS + x) * 3..(y * COLORS + x) * 3 + 3].to_vec();
        let red = at(192 + 8, 255 - 8);
        assert!(red[0] > 150 && red[1] < 70, "{red:?}");
        let data = two.encode(7, 9);
        assert!(data.len() < 120_000, "{}", data.len());
        assert_eq!(RegionSurvey::decode(&data, 7, 9).as_ref(), Some(&two));
        assert_eq!(RegionSurvey::decode(&data, 8, 9), None);
        assert_eq!(RegionSurvey::decode(&data, 7, 8), None);
        assert_eq!(RegionSurvey::decode(&data[..data.len() / 2], 7, 9), None);
        assert_eq!(RegionSurvey::decode(&[], 7, 9), None);
        // a file of the sixth version, without what is more than 96 m up:
        // its prints dropped, pictured again once
        let mut fourth = data.clone();
        fourth[4..6].copy_from_slice(&6u16.to_le_bytes());
        assert_eq!(
            RegionSurvey::decode(&fourth, 7, 9).map(|s| (s.parts, s.prints)),
            Some((two.parts, [0; 16]))
        );
        // a file of the second version: no prints
        let mut second = data[..64].to_vec();
        second[4..6].copy_from_slice(&2u16.to_le_bytes());
        second.extend_from_slice(&data[192..]);
        assert_eq!(
            RegionSurvey::decode(&second, 7, 9).map(|s| (s.parts, s.prints, s.seen)),
            Some((two.parts, [0; 16], 20))
        );
        // a file of the first version: whole squares
        let mut old = data[..32].to_vec();
        old[4..6].copy_from_slice(&1u16.to_le_bytes());
        old.extend_from_slice(&data[192..]);
        assert_eq!(
            RegionSurvey::decode(&old, 7, 9).map(|s| (s.squares, s.parts[8], s.seen)),
            Some((1 << 3 | 1 << 8, ALL, 0))
        );
    }

    #[test]
    fn the_parts_of_a_square_add_up_and_a_stale_region_starts_over() {
        let mut square = Square::of(&picture(), ALL, false).expect("square");
        // the south-west part of the square (1, 1), then its north-east one
        square.parts = 1;
        let one = RegionSurvey::with(None, (1, 1), 10, &square, true, false).expect("survey");
        assert!(one.has(64 + 5, 64 + 5) && !one.has(64 + 20, 64 + 5) && !one.has(5, 5));
        assert_eq!(one.squares, 0);
        square.parts = 1 << 15;
        let two = RegionSurvey::with(Some(&one), (1, 1), 20, &square, true, false).expect("survey");
        assert_eq!(two.parts[5], 1 | 1 << 15);
        assert!(two.has(64 + 5, 64 + 5) && two.has(64 + 60, 64 + 60));
        // the red house, west, came with the first part only where it was
        let colors = two.colors().expect("colours");
        let at = |x: usize, y: usize| colors[(y * COLORS + x) * 3..(y * COLORS + x) * 3 + 3].to_vec();
        assert!(at(64 + 5, 255 - 64 - 5)[0] > 150, "south-west: the house");
        assert_eq!(at(64 + 20, 255 - 64 - 5), vec![0, 0, 0], "never surveyed");
        // all its parts: whole
        square.parts = ALL;
        assert_eq!(
            RegionSurvey::with(Some(&two), (1, 1), 30, &square, true, false).map(|s| s.squares),
            Some(1 << 5)
        );
        // a stale one starts over
        square.parts = 1 << 15;
        square.print = 5;
        let anew = RegionSurvey::with(Some(&two), (1, 1), 30, &square, false, false).expect("survey");
        assert_eq!(anew.parts[5], 1 << 15);
        assert_eq!(anew.prints[5], 5);
        assert!(!anew.has(64 + 5, 64 + 5));
        // the heights of the south-west part (the house) go with its parts
        let south_west = |s: &RegionSurvey| -> Vec<u8> { (32..40).flat_map(|y| s.tops[y * TOPS + 32..y * TOPS + 40].to_vec()).collect() };
        assert!(south_west(&two).iter().any(|t| *t != 0), "the house stands there");
        assert!(south_west(&anew).iter().all(|t| *t == 0), "a stale region keeps no height");
        // a square whose objects changed: only its new part counts, its
        // others are pictured again, the other squares stay
        let changed = RegionSurvey::with(Some(&two), (1, 1), 40, &square, true, true).expect("survey");
        assert_eq!(changed.parts[5], 1 << 15);
        assert!(!changed.has(64 + 5, 64 + 5) && changed.has(64 + 60, 64 + 60));
        assert!(south_west(&changed).iter().all(|t| *t == 0), "the removed house's height goes");
        let other = RegionSurvey::with(Some(&changed), (0, 2), 50, &square, true, true).expect("survey");
        assert_eq!(other.parts[5], 1 << 15, "another square changed leaves this one");
        // and the heights of its old parts go with them: far terrain's
        // blocks read every height
        let old_parts = |s: &RegionSurvey| {
            (32..64)
                .flat_map(|y| (32..56).map(move |x| (x, y)))
                .map(|(x, y)| s.top(x, y))
                .fold(0.0, f32::max)
        };
        assert!(old_parts(&two) > 0.0, "the house stood there");
        assert_eq!(old_parts(&anew), 0.0, "gone with the stale survey");
    }

    #[test]
    fn a_square_whose_objects_changed_keeps_only_the_parts_pictured_since() {
        let mut square = Square::of(&picture(), ALL, false).expect("square");
        square.print = 7;
        let whole = RegionSurvey::with(None, (1, 1), 10, &square, true, false).expect("survey");
        assert_eq!(whole.parts[5], ALL);
        // the same objects, one part again: the others stay
        square.parts = 1 << 15;
        let same = RegionSurvey::with(Some(&whole), (1, 1), 20, &square, true, false).expect("survey");
        assert_eq!(same.parts[5], ALL);
        // they changed: only the part pictured with the new print is kept,
        // the others to be pictured again, their heights gone with them
        square.print = 8;
        let changed = RegionSurvey::with(Some(&same), (1, 1), 30, &square, true, false).expect("survey");
        assert_eq!((changed.parts[5], changed.prints[5]), (1 << 15, 8));
        assert_eq!(changed.top(34, 34), 0.0, "the house's old part");
        assert!(whole.top(34, 34) > 0.0);
        // a print not known (0) changes nothing
        square.print = 0;
        let unknown = RegionSurvey::with(Some(&same), (1, 1), 30, &square, true, false).expect("survey");
        assert_eq!(unknown.parts[5], ALL);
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
            parts: [ALL; 16],
            seen: 0,
            prints: [0; 16],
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
            kept: None,
            whole: false,
            hold: false,
        };
        let mut rounds = Rounds::default();
        assert_eq!(rounds.next(&around(0, true)), None, "just come");
        assert_eq!(rounds.next(&around(20, false)), None, "still building");
        let (tag, place, parts) = rounds.next(&around(30, true)).expect("settled");
        assert_eq!(parts, ALL, "whole, for the far land");
        assert_eq!(place, ((1000, 1000), (1, 1)), "the one around the camera");
        assert_eq!(rounds.next(&around(33, true)), None, "one at a time");
        assert_eq!(rounds.back(tag + 1, start), None, "another's");
        assert_eq!(rounds.back(tag, start + Duration::from_secs(34)), Some((place, ALL, false)));
        let (_, second, _) = rounds.next(&around(36, true)).expect("another");
        assert_ne!(second, place);
        // a square that leaves the range while another is waited for settles
        // anew once back, not from its first coming
        {
            let mut rounds = Rounds::default();
            let mut step = |secs: u64, eye: f64| {
                let mut a = around(secs, true);
                a.eye = (256_000.0 + eye, 256_000.0 + eye);
                rounds.next(&a).map(|n| n.1)
            };
            assert_eq!(step(0, 96.0), None);
            assert_eq!(step(14, 96.0), Some(((1000, 1000), (1, 1))));
            assert_eq!(step(16, 4000.0), None, "away, the first one still waited for");
            assert_eq!(step(18, 96.0), None, "back");
            // (the first one given up, 10 s after it was asked)
            assert_eq!(step(26, 96.0), None, "in range since 18 s only, not since 0");
            assert!(step(31, 96.0).is_some(), "settled once more");
        }
        // held (a photo job): none is asked for, and the range is followed
        {
            let mut rounds = Rounds::default();
            let mut step = |secs: u64, eye: f64, hold: bool| {
                let mut a = around(secs, true);
                a.eye = (256_000.0 + eye, 256_000.0 + eye);
                a.hold = hold;
                rounds.next(&a).map(|n| n.1)
            };
            assert_eq!(step(0, 96.0, false), None);
            assert_eq!(step(14, 96.0, true), None, "settled, and held");
            assert_eq!(step(16, 4000.0, true), None, "away while held");
            assert_eq!(step(18, 96.0, true), None, "back");
            assert_eq!(step(26, 96.0, false), None, "in range since 18 s only, not since 0");
            assert!(step(31, 96.0, false).is_some(), "settled once more");
        }
        // the answer never comes: given up, and asked again
        let (third, place, _) = rounds.next(&around(50, true)).expect("again");
        // it was still loading: not before it has settled once more
        assert_eq!(rounds.back(third, start + Duration::from_secs(51)), Some((place, ALL, false)));
        rounds.put_off(place, ALL, start + Duration::from_secs(51));
        assert_ne!(rounds.next(&around(55, true)).map(|n| n.1), Some(place));
        // far up, nothing is in range
        let mut high = around(200, true);
        high.over_sea = 300.0;
        assert_eq!(Rounds::default().next(&high), None);
        assert!(Rounds::default().near(&high).iter().all(|n| n.2 == 0));
        // on a plateau as far above the sea, the land underfoot is
        high.over_sea = over(302.0, 20.0, Some(300.0));
        assert!(Rounds::default().near(&high).iter().any(|n| n.2 == ALL));
        // (a skybox over low land, the land under the sea, no land there)
        assert_eq!(over(320.0, 20.0, Some(25.0)), 295.0);
        assert_eq!(over(22.0, 20.0, Some(5.0)), 2.0);
        assert_eq!(over(22.0, 20.0, None), 2.0);
        assert_eq!(over(10.0, 20.0, Some(f32::NAN)), 0.0);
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

    #[test]
    fn for_the_maps_the_parts_within_the_draw_distance_are_surveyed() {
        let land = HashMap::from([((1000, 1000), [u32::MAX; 2])]);
        let start = Instant::now();
        // in the middle of the region, nothing kept
        let nothing = HashMap::from([((1000, 1000), Some([0u16; 16]))]);
        let around = |secs: u64, kept: &'static str| Around {
            now: start + Duration::from_secs(secs),
            eye: (256_000.0 + 128.0, 256_000.0 + 128.0),
            over_sea: 2.0,
            draw_distance: 128.0,
            land: &land,
            quiet: true,
            kept: (kept == "kept").then_some(&nothing),
            whole: false,
            hold: false,
        };
        let mut far = Rounds::default();
        far.next(&around(0, "far land"));
        assert_eq!(far.in_range.len(), 4, "the far land: the four squares wholly within");
        let mut maps = Rounds::default();
        maps.next(&around(0, "kept"));
        assert_eq!(maps.in_range.len(), 16, "the maps: every square some of which is");
        let corner = maps.in_range[&((1000, 1000), (0, 0))];
        assert!(corner[15].is_some() && corner[0].is_none(), "its parts towards the camera only");
        // the nearest first, each its parts within
        let mut asked = Vec::new();
        for t in 0..40 {
            if let Some((tag, place, parts)) = maps.next(&around(20 + t * 2, "kept")) {
                maps.back(tag, start + Duration::from_secs(20 + t * 2));
                asked.push((place, parts));
            }
        }
        assert_eq!(asked.len(), 16, "each square once: {asked:?}");
        assert!(asked[..4].iter().all(|(_, parts)| *parts == ALL), "the middle ones whole first");
        let (_, corner) = asked.iter().find(|(p, _)| p.1 == (0, 0)).expect("the corner");
        assert!(corner & 1 << 15 != 0 && corner & 1 == 0, "{corner:b}");
        // the square with nothing new in range is not asked again
        assert_eq!(maps.next(&around(200, "kept")), None);
    }

    #[test]
    fn an_object_counts_where_it_stands_not_how_it_sways() {
        use aurora_prim::params::{SculptParams, VolumeParams};
        let still = [0.0, 0.0, 0.0, 1.0];
        let cube = shape_print(&VolumeParams::default());
        let p = object_print((256_010.2, 256_020.1), 22.3, [1.0, 2.0, 3.0], still, cube);
        let swayed = glam::Quat::from_rotation_z(0.03).to_array();
        assert_eq!(
            p,
            object_print((256_010.4, 256_019.9), 22.1, [1.1, 2.1, 2.9], swayed, cube),
            "the same, to the metre"
        );
        assert_eq!(
            p,
            object_print((256_010.2, 256_020.1), 22.3, [1.0, 2.0, 3.0], [-0.0, -0.0, -0.0, -1.0], cube),
            "-q"
        );
        // a half turn (w = 0) is the same turn whichever way it is written
        let half = |q: [f32; 4]| object_print((256_010.2, 256_020.1), 22.3, [1.0, 2.0, 3.0], q, cube);
        assert_eq!(half([0.0, 1.0, 0.0, 0.0]), half([-0.0, -1.0, -0.0, 0.0]), "half turn, -q");
        assert_eq!(half([0.0, 0.0, 1.0, 0.0]), half([0.0, 0.0, -1.0, -0.0]), "half turn about z, -q");
        assert_ne!(half([0.0, 1.0, 0.0, 0.0]), half([0.0, 0.0, 1.0, 0.0]), "another axis");
        assert_ne!(p, object_print((256_013.0, 256_020.1), 22.3, [1.0, 2.0, 3.0], still, cube), "moved");
        assert_ne!(
            p,
            object_print((256_010.2, 256_020.1), 22.3, [4.0, 2.0, 3.0], still, cube),
            "resized"
        );
        let turned = glam::Quat::from_rotation_z(0.8).to_array();
        assert_ne!(
            p,
            object_print((256_010.2, 256_020.1), 22.3, [1.0, 2.0, 3.0], turned, cube),
            "turned"
        );
        let mut hollow = VolumeParams::default();
        hollow.profile.hollow = 0.5;
        assert_ne!(cube, shape_print(&hollow), "hollowed");
        let mesh = VolumeParams {
            sculpt: Some(SculptParams {
                texture: uuid::Uuid::from_u128(7),
                sculpt_type: 5,
            }),
            ..VolumeParams::default()
        };
        assert_ne!(cube, shape_print(&mesh), "a mesh");
        let mut other = mesh;
        other.sculpt = Some(SculptParams {
            texture: uuid::Uuid::from_u128(8),
            sculpt_type: 5,
        });
        assert_ne!(shape_print(&mesh), shape_print(&other), "another mesh");
    }

    #[test]
    fn a_region_forgotten_is_surveyed_again_at_once() {
        let land = HashMap::from([((1000, 1000), [u32::MAX; 2])]);
        let kept = HashMap::from([((1000, 1000), Some([0u16; 16]))]);
        let start = Instant::now();
        let place = ((1000, 1000), (0, 0));
        let a = |secs: u64| Around {
            now: start + Duration::from_secs(secs),
            eye: (256_000.0 + 32.0, 256_000.0 + 32.0),
            over_sea: 2.0,
            draw_distance: 50.0,
            land: &land,
            quiet: true,
            kept: Some(&kept),
            whole: false,
            hold: false,
        };
        let mut rounds = Rounds::default();
        let asked = |rounds: &mut Rounds, from: u64| {
            rounds.next(&a(from));
            (from + 20..from + 60).find_map(|t| rounds.next(&a(t)).filter(|n| n.1 == place))
        };
        let (tag, ..) = asked(&mut rounds, 0).expect("asked");
        assert!(rounds.back(tag, start + Duration::from_secs(61)).is_some());
        rounds.kept(place, u16::MAX);
        // (the file is gone, yet this session surveyed it moments ago)
        assert!(asked(&mut rounds, 62).is_none(), "done this session");
        rounds.forget((1000, 1000));
        assert!(asked(&mut rounds, 130).is_some(), "forgotten: again");
    }

    #[test]
    fn a_picture_with_a_shape_being_replaced_is_not_kept_under_the_new_print() {
        {
            use crate::build::edits::{FLAGS_TEMPORARY_ON_REZ, FLAGS_USE_PHYSICS};
            assert!(left_out(FLAGS_TEMPORARY_ON_REZ) && left_out(FLAGS_USE_PHYSICS | 4));
            assert!(!left_out(0) && !left_out(!(FLAGS_TEMPORARY_ON_REZ | FLAGS_USE_PHYSICS)));
            // what moves now (a prim that spins) is out of the print too, and back
            // in it once still: stopping changes the print
            assert!(in_print(0, false) && !in_print(0, true) && !in_print(FLAGS_USE_PHYSICS, false));
        }
        assert_eq!(print_taken(77, false), 77);
        for print in [0, 1, 77, u64::MAX] {
            let kept = print_taken(print, true);
            assert!(kept != print && kept != 0, "{print}: compared as changed, and not as no print");
        }
    }

    #[test]
    fn with_the_far_land_on_the_maps_still_get_the_parts_in_range() {
        let land = HashMap::from([((1000, 1000), [u32::MAX; 2])]);
        let start = Instant::now();
        let place = ((1000, 1000), (0, 0));
        let asked = |kept: Option<[u16; 16]>, whole: bool, draw_distance: f32, quiet: bool| {
            let kept = kept.map(|k| HashMap::from([((1000, 1000), Some(k))]));
            let mut rounds = Rounds::default();
            let a = |secs: u64| Around {
                now: start + Duration::from_secs(secs),
                eye: (256_000.0 + 32.0, 256_000.0 + 32.0),
                over_sea: 2.0,
                draw_distance,
                land: &land,
                quiet,
                kept: kept.as_ref(),
                whole,
                hold: false,
            };
            rounds.next(&a(0));
            (20..60).find_map(|t| rounds.next(&a(t)).filter(|n| n.1 == place).map(|n| n.2))
        };
        let ask = |kept: Option<[u16; 16]>, whole: bool, draw_distance: f32| asked(kept, whole, draw_distance, true);
        // a short draw distance: the square is never all within it
        assert_eq!(ask(None, true, 40.0), None, "the far land alone waits for the whole square");
        let parts = ask(Some([0; 16]), true, 40.0).expect("the maps' parts, far land on");
        assert!(parts != 0 && parts != ALL);
        assert_eq!(ask(Some([0; 16]), false, 40.0), Some(parts), "as with the far land off");
        // all within it, and all kept for the maps: still whole for the far
        // land, and not again for the maps alone
        assert_eq!(ask(Some([u16::MAX; 16]), true, 50.0), Some(ALL));
        assert_eq!(ask(Some([u16::MAX; 16]), false, 50.0), None);
        // something building elsewhere: the maps' parts are still taken (their
        // own square's objects are waited for in `Scene::survey`), the far
        // land's whole square is not
        assert_eq!(asked(Some([0; 16]), true, 40.0, false), Some(parts));
        assert_eq!(asked(Some([u16::MAX; 16]), true, 50.0, false), None);
        assert_eq!(asked(None, true, 50.0, false), None);
    }

    #[test]
    fn a_square_is_surveyed_again_for_the_maps_only_for_enough_new_parts() {
        let land = HashMap::from([((1000, 1000), [u32::MAX; 2])]);
        let start = Instant::now();
        let place = ((1000, 1000), (0, 0));
        let ask = |kept: [u16; 16], eye: (f64, f64)| {
            let kept = HashMap::from([((1000, 1000), Some(kept))]);
            let mut rounds = Rounds::default();
            let a = |secs: u64| Around {
                now: start + Duration::from_secs(secs),
                eye: (256_000.0 + eye.0, 256_000.0 + eye.1),
                over_sea: 2.0,
                draw_distance: 50.0,
                land: &land,
                quiet: true,
                kept: Some(&kept),
                whole: false,
                hold: false,
            };
            rounds.next(&a(0));
            std::iter::successors(rounds.next(&a(20)), |_| rounds.next(&a(22)))
                .find(|(_, p, _)| *p == place)
                .map(|n| n.2)
        };
        // in the middle of the square: all of it within
        assert_eq!(ask([0; 16], (32.0, 32.0)), Some(ALL));
        assert_eq!(ask([ALL; 16], (32.0, 32.0)), None, "kept recently");
        // all of it kept but one part: that one is worth a round
        let mut one_left = [ALL; 16];
        one_left[0] = ALL & !1;
        assert_eq!(ask(one_left, (32.0, 32.0)), Some(ALL));
        // half of it kept, two new parts in range: not yet
        let mut half = [0; 16];
        half[0] = 0x00FF;
        assert_eq!(ask(half, (32.0, 4.0)), None);
        // nothing kept: whatever is in range
        assert_eq!(ask([0; 16], (32.0, -30.0)).map(|p| p & !0xFF), Some(0), "the southern parts only");
        // still being read: later
        let reading = HashMap::from([((1000, 1000), None)]);
        let mut rounds = Rounds::default();
        let a = |secs: u64| Around {
            now: start + Duration::from_secs(secs),
            eye: (256_000.0 + 32.0, 256_000.0 + 32.0),
            over_sea: 2.0,
            draw_distance: 128.0,
            land: &land,
            quiet: true,
            kept: Some(&reading),
            whole: false,
            hold: false,
        };
        rounds.next(&a(0));
        assert_eq!(rounds.next(&a(20)), None);
    }

    #[test]
    fn a_square_not_ready_is_tried_again_once_settled_and_stale_parts_go() {
        let land = HashMap::from([((1000, 1000), [u32::MAX; 2])]);
        let kept = HashMap::from([((1000, 1000), Some([0u16; 16]))]);
        let start = Instant::now();
        let a = |secs: u64| Around {
            now: start + Duration::from_secs(secs),
            eye: (256_000.0 + 32.0, 256_000.0 + 32.0),
            over_sea: 2.0,
            draw_distance: 50.0,
            land: &land,
            quiet: true,
            kept: Some(&kept),
            whole: false,
            hold: false,
        };
        let mut rounds = Rounds::default();
        rounds.next(&a(0));
        let (tag, place, parts) = rounds.next(&a(20)).expect("settled");
        assert!(rounds.waits(place));
        rounds.not_ready(tag, start + Duration::from_secs(20));
        assert_eq!(rounds.next(&a(22)), None, "put off until settled again");
        let (mut tag, again, _) = rounds.next(&a(32)).expect("asked again once settled");
        assert_eq!(again, place);
        // put off three times for the shapes of its objects: then taken
        // without them
        let mut out = Rounds::default();
        out.next(&a(0));
        for t in [20, 40, 60] {
            let (tag, _, _) = out.next(&a(t)).expect("asked");
            assert!(out.waits(place), "at {t}");
            out.not_ready(tag, start + Duration::from_secs(t));
        }
        assert!(!out.waits(place));
        let mut t = 32;
        // put off for its textures (the round not ready counted): taken as
        // it is at the third, until kept
        for spent in [false, false, true] {
            let (_, _, was) = rounds.back(tag, start + Duration::from_secs(t)).expect("back");
            assert_eq!(was, spent, "at {t}");
            rounds.put_off(place, parts, start + Duration::from_secs(t));
            if spent {
                break;
            }
            tag = loop {
                t += 2;
                if let Some((tag, p, _)) = rounds.next(&a(t)) {
                    assert_eq!(p, place);
                    break tag;
                }
                assert!(t < 200, "never asked again");
            };
        }
        rounds.kept(place, u16::MAX);
        assert!(rounds.tries.is_empty());
        // the fresh parts of a kept region, none once it is stale
        let six = MAPS_AGAIN;
        let now = 1_000_000;
        let survey = RegionSurvey {
            squares: 0,
            parts: [3; 16],
            seen: now - 3600,
            prints: [0; 16],
            jpeg: Vec::new(),
            tops: Vec::new(),
        };
        assert_eq!(survey.fresh_parts(now, six), [3; 16], "an hour old");
        assert_eq!(survey.fresh_parts(now + six.as_secs(), six), [0; 16], "past the safety net");
    }

    #[test]
    fn a_square_never_ready_does_not_hold_back_the_others() {
        let land = HashMap::from([((1000, 1000), [u32::MAX; 2])]);
        let kept = HashMap::from([((1000, 1000), Some([0u16; 16]))]);
        let start = Instant::now();
        let a = |secs: u64| Around {
            now: start + Duration::from_secs(secs),
            eye: (256_000.0 + 32.0, 256_000.0 + 32.0),
            over_sea: 2.0,
            draw_distance: 120.0,
            land: &land,
            quiet: true,
            kept: Some(&kept),
            whole: false,
            hold: false,
        };
        let mut rounds = Rounds::default();
        rounds.next(&a(0));
        let (tag, nearest, _) = rounds.next(&a(20)).expect("settled");
        assert_eq!(nearest, ((1000, 1000), (0, 0)));
        rounds.not_ready(tag, start + Duration::from_secs(20));
        let (_, other, _) = rounds.next(&a(22)).expect("another square meanwhile");
        assert_ne!(other, nearest);
    }

    #[test]
    fn parts_the_survey_no_longer_holds_are_asked_again_this_session() {
        let (place, now) = (((1000, 1000), (1, 2)), Instant::now());
        let mut rounds = Rounds::default();
        rounds.done.insert(place, (now, 0b1111));
        // the square's objects changed: the survey kept only the parts
        // pictured since
        rounds.kept(place, 0b0011);
        assert_eq!(rounds.done.get(&place).map(|d| d.1), Some(0b0011));
        rounds.kept(place, 0);
        assert!(!rounds.done.contains_key(&place), "nothing left: as if never surveyed");
    }

    #[test]
    fn another_grid_starts_over_with_new_request_numbers() {
        let mut rounds = Rounds {
            next: 7,
            ..Rounds::default()
        };
        rounds.done.insert(((1000, 1000), (0, 0)), (Instant::now(), ALL));
        rounds.reset();
        assert_eq!(rounds.next, 7, "a late picture of the other grid answers no new request");
        assert!(rounds.done.is_empty());
    }

    #[test]
    fn a_capture_for_the_maps_alone_does_not_put_off_the_whole_square() {
        let (place, start) = (((1000, 1000), (1, 2)), Instant::now());
        let land = HashMap::new();
        let a = Around {
            now: start + SETTLED,
            eye: (0.0, 0.0),
            over_sea: 2.0,
            draw_distance: 50.0,
            land: &land,
            quiet: true,
            kept: None,
            whole: false,
            hold: false,
        };
        let mut rounds = Rounds::default();
        rounds.in_range.insert(place, [Some(start); 16]);
        rounds.done.insert(place, (start, 0b11));
        assert_eq!(rounds.wanted(&a, place), Some(ALL), "some parts only: the whole square now");
        // (two captures of a half each add up to all its parts, and are
        // still no whole capture)
        rounds.done.insert(place, (start, ALL));
        assert_eq!(rounds.wanted(&a, place), Some(ALL), "its parts all taken, never whole");
        rounds.asked = Some((1, place, ALL, start));
        assert_eq!(rounds.back(1, start), Some((place, ALL, false)));
        assert_eq!(rounds.wanted(&a, place), None, "the whole square lately: not again yet");
    }
}
