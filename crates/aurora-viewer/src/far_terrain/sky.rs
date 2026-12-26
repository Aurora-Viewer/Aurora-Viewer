// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Alchemy sources (indra/):
//   [Second Life viewer] llmath/xform.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] llmath/xform.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llviewerobjectlist.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (prim height filter)
//   [Firestorm] newview/app_settings/settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Alchemy] newview/app_settings/settings_alchemy.xml
//     no copyright line in its header: the sources' authors
//     no licence in its header: originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The maps' pictures of what is built in the sky (Aurora's own, with the
//! maps' own pictures of `survey.rs`): the ground's picture stops 450 m
//! over the land, so from a skybox higher up nothing was pictured. Over it
//! the sky is cut in floors, each with a picture of its own, taken from
//! above like the ground's while the camera is on that floor.
//!
//! A floor is 250 m high, and the floors change at 450 m, 700 m, 950 m and
//! so on up to the highest object of any grid (10 000 m, `OS_MAX_OBJECT_Z`
//! of Firestorm's indra/llmath/xform.h, for OpenSim; Second Life stops at
//! 4096 m, `MAX_OBJECT_Z` of the Second Life viewer's xform.h, and the
//! floors over it are never pictured there: a floor costs nothing until
//! the camera is on it with something built, `LIMIT`): what is built on a multiple
//! of 500 m, as skyboxes usually are, stands 50 m over the bottom of its
//! floor, not across two. 250 m is also how far over and under the avatar
//! Firestorm and Alchemy show objects on the mini-map
//! (`MiniMapPrimMaxVertDistance`, 256 m, applied in
//! indra/newview/llviewerobjectlist.cpp). The lowest floor shown starts
//! where the ground's picture ends: the floors under it (those under 450 m,
//! counted from 200 m down so that the changes keep to the fifties) lie
//! inside the ground's picture, and no map is ever on them.
//!
//! Only what this viewer has loaded is pictured, and that reaches the draw
//! distance: a floor is pictured in four layers, those near enough of the
//! camera, and the others added as it goes up or down, like the parts of a
//! square as it comes nearer. Nothing leaves this PC.

use super::heights::{Cell, Kept, Store};
use super::survey::{
    BETWEEN, CHANGED_STILL, COLORS, LOADING, LOST, MAPS_AGAIN, PART, PARTS, PATIENCE, Place, QUALITY, SETTLED, SQUARE, SQUARES, see_through,
};
use aurora_render::far_survey::{CUTS, PIXELS, Picture};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A floor: 0 the ground's own picture (`survey.rs`), then the sky's from
/// the lowest up.
pub type Floor = u8;
pub const GROUND: Floor = 0;
/// Where the second floor of the sky starts (m), and how high each is.
const FIRST: f32 = 200.0;
pub const TALL: f32 = 250.0;
/// The highest an object can be on any grid (m): OpenSim's, `OS_MAX_OBJECT_Z`
/// of Firestorm. One limit for every grid: it only names the floor of a
/// height, nothing goes through the floors, and Second Life's objects stop
/// at 4096 m (`MAX_OBJECT_Z`), so its higher floors stay empty.
const LIMIT: f32 = 10_000.0;
/// The layers a floor is pictured in (the first of the survey's cuts: the
/// others are not drawn, `Survey::cuts`), and theirs (m). Four: a square's
/// parts keep theirs in four bits each (`SkyFloor::layers`).
pub const LAYERS: usize = 4;
const _: () = assert!(LAYERS <= CUTS.len());
const LAYER: f32 = TALL / LAYERS as f32;
/// Every layer of a floor.
pub const WHOLE: u8 = (1 << LAYERS) - 1;
/// The prints of a square's objects on a floor, one a layer: what loads of
/// a floor is what stands within the draw distance of the camera, so each
/// layer is compared for itself, when all of it is in range.
pub type Prints = [u64; LAYERS];
/// How far over the land, or the sea, the ground's picture goes (m).
pub const GROUND_TOP: f32 = CUTS[CUTS.len() - 1];
/// How far past a floor's end the map stays on it (m): no flicker for
/// someone standing where two floors meet.
const MARGIN: f32 = 8.0;
/// The floors kept of a region, the last seen ones.
const KEPT_FLOORS: usize = 8;
/// What a pixel with nothing holds is far under this.
const SOMETHING: f32 = -1.0e8;

/// The highest floor.
pub fn last() -> Floor {
    1 + ((LIMIT - FIRST) / TALL).ceil() as Floor
}

/// Where a floor of the sky starts (m): its heights are counted from there.
/// The lowest one's is under the sea, and what it shows starts where the
/// ground's picture ends.
pub fn bottom(floor: Floor) -> f32 {
    FIRST + TALL * (f32::from(floor) - 2.0)
}

/// How far over the sea, or the land where it stands higher, the ground's
/// picture goes at a place (m).
pub fn ground_top(water: f32, ground: Option<f32>) -> f32 {
    ground.filter(|g| g.is_finite()).map_or(water, |g| g.max(water)) + GROUND_TOP
}

/// The floor of a height (m), `ground_top` being where the ground's
/// picture ends there.
pub fn of(z: f32, ground_top: f32) -> Floor {
    if z.is_nan() || z < ground_top {
        return GROUND;
    }
    (((z - FIRST) / TALL).floor() + 2.0).clamp(1.0, f32::from(last())) as Floor
}

/// The floor a map shows for someone at a height, having shown `was`: the
/// same one until they are `MARGIN` past its end.
pub fn shown(z: f32, ground_top: f32, was: Option<Floor>) -> Floor {
    let now = of(z, ground_top);
    let stays = |floor: Floor| match floor {
        GROUND => z < ground_top + MARGIN,
        _ => {
            let from = bottom(floor);
            z >= ground_top - MARGIN && z >= from - MARGIN && (z < from + TALL + MARGIN || floor == last())
        }
    };
    was.filter(|was| *was != now && stays(*was)).unwrap_or(now)
}

/// The layer of a height over its floor's bottom (m).
fn layer_of(over: f32) -> usize {
    ((over / LAYER) as usize).min(LAYERS - 1)
}

/// The layers of a floor within the draw distance of a camera at `eye` (m
/// high), for a place whose farthest point lies `reach` metres away on the
/// map: those whose middle is near enough. What is loaded goes that far
/// from the camera, so only those layers show all that stands in them.
pub fn in_range(eye: f32, floor: Floor, reach: f64, draw_distance: f32) -> u8 {
    (0..LAYERS)
        .filter(|k| {
            let middle = bottom(floor) + (*k as f32 + 0.5) * LAYER;
            reach.hypot(f64::from(eye - middle)) <= f64::from(draw_distance)
        })
        .fold(0, |m, k| m | 1 << k)
}

/// The layers whose print an object counts in, standing from `low` to
/// `high` (m) where the ground's picture ends at `ground_top`: those of
/// `floor` it reaches into, over where the ground's picture ends; for the
/// ground's (None), the first alone, if it reaches under that.
pub fn layers_shown(floor: Option<Floor>, (low, high): (f32, f32), ground_top: f32) -> u8 {
    let Some(floor) = floor else {
        return u8::from(low <= ground_top);
    };
    (0..LAYERS)
        .filter(|k| {
            let from = bottom(floor) + *k as f32 * LAYER;
            high >= from.max(ground_top) && low <= from + LAYER
        })
        .fold(0, |m, k| m | 1 << k)
}

/// The land an object's print goes by (`print_bound`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Under {
    /// The land under its centre.
    Centre,
    /// The highest land under all of it.
    Highest,
    /// The lowest.
    Lowest,
}

/// Which land says where the ground's picture ends under an object, for its
/// print (`layers_shown`): the land rises and falls under what is wide, and
/// a picture goes by the land under each of its points (far_survey.wgsl,
/// `survey_top`). Where the land under its centre (`centre_top`) does not
/// settle it, the ground's print (None) goes by the highest under it, a
/// floor's by the lowest: counted once too often, an object only has its
/// square compared again; left out, its going would leave it in the picture.
/// `highest_top` is where the ground's picture ends over the highest land
/// loaded: what stands over that is in no ground's picture.
pub fn print_bound(floor: Option<Floor>, low: f32, centre_top: f32, highest_top: f32) -> Under {
    match floor {
        None if low > centre_top && low <= highest_top => Under::Highest,
        Some(floor) if centre_top > bottom(floor) => Under::Lowest,
        _ => Under::Centre,
    }
}

/// A height over a floor's bottom as it is kept: 0 nothing, else one more
/// than its metres. A layer ends on a half metre (62.5 m): what stands in
/// the half over it is kept a metre up, so that the metres kept say its
/// layer (`layer_kept`).
fn top_of(over: f32) -> u8 {
    let over = over.clamp(0.0, TALL);
    let metres = over as u8;
    1 + metres + u8::from(layer_of(f32::from(metres)) < layer_of(over))
}

/// The layer of a height as it is kept (`top_of`, not 0).
fn layer_kept(top: u8) -> usize {
    layer_of(f32::from(top.saturating_sub(1)))
}

/// One square of a floor taken from its pictures: colours (RGB, one a
/// metre, north up) and how high what shows is (`top_of`, the same way),
/// in the `parts` and the `layers` asked.
#[derive(Debug, Clone, PartialEq)]
pub struct SkySquare {
    pub colors: Vec<u8>,
    pub tops: Vec<u8>,
    pub parts: u16,
    pub layers: u8,
    /// The print of its objects in each layer as it was pictured, 0 where
    /// not known (a layer not asked, or not all of it within the draw
    /// distance: some of its objects may not have come).
    pub print: Prints,
}

impl SkySquare {
    /// A square where nothing stands in the layers asked: no picture needed.
    pub fn empty(parts: u16, layers: u8) -> SkySquare {
        let side = COLORS / SQUARES as usize;
        SkySquare {
            colors: vec![0; side * side * 3],
            tops: vec![0; side * side],
            parts,
            layers,
            print: [0; LAYERS],
        }
    }

    /// The `parts` of a square of `floor` in its `layers`; None when the
    /// pictures are not the size asked, or too much of those parts is still
    /// loading, unless the patience for it is `spent`.
    pub fn of(picture: &Picture, floor: Floor, parts: u16, layers: u8, spent: bool) -> Option<SkySquare> {
        let side = PIXELS as usize;
        if parts == 0 || layers & WHOLE == 0 {
            return None;
        }
        let whole = |l: &aurora_render::far_survey::Layer| {
            l.rgba.len() == side * side * 4 && l.heights.len() == side * side && l.veil.len() == side * side * 4
        };
        let cuts = picture.layers.get(1..=LAYERS).filter(|c| c.iter().all(whole))?;
        let part = side / PARTS as usize;
        // (north up: the first row is the north edge)
        let ours = |p: usize| parts & 1 << ((PARTS as usize - 1 - p / side / part) * PARTS as usize + p % side / part) != 0;
        let from = bottom(floor);
        let mut seen: Vec<Option<([u8; 3], f32)>> = Vec::with_capacity(side * side);
        let mut loading = 0u32;
        for p in 0..side * side {
            // a cut holds the highest thing under it: from the highest one
            // asked down, the first whose thing stands in a layer asked
            let mut found = None;
            for k in (0..LAYERS).rev().filter(|k| layers & 1 << k != 0) {
                let cut = &cuts[k];
                let veil = &cut.veil[p * 4..p * 4 + 4];
                let h = cut.heights[p];
                let solid = (h > SOMETHING && layers & 1 << layer_of(h - from) != 0).then(|| {
                    let c = &cut.rgba[p * 4..p * 4 + 4];
                    ([c[0], c[1], c[2]], h, c[3] == 0)
                });
                // (a see-through face with nothing under it in the floor
                // shows as itself: a glass platform)
                found = match (solid, veil[3]) {
                    (Some((rgb, h, grey)), 0) => Some((rgb, h, grey)),
                    // (255: a see-through face still loading)
                    (Some((rgb, h, _)), 255) => Some((rgb, h, true)),
                    (Some((rgb, h, grey)), a) => Some((see_through(rgb, [veil[0], veil[1], veil[2]], a), h, grey)),
                    (None, 0) => None,
                    (None, a) => {
                        // a cut holds all that is see-through under it, down
                        // to the floor's bottom: this one stands in the
                        // lowest layer whose cut shows the same
                        let mut l = k;
                        while l > 0 && cuts[l - 1].veil[p * 4..p * 4 + 4] == *veil {
                            l -= 1;
                        }
                        // (taken as standing in the middle of its layer:
                        // kept to the metre, its bottom would count in the
                        // one under)
                        (layers & 1 << l != 0).then(|| ([veil[0], veil[1], veil[2]], from + (l as f32 + 0.5) * LAYER, a == 255))
                    }
                };
                if found.is_some() {
                    break;
                }
            }
            loading += u32::from(found.is_some_and(|f| f.2) && ours(p));
            seen.push(found.map(|(rgb, h, _)| (rgb, h)));
        }
        let area = (side * side) as f32 * parts.count_ones() as f32 / (PARTS * PARTS) as f32;
        if !spent && loading as f32 > LOADING * area {
            return None;
        }
        // two pixels a metre: the colours of those with something, the
        // highest of them
        let half = side / 2;
        let mut colors = Vec::with_capacity(half * half * 3);
        let mut tops = Vec::with_capacity(half * half);
        for y in 0..half {
            for x in 0..half {
                let (mut sum, mut n, mut high) = ([0u32; 3], 0u32, f32::MIN);
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    if let Some((rgb, h)) = seen[(y * 2 + dy) * side + x * 2 + dx] {
                        for (s, c) in sum.iter_mut().zip(rgb) {
                            *s += u32::from(c);
                        }
                        n += 1;
                        high = high.max(h);
                    }
                }
                if n == 0 {
                    colors.extend([0; 3]);
                    tops.push(0);
                } else {
                    colors.extend(sum.map(|s| ((s + n / 2) / n) as u8));
                    tops.push(top_of(high - from));
                }
            }
        }
        Some(SkySquare {
            colors,
            tops,
            parts,
            layers,
            print: [0; LAYERS],
        })
    }
}

/// What is kept of one floor of a region.
#[derive(Debug, Clone, PartialEq)]
pub struct SkyFloor {
    pub floor: Floor,
    /// When it was last added to (seconds since 1970).
    pub seen: u64,
    /// The parts of each square pictured, as `RegionSurvey::parts`, and the
    /// layers of each part pictured: four bits a part, the same way.
    pub parts: [u16; 16],
    pub layers: [u64; 16],
    /// The print of each square's objects in each layer of this floor when
    /// it was last pictured whole, 0 if not known.
    pub prints: [Prints; 16],
    /// How high what shows is (`top_of`), a metre each, north up.
    tops: Vec<u8>,
    /// The colours, north up (JPEG of `COLORS` square).
    jpeg: Vec<u8>,
}

impl SkyFloor {
    fn blank(floor: Floor) -> SkyFloor {
        SkyFloor {
            floor,
            seen: 0,
            parts: [0; 16],
            layers: [0; 16],
            prints: [[0; LAYERS]; 16],
            tops: vec![0; COLORS * COLORS],
            jpeg: Vec::new(),
        }
    }

    /// The floor's colours (RGB, north up); black before any were kept.
    pub fn colors(&self) -> Option<Vec<u8>> {
        if self.jpeg.is_empty() {
            return Some(vec![0; COLORS * COLORS * 3]);
        }
        let image = image::load_from_memory_with_format(&self.jpeg, image::ImageFormat::Jpeg)
            .ok()?
            .to_rgb8();
        (image.dimensions() == (COLORS as u32, COLORS as u32)).then(|| image.into_raw())
    }

    /// How high what shows at a place is over the floor's bottom (m; a
    /// metre each, north up), None where nothing does.
    pub fn top(&self, x: usize, y: usize) -> Option<f32> {
        let t = *self.tops.get(y * COLORS + x).filter(|_| x < COLORS)?;
        (t != 0).then(|| f32::from(t - 1))
    }

    /// Whether anything shows on it.
    pub fn any(&self) -> bool {
        self.tops.iter().any(|t| *t != 0)
    }

    /// The layers of each part of each square kept, if the floor was added
    /// to less than `within` ago at `now` (seconds since 1970); none else.
    pub fn fresh_layers(&self, now: u64, within: Duration) -> [u64; 16] {
        if now.saturating_sub(self.seen) < within.as_secs() {
            self.layers
        } else {
            [0; 16]
        }
    }
}

/// What is kept of a region's sky: the floors pictured.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RegionSky {
    pub floors: Vec<SkyFloor>,
}

impl RegionSky {
    pub fn floor(&self, floor: Floor) -> Option<&SkyFloor> {
        self.floors.iter().find(|f| f.floor == floor)
    }

    /// This sky with the parts of one more square of a floor in it. A
    /// pixel takes what was just pictured where that stands higher than
    /// what it held, or where what it held stands in a layer just
    /// pictured: the layers out of range keep what they showed. The floor
    /// starts over if not `keep` (too old); a layer of the square does if
    /// it is one of `fresh`, or if its print is another (its objects
    /// changed): what showed in it goes, and the layers under it are to be
    /// pictured again, for what it hid. Past `KEPT_FLOORS`, the floors seen
    /// longest ago go.
    pub fn with(
        old: Option<&RegionSky>,
        floor: Floor,
        square: (u32, u32),
        seen: u64,
        new: &SkySquare,
        keep: bool,
        fresh: u8,
    ) -> Option<RegionSky> {
        let mut sky = old.cloned().unwrap_or_default();
        let was = sky.floors.iter().position(|f| f.floor == floor).map(|at| sky.floors.remove(at));
        let mut kept = was.filter(|_| keep).unwrap_or_else(|| SkyFloor::blank(floor));
        let mut colors = kept.colors()?;
        let at = (square.1 * SQUARES + square.0) as usize;
        let prints = kept.prints.get_mut(at)?;
        let stale = (0..LAYERS)
            .filter(|k| prints[*k] != 0 && new.print[*k] != 0 && prints[*k] != new.print[*k])
            .fold(fresh & WHOLE, |m, k| m | 1 << k);
        for (k, print) in prints.iter_mut().enumerate() {
            if new.print[k] != 0 {
                *print = new.print[k];
            } else if stale & 1 << k != 0 {
                *print = 0;
            }
        }
        let side = COLORS / SQUARES as usize;
        let part = side / PARTS as usize;
        if new.colors.len() != side * side * 3 || new.tops.len() != side * side {
            return None;
        }
        // (north up: the square's first row is its north edge)
        let (x0, y0) = (square.0 as usize * side, (SQUARES as usize - 1 - square.1 as usize) * side);
        for row in 0..side {
            let py = PARTS as usize - 1 - row / part;
            for col in 0..side {
                let to = (y0 + row) * COLORS + x0 + col;
                let held = kept.tops.get_mut(to)?;
                if *held != 0 && stale & 1 << layer_kept(*held) != 0 {
                    *held = 0;
                }
                if new.parts & 1 << (py * PARTS as usize + col / part) == 0 {
                    continue;
                }
                let from = row * side + col;
                let top = new.tops[from];
                let again = *held != 0 && new.layers & 1 << layer_kept(*held) != 0;
                if top > *held || again {
                    *held = top;
                    colors
                        .get_mut(to * 3..to * 3 + 3)?
                        .copy_from_slice(&new.colors[from * 3..from * 3 + 3]);
                }
            }
        }
        if stale != 0 {
            // (the highest stale layer and all under it)
            let gone = u64::from(u8::MAX >> stale.leading_zeros() & WHOLE);
            kept.layers[at] &= !(gone * 0x1111_1111_1111_1111);
        }
        for p in (0..PARTS * PARTS).filter(|p| new.parts & 1 << p != 0) {
            kept.layers[at] |= u64::from(new.layers & WHOLE) << (p * 4);
        }
        kept.parts[at] = (0..PARTS * PARTS)
            .filter(|p| kept.layers[at] >> (p * 4) & u64::from(WHOLE) != 0)
            .fold(0, |m, p| m | 1 << p);
        kept.seen = seen;
        kept.jpeg.clear();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut kept.jpeg, QUALITY)
            .encode(&colors, COLORS as u32, COLORS as u32, image::ExtendedColorType::Rgb8)
            .ok()?;
        sky.floors.push(kept);
        // (the one just pictured first, whatever the clock says: put back,
        // it would be dropped and pictured again for ever)
        sky.floors.sort_by(|a, b| {
            (a.floor != floor)
                .cmp(&(b.floor != floor))
                .then(b.seen.cmp(&a.seen))
                .then(a.floor.cmp(&b.floor))
        });
        sky.floors.truncate(KEPT_FLOORS);
        sky.floors.sort_by_key(|f| f.floor);
        Some(sky)
    }

    /// When it was last added to (seconds since 1970).
    pub fn seen(&self) -> u64 {
        self.floors.iter().map(|f| f.seen).max().unwrap_or(0)
    }
}

/// Runs of the same byte, each as its length (up to 65535) and the byte:
/// the heights of a floor are mostly nothing, and roofs are flat.
fn pack(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for run in data.chunk_by(|a, b| a == b) {
        for piece in run.chunks(usize::from(u16::MAX)) {
            out.extend_from_slice(&(piece.len() as u16).to_le_bytes());
            out.push(piece[0]);
        }
    }
    out
}

/// `pack`'s data back, None unless it is `len` bytes.
fn unpack(data: &[u8], len: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(len);
    for run in data.as_chunks::<3>().0 {
        let n = usize::from(u16::from_le_bytes([run[0], run[1]]));
        if n == 0 || out.len() + n > len {
            return None;
        }
        out.resize(out.len() + n, run[2]);
    }
    (out.len() == len && data.len().is_multiple_of(3)).then_some(out)
}

const MAGIC: [u8; 4] = *b"AFSK";
const VERSION: u16 = 1;

/// Whose a sky file is, without the rest of it: the grid's mark, the
/// region and when it was last added to (`survey::survey_header`'s for a
/// region whose sky alone is kept). None for another file.
pub(super) fn sky_header(data: &[u8]) -> Option<(u64, Cell, u64)> {
    let u64_at = |at: usize| Some(u64::from_le_bytes(data.get(at..at + 8)?.try_into().ok()?));
    if data.get(..4)? != MAGIC || data.get(4..6)? != VERSION.to_le_bytes() {
        return None;
    }
    let (x, y) = aurora_net::handle_to_origin(u64_at(16)?);
    Some((u64_at(8)?, (x / 256, y / 256), u64_at(24)?))
}

impl Kept for RegionSky {
    const EXTENSION: &'static str = "sky";

    fn encode(&self, key: u64, handle: u64) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&MAGIC);
        out.extend_from_slice(&VERSION.to_le_bytes());
        out.extend_from_slice(&(self.floors.len() as u16).to_le_bytes());
        out.extend_from_slice(&key.to_le_bytes());
        out.extend_from_slice(&handle.to_le_bytes());
        out.extend_from_slice(&self.seen().to_le_bytes());
        for f in &self.floors {
            let tops = pack(&f.tops);
            out.push(f.floor);
            out.extend_from_slice(&f.seen.to_le_bytes());
            for p in f.parts {
                out.extend_from_slice(&p.to_le_bytes());
            }
            for v in f.layers.iter().chain(f.prints.iter().flatten()) {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&(tops.len() as u32).to_le_bytes());
            out.extend_from_slice(&tops);
            out.extend_from_slice(&(f.jpeg.len() as u32).to_le_bytes());
            out.extend_from_slice(&f.jpeg);
        }
        out
    }

    fn decode(data: &[u8], key: u64, handle: u64) -> Option<RegionSky> {
        let mut at = 0usize;
        let mut take = |n: usize| {
            let part = data.get(at..at.checked_add(n)?)?;
            at += n;
            Some(part)
        };
        let u16_of = |b: &[u8]| Some(u16::from_le_bytes(b.try_into().ok()?));
        let u32_of = |b: &[u8]| Some(u32::from_le_bytes(b.try_into().ok()?) as usize);
        let u64_of = |b: &[u8]| Some(u64::from_le_bytes(b.try_into().ok()?));
        if take(4)? != MAGIC || u16_of(take(2)?)? != VERSION {
            return None;
        }
        let count = usize::from(u16_of(take(2)?)?);
        if u64_of(take(8)?)? != key || u64_of(take(8)?)? != handle || count > KEPT_FLOORS {
            return None;
        }
        take(8)?;
        let mut floors = Vec::with_capacity(count);
        for _ in 0..count {
            let floor = *take(1)?.first()?;
            let seen = u64_of(take(8)?)?;
            let mut parts = [0; 16];
            for p in &mut parts {
                *p = u16_of(take(2)?)?;
            }
            let (mut layers, mut prints) = ([0; 16], [[0; LAYERS]; 16]);
            for v in layers.iter_mut().chain(prints.iter_mut().flatten()) {
                *v = u64_of(take(8)?)?;
            }
            let tops = u32_of(take(4)?)?;
            let tops = unpack(take(tops)?, COLORS * COLORS)?;
            let jpeg = u32_of(take(4)?)?;
            let kept = SkyFloor {
                floor,
                seen,
                parts,
                layers,
                prints,
                tops,
                jpeg: take(jpeg)?.to_vec(),
            };
            // (a floor out of the sky, one kept twice or a picture cut
            // short is found here, not at each map)
            if floor == GROUND || floor > last() || floors.iter().any(|f: &SkyFloor| f.floor == floor) || kept.colors().is_none() {
                return None;
            }
            floors.push(kept);
        }
        Some(RegionSky { floors })
    }

    fn same(&self, other: &Self) -> bool {
        self == other
    }
}

/// What `SkyRounds` goes by.
pub struct SkyAround<'a> {
    pub now: Instant,
    /// Nothing is asked now (a photo job has the renderer,
    /// `Input::survey_held`): what is in range is followed all the same.
    pub hold: bool,
    /// The camera's place on the grid (m), its height and its floor.
    pub eye: (f64, f64),
    pub eye_z: f32,
    pub floor: Floor,
    pub draw_distance: f32,
    /// The real land (`Scene::land_chunks`): only what stands over a
    /// region that is there is pictured.
    pub land: &'a HashMap<Cell, [u32; 2]>,
    /// The layers kept of each part of the regions' squares on that floor
    /// (`SkyFloor::fresh_layers`), None while read.
    pub kept: &'a HashMap<Cell, Option<[u64; 16]>>,
}

/// A square of a floor asked for: its number, and what of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ask {
    pub tag: u64,
    pub floor: Floor,
    pub place: Place,
    pub parts: u16,
    pub layers: u8,
}

/// Chooses the squares of the camera's floor to picture, one at a time.
#[derive(Default)]
pub struct SkyRounds {
    /// The floor the squares in range are of: another one starts them over.
    floor: Floor,
    /// The layers of each part of each square in range, and since when.
    in_range: HashMap<Place, [(u8, Option<Instant>); 16]>,
    /// The layers of each part pictured this session, and when the last
    /// of them was asked: they are pictured again after `MAPS_AGAIN`, as
    /// what is kept of them.
    done: HashMap<(Floor, Place), (Instant, [u8; 16])>,
    last: Option<Instant>,
    asked: Option<(Ask, Instant)>,
    next: u64,
    /// How many times each square came back of no use in a row.
    tries: HashMap<(Floor, Place), u8>,
}

/// The requests of the sky's rounds are numbered apart from the ground's
/// (`survey::Rounds`): a picture answers one of them only.
const SKY_TAG: u64 = 1 << 63;

impl SkyRounds {
    /// Everything starts over (another grid), but the request numbers go on.
    pub fn reset(&mut self) {
        *self = SkyRounds {
            next: self.next,
            ..SkyRounds::default()
        };
    }

    /// A region forgotten: its squares start over.
    pub fn forget(&mut self, cell: Cell) {
        self.in_range.retain(|place, _| place.0 != cell);
        self.done.retain(|(_, place), _| place.0 != cell);
        self.tries.retain(|(_, place), _| place.0 != cell);
        if self.asked.is_some_and(|(ask, _)| ask.place.0 == cell) {
            self.asked = None;
        }
    }

    /// Whether `next` may ask for a square now.
    pub fn due(&self, now: Instant) -> bool {
        let waiting = self.asked.is_some_and(|(_, t)| now.duration_since(t) <= LOST);
        !waiting && self.last.is_none_or(|t| now.duration_since(t) >= BETWEEN)
    }

    /// The next square to picture, None on the ground's floor.
    pub fn next(&mut self, a: &SkyAround) -> Option<Ask> {
        if self.asked.is_some_and(|(_, t)| a.now.duration_since(t) > LOST) {
            self.asked = None;
        }
        if self.asked.is_some() || self.last.is_some_and(|t| a.now.duration_since(t) < BETWEEN) {
            return None;
        }
        self.last = Some(a.now);
        if self.floor != a.floor {
            self.floor = a.floor;
            self.in_range.clear();
        }
        if a.floor == GROUND {
            return None;
        }
        let near = self.near(a);
        self.in_range.retain(|place, _| near.iter().any(|(_, p, _)| p == place));
        for (_, place, layers) in &near {
            let since = self.in_range.entry(*place).or_insert([(0, None); 16]);
            for (s, now) in since.iter_mut().zip(layers) {
                // (more of it in range: what stands there may still load)
                if *now & !s.0 != 0 || *now == 0 {
                    s.1 = (*now != 0).then_some(a.now);
                }
                s.0 = *now;
            }
        }
        if a.hold {
            return None;
        }
        let (_, place, (parts, layers)) = near
            .into_iter()
            .filter_map(|(far, place, _)| Some((far, place, self.wanted(a, place)?)))
            .min_by(|a, b| a.0.total_cmp(&b.0))?;
        self.next += 1;
        let ask = Ask {
            tag: self.next | SKY_TAG,
            floor: a.floor,
            place,
            parts,
            layers,
        };
        self.asked = Some((ask, a.now));
        Some(ask)
    }

    /// The parts of a square to picture now and their layers, None for
    /// none: the layers of the settled part that has the most in range and
    /// misses some of them, and every settled part that has those in range
    /// and misses some. The parts with fewer in range come after.
    fn wanted(&self, a: &SkyAround, place: Place) -> Option<(u16, u8)> {
        let since = self.in_range.get(&place)?;
        let square = (place.1.1 * SQUARES + place.1.0) as usize;
        let kept = a.kept.get(&place.0).copied().flatten()?[square];
        // (not once as old as what is kept of them may be)
        let done = self
            .done
            .get(&(a.floor, place))
            .filter(|(t, _)| a.now.duration_since(*t) < MAPS_AGAIN)
            .map(|d| d.1);
        let have = |p: usize| (kept >> (p * 4)) as u8 & WHOLE | done.map_or(0, |d| d[p]);
        let settled = |p: usize| since[p].1.is_some_and(|t| a.now.duration_since(t) >= SETTLED);
        let layers = (0..16)
            .filter(|p| settled(*p) && since[*p].0 & !have(*p) != 0)
            .map(|p| since[p].0)
            .max_by_key(|l| l.count_ones())?;
        let parts = (0..16)
            .filter(|p| settled(*p) && since[*p].0 & layers == layers && layers & !have(*p) != 0)
            .fold(0u16, |m, p| m | 1 << p);
        Some((parts, layers))
    }

    /// The squares with all their land, how far each reaches, and the
    /// layers of each of their parts within the draw distance; not those
    /// with none.
    fn near(&self, a: &SkyAround) -> Vec<(f64, Place, [u8; 16])> {
        let reach = |x: f64, y: f64, side: f64| {
            let dx = (x - a.eye.0).abs().max((x + side - a.eye.0).abs());
            let dy = (y - a.eye.1).abs().max((y + side - a.eye.1).abs());
            dx.hypot(dy)
        };
        let mut out = Vec::new();
        for (&cell, mask) in a.land {
            for k in 0..SQUARES * SQUARES {
                let (sx, sy) = (k % SQUARES, k / SQUARES);
                let x = f64::from(cell.0 * 256) + f64::from(sx) * f64::from(SQUARE);
                let y = f64::from(cell.1 * 256) + f64::from(sy) * f64::from(SQUARE);
                let layers: [u8; 16] = std::array::from_fn(|p| {
                    let (px, py) = (f64::from(p as u32 % PARTS), f64::from(p as u32 / PARTS));
                    let far = reach(x + px * f64::from(PART), y + py * f64::from(PART), f64::from(PART));
                    in_range(a.eye_z, a.floor, far, a.draw_distance)
                });
                // its four chunks of 32 m
                let whole = [(0, 0), (1, 0), (0, 1), (1, 1)].iter().all(|(dx, dy)| {
                    let bit = (sy * 2 + dy) * 8 + sx * 2 + dx;
                    mask[(bit / 32) as usize] & (1 << (bit % 32)) != 0
                });
                if whole && layers.iter().any(|l| *l != 0) {
                    out.push((reach(x, y, f64::from(SQUARE)), (cell, (sx, sy)), layers));
                }
            }
        }
        out
    }

    /// What was asked came back of no use: later, once settled again.
    pub fn put_off(&mut self, ask: &Ask, now: Instant) {
        let tries = self.tries.entry((ask.floor, ask.place)).or_default();
        *tries = tries.saturating_add(1);
        if let Some((_, done)) = self.done.get_mut(&(ask.floor, ask.place)) {
            for (p, d) in done.iter_mut().enumerate() {
                if ask.parts & 1 << p != 0 {
                    *d &= !ask.layers;
                }
            }
        }
        if let Some(since) = self.in_range.get_mut(&ask.place).filter(|_| self.floor == ask.floor) {
            for (p, s) in since.iter_mut().enumerate() {
                if ask.parts & 1 << p != 0 && s.1.is_some() {
                    s.1 = Some(now);
                }
            }
        }
    }

    /// The square just asked for could not be pictured now (its objects
    /// still loading): put off, the others first.
    pub fn not_ready(&mut self, tag: u64, now: Instant) {
        if let Some((ask, _)) = self.asked.filter(|(ask, _)| ask.tag == tag) {
            self.asked = None;
            self.put_off(&ask, now);
        }
    }

    /// Whether a picture of the square still waits for the shapes of its
    /// objects to come: not once it was put off `PATIENCE` times.
    pub fn waits(&self, floor: Floor, place: Place) -> bool {
        self.tries.get(&(floor, place)).is_none_or(|t| *t < PATIENCE)
    }

    /// A square's picture was kept.
    pub fn kept(&mut self, floor: Floor, place: Place) {
        self.tries.remove(&(floor, place));
    }

    /// What is kept of a region now (`sky`): what was pictured this session
    /// and is not in it any more (a layer whose objects changed, a floor
    /// that started over or went for newer ones) is to be pictured again.
    /// Not the squares `pending`, whose pictures are still to be added.
    pub fn held(&mut self, cell: Cell, sky: &RegionSky, pending: impl Fn(Floor, Place) -> bool) {
        self.done.retain(|(floor, place), (_, done)| {
            if place.0 != cell || pending(*floor, *place) {
                return true;
            }
            let kept = sky
                .floor(*floor)
                .map_or(0, |f| f.layers[(place.1.1 * SQUARES + place.1.0) as usize]);
            for (p, d) in done.iter_mut().enumerate() {
                *d &= (kept >> (p * 4)) as u8 & WHOLE;
            }
            done.iter().any(|d| *d != 0)
        });
    }

    /// The layers of a square within the draw distance over all of it:
    /// those whose objects have all come.
    pub fn whole(&self, place: Place) -> u8 {
        self.in_range
            .get(&place)
            .map_or(0, |parts| parts.iter().fold(WHOLE, |m, p| m & p.0))
    }

    /// `layers` of a square whose objects changed since they were pictured:
    /// pictured again as soon as they are in range, as never pictured this
    /// session.
    pub fn changed(&mut self, floor: Floor, place: Place, layers: u8) {
        if let Some((_, done)) = self.done.get_mut(&(floor, place)) {
            for d in done {
                *d &= !layers;
            }
        }
        self.tries.remove(&(floor, place));
    }

    /// A picture came back: what it answers, and whether to take it
    /// whatever is still loading in it.
    pub fn back(&mut self, tag: u64) -> Option<(Ask, bool)> {
        let (ask, at) = self.asked.filter(|(ask, _)| ask.tag == tag)?;
        self.asked = None;
        let done = self.done.entry((ask.floor, ask.place)).or_insert((at, [0; 16]));
        done.0 = at;
        for (p, d) in done.1.iter_mut().enumerate() {
            if ask.parts & 1 << p != 0 {
                *d |= ask.layers;
            }
        }
        Some((ask, self.tries.get(&(ask.floor, ask.place)).is_some_and(|t| *t >= PATIENCE)))
    }
}

/// A square of a floor to picture with the next frame, and where its
/// pictures go.
pub type Taken = (Ask, std::sync::mpsc::Sender<Picture>);

/// What a square's addition answers: the request's round, what was asked,
/// the region's sky with it.
type Added = (u64, Ask, Option<RegionSky>);

/// The sky's pictures as `FarTerrain` runs them: what is kept of the
/// regions, the rounds of the camera's floor and what came of them.
pub struct Sky {
    store: Store<RegionSky>,
    rounds: SkyRounds,
    to_survey: Option<Ask>,
    pictures: (std::sync::mpsc::Sender<Picture>, std::sync::mpsc::Receiver<Picture>),
    /// The squares that came, each with whether to take it as it is and
    /// its pictures (None: nothing stands there, none were taken).
    came: Vec<(Ask, bool, Option<Picture>)>,
    /// The prints of the objects of each square taken, by its request, and
    /// when.
    taken: HashMap<u64, (Prints, Instant)>,
    added: (crossbeam_channel::Sender<Added>, crossbeam_channel::Receiver<Added>),
    /// The region whose addition is on the way, and whether it was
    /// forgotten meanwhile.
    adding: Option<(Cell, bool)>,
    /// Raised when everything starts over: what was on the way is dropped.
    epoch: u64,
    /// The floor the camera is on, and the squares' objects on it as
    /// `square_prints` last gave them, since when; the layers of each
    /// compared this visit; those changed, to be pictured again.
    floor: Floor,
    prints: HashMap<Place, (Prints, Instant)>,
    checked: HashMap<Place, u8>,
    changed: HashMap<(Floor, Place), u8>,
}

impl Sky {
    /// `dir`: the cache store, None keeps nothing on the disk (the demo).
    pub fn new(dir: Option<std::path::PathBuf>) -> Sky {
        Sky {
            store: Store::new(dir),
            rounds: SkyRounds::default(),
            to_survey: None,
            pictures: std::sync::mpsc::channel(),
            came: Vec::new(),
            taken: HashMap::new(),
            added: crossbeam_channel::unbounded(),
            adding: None,
            epoch: 0,
            floor: GROUND,
            prints: HashMap::new(),
            checked: HashMap::new(),
            changed: HashMap::new(),
        }
    }

    /// Another grid: nothing of this one is added to.
    pub fn start_over(&mut self) {
        self.rounds.reset();
        self.to_survey = None;
        self.came.clear();
        self.taken.clear();
        self.prints.clear();
        self.checked.clear();
        self.changed.clear();
        self.epoch += 1;
    }

    /// The floor's objects are not compared for now (`FarTerrain::prints_off`):
    /// every visit starts again.
    pub fn prints_off(&mut self) {
        self.prints.clear();
        self.checked.clear();
    }

    /// A region forgotten (Saved regions › Forget).
    pub fn forget(&mut self, cell: Cell) {
        self.store.forget(cell);
        self.rounds.forget(cell);
        self.came.retain(|(ask, ..)| ask.place.0 != cell);
        self.checked.retain(|(c, _), _| *c != cell);
        self.changed.retain(|(_, (c, _)), _| *c != cell);
        if self.to_survey.is_some_and(|ask| ask.place.0 == cell) {
            self.to_survey = None;
        }
        if let Some((c, gone)) = self.adding.as_mut()
            && *c == cell
        {
            *gone = true;
        }
    }

    /// The floor the camera is on.
    pub fn floor(&self) -> Floor {
        self.floor
    }

    /// What is kept of a region's sky: None while it is read, Some(None)
    /// when nothing is.
    pub fn of(&mut self, cell: Cell) -> Option<Option<Arc<RegionSky>>> {
        self.store.get(cell)
    }

    /// Once a frame: what came of the squares asked, and the next one of
    /// the camera's floor. The camera's place on the grid (m) and the sea's
    /// height there; `ground`: whether the ground's own rounds have a
    /// square to picture with this frame (one a frame).
    pub(super) fn update(
        &mut self,
        worker: &mut super::Worker,
        input: &super::Input,
        (global, water): ((f64, f64), f32),
        land: &HashMap<Cell, [u32; 2]>,
        ground: bool,
        now: Instant,
    ) {
        self.store.set_grid(input.grid.unwrap_or_default());
        self.store.update();
        let floor = of(input.eye.z, ground_top(water, input.ground));
        if floor != self.floor {
            // (the prints are a floor's: those of the new one are taken)
            self.floor = floor;
            self.prints.clear();
            self.checked.clear();
        }
        while let Ok(picture) = self.pictures.1.try_recv() {
            match self.rounds.back(picture.tag) {
                Some((ask, spent)) => self.came.push((ask, spent, Some(picture))),
                None => {
                    self.taken.remove(&picture.tag);
                }
            }
        }
        while let Ok((epoch, ask, sky)) = self.added.1.try_recv() {
            let gone = self.adding.take().is_some_and(|(_, gone)| gone) || epoch != self.epoch;
            if gone {
                continue;
            }
            match sky {
                Some(sky) => {
                    self.rounds.kept(ask.floor, ask.place);
                    let came = &self.came;
                    self.rounds.held(ask.place.0, &sky, |floor, place| {
                        came.iter().any(|(a, ..)| (a.floor, a.place) == (floor, place))
                    });
                    self.changed.remove(&(ask.floor, ask.place));
                    self.store.put(ask.place.0, sky);
                }
                None => self.rounds.put_off(&ask, now),
            }
        }
        // (one at a time: each adds to what the one before kept)
        if self.adding.is_none()
            && let Some(cell) = self.came.first().map(|(ask, ..)| ask.place.0)
            && let Some(old) = self.store.get(cell)
        {
            let (ask, spent, picture) = self.came.remove(0);
            let (tx, epoch, seen) = (self.added.0.clone(), self.epoch, super::unix_now());
            let print = self.taken.remove(&ask.tag).map_or([0; LAYERS], |(print, _)| print);
            let fresh = self.changed.get(&(ask.floor, ask.place)).copied().unwrap_or(0);
            // a floor's pictures older than `MAPS_AGAIN` start over
            let keep = old
                .as_ref()
                .and_then(|o| o.floor(ask.floor))
                .is_none_or(|f| seen.saturating_sub(f.seen) < MAPS_AGAIN.as_secs());
            if worker.run(move || {
                let square = match &picture {
                    Some(picture) => SkySquare::of(picture, ask.floor, ask.parts, ask.layers, spent),
                    None => Some(SkySquare::empty(ask.parts, ask.layers)),
                };
                let sky = square.and_then(|new| {
                    RegionSky::with(
                        old.as_deref(),
                        ask.floor,
                        ask.place.1,
                        seen,
                        &SkySquare { print, ..new },
                        keep,
                        fresh,
                    )
                });
                let _ = tx.send((epoch, ask, sky));
            }) {
                self.adding = Some((cell, false));
            } else {
                self.rounds.put_off(&ask, now);
            }
        }
        // (a request whose picture never came: its print goes, as the
        // ground's)
        self.taken.retain(|_, (_, at)| now.duration_since(*at) <= LOST * 2);
        // (for the maps alone: the far land draws nothing of the sky)
        if !input.survey || !input.maps || ground || floor == GROUND || !self.rounds.due(now) {
            return;
        }
        // what is kept of the regions around on this floor (read now, for
        // when their pictures come)
        let unix = super::unix_now();
        let cells: Vec<Cell> = land.keys().copied().collect();
        let kept: HashMap<Cell, Option<[u64; 16]>> = cells
            .into_iter()
            .map(|cell| {
                let mut layers = self.store.get(cell).map(|s| {
                    s.and_then(|s| s.floor(floor).map(|f| f.fresh_layers(unix, MAPS_AGAIN)))
                        .unwrap_or([0; 16])
                });
                // (the layers of a square whose objects changed: as if
                // never kept)
                for ((_, (c, (sx, sy))), gone) in self.changed.iter().filter(|((f, _), _)| *f == floor) {
                    if let Some(layers) = layers.as_mut().filter(|_| *c == cell) {
                        layers[(sy * SQUARES + sx) as usize] &= !(u64::from(*gone) * 0x1111_1111_1111_1111);
                    }
                }
                (cell, layers)
            })
            .collect();
        self.to_survey = self.rounds.next(&SkyAround {
            now,
            // (a photo job has the renderer, which draws no survey then:
            // the square asked for would never come)
            hold: input.survey_held,
            eye: global,
            eye_z: input.eye.z,
            floor,
            draw_distance: input.draw_distance,
            land,
            kept: &kept,
        });
    }

    /// The square of a floor to picture with this frame, once.
    pub fn take(&mut self) -> Option<Taken> {
        Some((self.to_survey.take()?, self.pictures.0.clone()))
    }

    /// Whether a square's picture still waits for its objects' shapes.
    pub fn waits(&self, ask: &Ask) -> bool {
        self.rounds.waits(ask.floor, ask.place)
    }

    /// The prints to keep with a square pictured now: those of the layers
    /// asked that are within the draw distance over all of it.
    fn known(&self, ask: &Ask, print: Prints) -> Prints {
        let whole = self.rounds.whole(ask.place) & ask.layers;
        std::array::from_fn(|k| if whole & 1 << k != 0 { print[k] } else { 0 })
    }

    /// The square asked is pictured with this frame: the prints of its
    /// objects as drawn go with its picture.
    pub fn taken(&mut self, ask: &Ask, print: Prints, now: Instant) {
        self.taken.insert(ask.tag, (self.known(ask, print), now));
    }

    /// Nothing stands in the square asked: kept as empty, no picture taken.
    pub fn empty(&mut self, tag: u64, print: Prints, now: Instant) {
        if let Some((ask, _)) = self.rounds.back(tag) {
            self.taken.insert(tag, (self.known(&ask, print), now));
            self.came.push((ask, true, None));
        }
    }

    /// The square asked could not be pictured now.
    pub fn not_ready(&mut self, tag: u64, now: Instant) {
        self.rounds.not_ready(tag, now);
    }

    /// Whether the squares in range need their objects' prints on the
    /// camera's floor now (`FarTerrain::prints_needed`'s rule).
    pub fn prints_needed(&self, places: &HashSet<Place>) -> bool {
        self.floor != GROUND
            && (places.len() != self.prints.len() || places.iter().any(|p| !self.prints.contains_key(p) || self.to_compare(*p) != 0))
    }

    /// The layers of a square of the camera's floor still to be compared
    /// this visit: those within the draw distance over all of it.
    fn to_compare(&self, place: Place) -> u8 {
        let checked = self.checked.get(&place).copied().unwrap_or(0);
        let changed = self.changed.get(&(self.floor, place)).copied().unwrap_or(0);
        self.rounds.whole(place) & !checked & !changed
    }

    /// The prints of the squares around on `floor`, the camera's when they
    /// were taken (`FarTerrain::square_prints`'s rule, a layer at a time:
    /// once a visit, each layer kept of a square whose objects stayed as
    /// they are for `CHANGED_STILL` is compared with the print saved with
    /// it, and pictured again if they differ).
    pub fn square_prints(&mut self, floor: Floor, prints: HashMap<Place, Prints>, now: Instant) {
        if floor != self.floor {
            return;
        }
        let old = std::mem::take(&mut self.prints);
        self.prints = prints
            .into_iter()
            .map(|(place, print)| {
                let since = old.get(&place).filter(|(was, _)| *was == print).map_or(now, |(_, since)| *since);
                (place, (print, since))
            })
            .collect();
        let prints = &self.prints;
        self.checked.retain(|place, _| prints.contains_key(place));
        let ready: Vec<(Place, Prints, u8)> = self
            .prints
            .iter()
            .filter(|(_, (_, since))| now.duration_since(*since) >= CHANGED_STILL)
            .map(|(place, (print, _))| (*place, *print, self.to_compare(*place)))
            .filter(|(.., layers)| *layers != 0)
            .collect();
        for (place, print, layers) in ready {
            if self.adding.is_some_and(|(cell, _)| cell == place.0) {
                continue;
            }
            let Some(kept) = self.store.get(place.0) else { continue };
            *self.checked.entry(place).or_default() |= layers;
            let at = (place.1.1 * SQUARES + place.1.0) as usize;
            let Some(kept) = kept.as_ref().and_then(|k| k.floor(floor)) else {
                continue;
            };
            // (a layer kept with no print was pictured with some of it out
            // of range: again, to have one)
            let any = |k: usize| kept.layers[at] & 0x1111_1111_1111_1111 << k != 0;
            let gone = (0..LAYERS)
                .filter(|k| layers & 1 << k != 0 && any(*k) && kept.prints[at][*k] != print[*k])
                .fold(0u8, |m, k| m | 1 << k);
            if gone != 0 {
                log::info!("map pictures: the objects of {place:?} on floor {floor} changed (layers {gone:#06b}), pictured again");
                *self.changed.entry((floor, place)).or_default() |= gone;
                self.rounds.changed(floor, place, gone);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_render::far_survey::Layer;

    #[test]
    fn the_floors_change_fifty_metres_under_each_five_hundred() {
        let top = ground_top(20.0, Some(25.0));
        assert_eq!(top, 475.0);
        assert_eq!((of(30.0, top), of(474.9, top)), (GROUND, GROUND));
        assert_eq!(
            (of(475.0, top), of(699.9, top), of(700.0, top)),
            (3, 3, 4),
            "from the ground's picture up to 700 m"
        );
        // (the floors counted from 200 m: those under 450 m are inside the
        // ground's picture, which ends no lower)
        assert_eq!((bottom(2), bottom(3)), (200.0, 450.0));
        for (k, z) in (1..=8).map(|k| (k, k as f32 * 500.0)) {
            let floor = of(z, top);
            assert_eq!(floor, of(z + 199.0, top), "a skybox at {z} m is on one floor");
            assert_eq!(z - bottom(floor), 50.0, "{k}: 50 m over its floor's bottom");
        }
        assert_eq!(last(), 41);
        assert_eq!((of(4096.0, top), bottom(17)), (17, 3950.0), "Second Life's highest object");
        assert_eq!((of(9000.0, top), of(9999.0, top)), (37, 41), "OpenSim's heights have their floors");
        assert!(bottom(last()) + TALL >= LIMIT, "the last floor reaches the limit");
        assert_eq!(
            (of(10_000.0, top), of(20_000.0, top)),
            (41, 41),
            "past the highest object, the last floor"
        );
        assert_eq!(of(f32::NAN, top), GROUND);
        // a mountain whose picture goes past 700 m: the ground's until there
        assert_eq!((of(720.0, 750.0), of(750.0, 750.0)), (GROUND, 4));
        assert_eq!(ground_top(20.0, None), 470.0, "over the sea where no land is known");
    }

    #[test]
    fn the_map_stays_on_its_floor_a_little_past_its_end() {
        let top = 475.0;
        assert_eq!(shown(479.0, top, None), 3);
        assert_eq!(shown(479.0, top, Some(GROUND)), GROUND, "8 m of margin going up");
        assert_eq!(shown(484.0, top, Some(GROUND)), 3);
        assert_eq!(shown(469.0, top, Some(3)), 3, "and going down");
        assert_eq!(shown(466.0, top, Some(3)), GROUND);
        assert_eq!((shown(705.0, top, Some(3)), shown(708.0, top, Some(3))), (3, 4));
        assert_eq!((shown(695.0, top, Some(4)), shown(691.0, top, Some(4))), (4, 3));
        assert_eq!(shown(1000.0, top, Some(3)), 5, "a teleport: the floor of the place");
        assert_eq!(shown(20_000.0, top, Some(last())), last(), "past the limit, the last floor stays");
    }

    #[test]
    fn an_object_counts_in_the_prints_of_the_layers_it_reaches_into() {
        // floor 4: 700 to 950 m, in layers of 62.5 m
        assert_eq!(layers_shown(Some(4), (710.0, 720.0), 475.0), 0b0001);
        assert_eq!(
            layers_shown(Some(4), (750.0, 830.0), 475.0),
            0b0111,
            "a tower through three of them"
        );
        assert_eq!(layers_shown(Some(4), (600.0, 690.0), 475.0), 0, "the floor under");
        assert_eq!(layers_shown(Some(4), (960.0, 990.0), 475.0), 0, "the floor over");
        // the lowest floor shown starts where the ground's picture ends
        assert_eq!(layers_shown(Some(3), (455.0, 470.0), 475.0), 0);
        assert_eq!(
            layers_shown(Some(3), (455.0, 480.0), 475.0),
            0b0001,
            "its layer from 450 to 512.5 m"
        );
        assert_eq!(
            (layers_shown(None, (455.0, 480.0), 475.0), layers_shown(None, (480.0, 490.0), 475.0)),
            (1, 0)
        );
    }

    #[test]
    fn the_layers_near_enough_of_the_camera_are_in_range() {
        // floor 4: 700 to 950 m, its layers' middles at 731, 794, 856, 919
        assert_eq!(bottom(4), 700.0);
        assert_eq!(in_range(760.0, 4, 50.0, 128.0), 0b0111);
        assert_eq!(in_range(760.0, 4, 120.0, 128.0), 0b0011, "farther on the map, fewer of them");
        assert_eq!(in_range(760.0, 4, 50.0, 512.0), WHOLE);
        assert_eq!(in_range(760.0, 4, 200.0, 128.0), 0);
    }

    /// A survey's pictures of a square: nothing but `things`, each a pixel
    /// (x, y from the north-west), its height and its colour, in the cuts
    /// that hold it.
    fn picture(floor: Floor, things: &[(usize, usize, f32, u8)]) -> Picture {
        let side = PIXELS as usize;
        let mut layers: Vec<Layer> = (0..=LAYERS)
            .map(|k| Layer {
                rgba: vec![0; side * side * 4],
                heights: vec![-1.0e9; side * side],
                veil: if k == 0 { Vec::new() } else { vec![0; side * side * 4] },
            })
            .collect();
        for &(x, y, z, c) in things {
            let p = y * side + x;
            for k in layer_of(z - bottom(floor))..LAYERS {
                let cut = &mut layers[k + 1];
                if z > cut.heights[p] {
                    cut.heights[p] = z;
                    cut.rgba[p * 4..p * 4 + 4].copy_from_slice(&[c, c, c, 255]);
                }
            }
        }
        Picture {
            tag: 0,
            water: 20.0,
            layers,
        }
    }

    #[test]
    fn a_square_shows_the_highest_thing_of_the_layers_asked() {
        // floor 3 (450 to 700 m): a floor at 500 m and a roof at 505 m in
        // its first layer, another roof over them at 690 m in its last
        let all = [(0, 0), (1, 0), (0, 1), (1, 1)];
        let mut things: Vec<(usize, usize, f32, u8)> = all.iter().map(|(x, y)| (*x, *y, 505.0, 200)).collect();
        things.extend(all.iter().map(|(x, y)| (*x, *y, 690.0, 90)));
        things.extend(all.iter().map(|(x, y)| (x + 2, *y, 500.0, 60)));
        let p = picture(3, &things);
        let low = SkySquare::of(&p, 3, super::super::survey::ALL, 0b0001, false).expect("square");
        assert_eq!((low.colors[0], low.tops[0]), (200, 56), "the roof, 55 m over the floor's bottom");
        assert_eq!((low.colors[3], low.tops[1]), (60, 51));
        assert_eq!((low.colors[6], low.tops[2]), (0, 0), "nothing there");
        let whole = SkySquare::of(&p, 3, super::super::survey::ALL, WHOLE, false).expect("square");
        assert_eq!((whole.colors[0], whole.tops[0]), (90, 241), "the roof over them hides them");
        assert_eq!(whole.colors[3], 60);
        assert!(SkySquare::of(&p, 3, 0, WHOLE, false).is_none());
        assert!(SkySquare::of(&p, 3, super::super::survey::ALL, 0, false).is_none());
    }

    #[test]
    fn glass_with_nothing_under_it_stays_in_the_layer_it_was_seen_in() {
        // floor 3: a glass deck seen in its second layer alone, and in its
        // last one
        let side = PIXELS as usize;
        let mut p = picture(3, &[]);
        for (k, x) in [(1, 0), (3, 2)] {
            for at in [x, x + 1, side + x, side + x + 1] {
                p.layers[k + 1].veil[at * 4..at * 4 + 4].copy_from_slice(&[10, 20, 30, 120]);
            }
        }
        let seen = SkySquare::of(&p, 3, super::super::survey::ALL, WHOLE, false).expect("square");
        assert_eq!(seen.colors[..3], [10, 20, 30]);
        assert_eq!(layer_kept(seen.tops[0]), 1);
        assert_eq!(layer_kept(seen.tops[1]), 3);
        // the first layer pictured again, empty: the glass over it stays
        let all = super::super::survey::ALL;
        let sky = RegionSky::with(None, 3, (0, 0), 1000, &seen, true, 0).expect("kept");
        let sky = RegionSky::with(Some(&sky), 3, (0, 0), 1100, &square(all, 0b0001, 0, 0, 0), true, 0).expect("kept");
        assert!(sky.floor(3).is_some_and(|f| f.top(0, 255 - 63).is_some()));
    }

    #[test]
    fn glass_seen_in_every_cut_over_it_is_kept_in_its_own_layer() {
        // floor 3: a glass deck in its first layer, which every cut shows
        // (a cut holds all that stands under it)
        let side = PIXELS as usize;
        let mut p = picture(3, &[]);
        for cut in &mut p.layers[1..] {
            for at in [0, 1, side, side + 1] {
                cut.veil[at * 4..at * 4 + 4].copy_from_slice(&[10, 20, 30, 120]);
            }
        }
        let all = super::super::survey::ALL;
        let seen = SkySquare::of(&p, 3, all, WHOLE, false).expect("square");
        assert_eq!(seen.colors[..3], [10, 20, 30]);
        assert_eq!(layer_kept(seen.tops[0]), 0, "not in the highest layer asked");
        // (asked for the last layer alone, it is not in it)
        let last = SkySquare::of(&p, 3, all, 0b1000, false).expect("square");
        assert_eq!(last.tops[0], 0);
        // its layer pictured again without it: it goes
        let sky = RegionSky::with(None, 3, (0, 0), 1000, &seen, true, 0).expect("kept");
        assert!(sky.floor(3).is_some_and(|f| f.top(0, 255 - 63).is_some()));
        let sky = RegionSky::with(Some(&sky), 3, (0, 0), 1100, &square(all, 0b0001, 0, 0, 0), true, 0).expect("kept");
        assert!(sky.floor(3).is_some_and(|f| f.top(0, 255 - 63).is_none()));
    }

    #[test]
    fn what_stands_just_over_a_layer_s_end_is_kept_in_its_own_layer() {
        // (a layer ends on a half metre: 62.5 m over the floor's bottom)
        assert_eq!((top_of(0.0), top_of(55.0), top_of(250.0)), (1, 56, 251));
        for (over, layer) in [(62.4, 0), (62.5, 1), (62.6, 1), (63.0, 1), (125.0, 2), (187.4, 2), (187.6, 3)] {
            assert_eq!(layer_kept(top_of(over)), layer, "{over} m");
            assert_eq!(layer_kept(top_of(over)), layer_of(over), "{over} m");
        }
        // floor 3: a roof 62.6 m over its bottom, in its second layer
        let all = super::super::survey::ALL;
        let things: Vec<(usize, usize, f32, u8)> = [(0, 0), (1, 0), (0, 1), (1, 1)].iter().map(|(x, y)| (*x, *y, 512.6, 200)).collect();
        let seen = SkySquare::of(&picture(3, &things), 3, all, WHOLE, false).expect("square");
        assert_eq!(layer_kept(seen.tops[0]), 1);
        // the first layer pictured again, empty: the roof over it stays
        let sky = RegionSky::with(None, 3, (0, 0), 1000, &seen, true, 0).expect("kept");
        let sky = RegionSky::with(Some(&sky), 3, (0, 0), 1100, &square(all, 0b0001, 0, 0, 0), true, 0).expect("kept");
        assert!(sky.floor(3).is_some_and(|f| f.top(0, 255 - 63).is_some()));
    }

    #[test]
    fn a_wide_object_s_print_goes_by_the_land_under_all_of_it() {
        // the ground's: under where its picture ends at the centre, it is in
        assert_eq!(print_bound(None, 460.0, 470.0, 570.0), Under::Centre);
        // over it there, but not over where it ends on the highest land
        assert_eq!(print_bound(None, 480.0, 470.0, 570.0), Under::Highest);
        // over that too: in no ground's picture
        assert_eq!(print_bound(None, 600.0, 470.0, 570.0), Under::Centre);
        // a floor's: where the ground's picture ends over its bottom at the
        // centre (floor 3 starts at 450 m), the land may be lower beside
        assert_eq!(print_bound(Some(3), 480.0, 570.0, 570.0), Under::Lowest);
        assert_eq!(print_bound(Some(3), 480.0, 450.0, 570.0), Under::Centre);
        assert_eq!(print_bound(Some(5), 1000.0, 570.0, 570.0), Under::Centre);
    }

    #[test]
    fn a_square_still_loading_is_not_kept_unless_the_patience_is_spent() {
        let side = PIXELS as usize;
        let mut p = picture(2, &(0..side).map(|x| (x, 0, 300.0, 100)).collect::<Vec<_>>());
        for cut in &mut p.layers[1..] {
            for x in 0..side {
                cut.rgba[x * 4 + 3] = 0;
            }
        }
        // (32 of the 1024 pixels of the north-west part: more than 3 %)
        assert!(SkySquare::of(&p, 2, 1 << 12, WHOLE, false).is_none());
        assert!(SkySquare::of(&p, 2, 1 << 12, WHOLE, true).is_some());
    }

    fn square(parts: u16, layers: u8, top: u8, color: u8, print: u64) -> SkySquare {
        let mut s = SkySquare::empty(parts, layers);
        s.tops.fill(top);
        s.colors.fill(color);
        s.print = std::array::from_fn(|k| if layers & 1 << k != 0 { print } else { 0 });
        s
    }

    #[test]
    fn the_layers_of_a_floor_add_up_and_come_back_from_their_file() {
        // the first layer of every part, a floor 50 m up; then the last one,
        // with a roof 240 m up over the south-west part only
        let low = square(super::super::survey::ALL, 0b0001, 51, 80, 7);
        let sky = RegionSky::with(None, 3, (1, 2), 1000, &low, true, 0).expect("kept");
        let floor = sky.floor(3).expect("floor");
        assert_eq!(
            (floor.parts[9], floor.layers[9]),
            (super::super::survey::ALL, 0x1111_1111_1111_1111)
        );
        assert_eq!(floor.top(64, 255 - 128), Some(50.0), "its south-west corner");
        assert_eq!(floor.top(63, 255 - 128), None, "nothing in the square beside it");
        let high = square(1, 0b1000, 241, 200, 7);
        let sky = RegionSky::with(Some(&sky), 3, (1, 2), 1100, &high, true, 0).expect("kept");
        let floor = sky.floor(3).expect("floor");
        assert_eq!(floor.layers[9], 0x1111_1111_1111_1119);
        assert_eq!(floor.top(64, 255 - 128), Some(240.0), "the roof over the floor");
        assert_eq!(floor.top(64 + 16, 255 - 128), Some(50.0), "the other parts as they were");
        // the first layer pictured again with nothing in it: the roof stays
        let gone = square(super::super::survey::ALL, 0b0001, 0, 0, 7);
        let sky = RegionSky::with(Some(&sky), 3, (1, 2), 1200, &gone, true, 0).expect("kept");
        let floor = sky.floor(3).expect("floor");
        assert_eq!(floor.top(64, 255 - 128), Some(240.0));
        assert_eq!(floor.top(64 + 16, 255 - 128), None, "what stood in that layer went");
        let data = sky.encode(5, 9);
        assert_eq!(RegionSky::decode(&data, 5, 9).as_ref(), Some(&sky));
        assert_eq!(sky_header(&data).map(|h| (h.0, h.2)), Some((5, 1200)));
        assert!(RegionSky::decode(&data, 6, 9).is_none(), "another grid's");
        assert!(RegionSky::decode(&data[..data.len() - 1], 5, 9).is_none(), "cut short");
    }

    #[test]
    fn a_layer_whose_objects_changed_starts_over_and_old_floors_go() {
        let all = super::super::survey::ALL;
        let first = square(all, WHOLE, 30, 80, 7);
        let sky = RegionSky::with(None, 2, (0, 0), 1000, &first, true, 0).expect("kept");
        // a layer pictured with no print (not all of it in range) changes
        // nothing of the others, and keeps the print it had
        let afar = square(1 << 5, 0b0010, 0, 0, 0);
        let sky = RegionSky::with(Some(&sky), 2, (0, 0), 1050, &afar, true, 0).expect("kept");
        let floor = sky.floor(2).expect("floor");
        assert_eq!((floor.parts[0], floor.layers[0], floor.prints[0]), (all, u64::MAX, [7; 4]));
        assert_eq!(floor.top(16, 255 - 16), Some(29.0));
        // another print of the first layer: of it, only the part just
        // pictured stays; the layers over it are as they were
        let other = square(1, 0b0001, 20, 50, 8);
        let sky = RegionSky::with(Some(&sky), 2, (0, 0), 1100, &other, true, 0).expect("kept");
        let floor = sky.floor(2).expect("floor");
        assert_eq!((floor.parts[0], floor.layers[0]), (all, 0xEEEE_EEEE_EEEE_EEEF));
        assert_eq!(floor.prints[0], [8, 7, 7, 7]);
        assert_eq!((floor.top(0, 255), floor.top(16, 255)), (Some(19.0), None));
        // a layer changed, as the comparison found it (`fresh`), goes with
        // those under it, which it may have hidden: the print of the one
        // changed is not known any more
        let sky = RegionSky::with(Some(&sky), 2, (0, 0), 1150, &square(2, 0b1000, 0, 0, 7), true, 0b0100).expect("kept");
        let floor = sky.floor(2).expect("floor");
        assert_eq!((floor.parts[0], floor.layers[0]), (all, 0x8888_8888_8888_8888));
        assert_eq!(floor.prints[0], [8, 7, 0, 7]);
        assert_eq!(floor.top(0, 255), Some(19.0), "what shows of the layers under it stays until then");
        // a floor too old starts over whole
        let sky = RegionSky::with(Some(&sky), 2, (1, 0), 9000, &first, false, 0).expect("kept");
        assert_eq!(sky.floor(2).map(|f| (f.parts[0], f.parts[1])), Some((0, super::super::survey::ALL)));
        // past eight floors, the one seen longest ago goes
        let mut sky = sky;
        for floor in 3..=10 {
            sky = RegionSky::with(Some(&sky), floor, (0, 0), 9000 + u64::from(floor), &first, true, 0).expect("kept");
        }
        assert_eq!(sky.floors.len(), KEPT_FLOORS);
        assert!(sky.floor(2).is_none() && sky.floor(10).is_some());
        // the one just pictured stays, whatever the clock says (put back)
        let sky = RegionSky::with(Some(&sky), 11, (0, 0), 10, &first, true, 0).expect("kept");
        assert_eq!(sky.floors.len(), KEPT_FLOORS);
        assert!(sky.floor(11).is_some() && sky.floor(3).is_none());
    }

    #[test]
    fn runs_of_heights_come_back_as_they_were() {
        let mut data = vec![0u8; 70_000];
        data[100..300].fill(51);
        data[69_999] = 3;
        let packed = pack(&data);
        assert!(packed.len() < 30);
        assert_eq!(unpack(&packed, data.len()), Some(data));
        assert_eq!(unpack(&packed, 10), None);
        assert_eq!(unpack(&[0, 0, 1], 0), None);
    }

    fn around<'a>(
        now: Instant,
        eye_z: f32,
        land: &'a HashMap<Cell, [u32; 2]>,
        kept: &'a HashMap<Cell, Option<[u64; 16]>>,
    ) -> SkyAround<'a> {
        SkyAround {
            now,
            hold: false,
            eye: (1000.0 * 256.0 + 32.0, 1000.0 * 256.0 + 32.0),
            eye_z,
            floor: of(eye_z, 475.0),
            draw_distance: 128.0,
            land,
            kept,
        }
    }

    #[test]
    fn each_layer_in_range_is_compared_with_its_own_print() {
        let (cell, place) = ((1000, 1000), ((1000, 1000), (0, 0)));
        let land = HashMap::from([(cell, [u32::MAX; 2])]);
        let kept = HashMap::from([(cell, Some([0u64; 16]))]);
        let mut sky = Sky::new(None);
        let t0 = Instant::now();
        // 760 m up on floor 4, 128 m of draw distance: its last layer is
        // out of range
        sky.floor = 4;
        sky.rounds.next(&around(t0, 760.0, &land, &kept));
        assert_eq!(sky.rounds.whole(place), 0b0111);
        let ask = Ask {
            tag: 1,
            floor: 4,
            place,
            parts: 1,
            layers: WHOLE,
        };
        assert_eq!(
            sky.known(&ask, [5; 4]),
            [5, 5, 5, 0],
            "no print for a layer whose objects may not all be there"
        );
        let was = square(super::super::survey::ALL, WHOLE, 30, 80, 7);
        let was = RegionSky::with(None, 4, (0, 0), super::super::unix_now(), &was, true, 0).expect("kept");
        sky.store.put(cell, was);
        let places = HashSet::from([place]);
        assert!(sky.prints_needed(&places));
        // the objects of its second layer changed; in the last one, some
        // have not come
        let now = HashMap::from([(place, [7, 8, 7, 9])]);
        sky.square_prints(4, now.clone(), t0);
        assert!(sky.changed.is_empty(), "not before they stayed as they are");
        sky.square_prints(4, now, t0 + CHANGED_STILL);
        assert_eq!(
            sky.changed.get(&(4, place)),
            Some(&0b0010),
            "the layer out of range is not compared"
        );
        assert!(!sky.prints_needed(&places), "compared once a visit");
        // the grid's name not sure for a while: its visit starts again
        sky.prints_off();
        assert!(sky.prints_needed(&places));
    }

    #[test]
    fn a_held_round_follows_the_camera_and_asks_nothing() {
        let land = HashMap::from([((1000, 1000), [u32::MAX; 2])]);
        let kept = HashMap::from([((1000, 1000), Some([0u64; 16]))]);
        let mut rounds = SkyRounds::default();
        let t0 = Instant::now();
        let held = |now: Instant| SkyAround {
            hold: true,
            ..around(now, 760.0, &land, &kept)
        };
        assert!(rounds.next(&held(t0)).is_none());
        let t1 = t0 + SETTLED.max(BETWEEN);
        assert!(rounds.next(&held(t1)).is_none(), "nothing asked while a photo job has the renderer");
        assert_eq!(rounds.whole(((1000, 1000), (0, 0))), 0b0111, "its range is followed all the same");
        let after = rounds.next(&around(t1 + BETWEEN, 760.0, &land, &kept));
        assert!(after.is_some(), "settled since it came in range, not since the job ended");
    }

    #[test]
    fn what_was_pictured_this_session_is_asked_again_once_too_old() {
        let land = HashMap::from([((1000, 1000), [u32::MAX; 2])]);
        // (nothing kept that counts: an addition still to come, then, a
        // week later, pictures too old)
        let kept = HashMap::from([((1000, 1000), Some([0u64; 16]))]);
        let mut rounds = SkyRounds::default();
        let t0 = Instant::now();
        assert!(rounds.next(&around(t0, 760.0, &land, &kept)).is_none(), "in range, not settled");
        let mut t = t0 + SETTLED.max(BETWEEN);
        let mut first = None;
        while let Some(ask) = rounds.next(&around(t, 760.0, &land, &kept)) {
            first.get_or_insert(ask);
            rounds.back(ask.tag);
            t += BETWEEN;
        }
        let first = first.expect("asked");
        t += BETWEEN;
        assert!(
            rounds.next(&around(t, 760.0, &land, &kept)).is_none(),
            "not twice while its pictures hold"
        );
        let again = rounds.next(&around(t + MAPS_AGAIN, 760.0, &land, &kept)).expect("asked again");
        assert_eq!((again.floor, again.layers), (first.floor, first.layers));
    }

    #[test]
    fn the_squares_of_the_camera_s_floor_are_pictured_once_settled() {
        let land = HashMap::from([((1000, 1000), [u32::MAX; 2])]);
        let mut kept = HashMap::from([((1000, 1000), Some([0u64; 16]))]);
        let mut rounds = SkyRounds::default();
        let t0 = Instant::now();
        assert!(
            rounds.next(&around(t0, 30.0, &land, &kept)).is_none(),
            "nothing on the ground's floor"
        );
        let t1 = t0 + BETWEEN;
        assert!(rounds.next(&around(t1, 760.0, &land, &kept)).is_none(), "in range, not settled");
        let t2 = t1 + SETTLED;
        let ask = rounds.next(&around(t2, 760.0, &land, &kept)).expect("asked");
        assert_eq!(
            (ask.floor, ask.place, ask.parts),
            (4, ((1000, 1000), (0, 0)), super::super::survey::ALL)
        );
        assert_eq!(ask.layers, 0b0111, "the layers within the draw distance");
        assert!(ask.tag & SKY_TAG != 0);
        assert!(!rounds.due(t2 + BETWEEN), "one at a time");
        assert_eq!(rounds.back(ask.tag), Some((ask, false)));
        // the squares beside it next, then nothing more from there
        let mut t = t2;
        let mut asked = vec![ask.place];
        loop {
            t += BETWEEN;
            let Some(ask) = rounds.next(&around(t, 760.0, &land, &kept)) else {
                break;
            };
            assert!(!asked.contains(&ask.place) || ask.layers != 0b0111, "not the same twice");
            asked.push(ask.place);
            rounds.back(ask.tag);
        }
        assert!(asked.len() > 1);
        // higher on the same floor: the last layer comes in range
        let t3 = t + BETWEEN;
        assert!(rounds.next(&around(t3, 900.0, &land, &kept)).is_none());
        let ask = rounds.next(&around(t3 + SETTLED, 900.0, &land, &kept)).expect("asked");
        assert_eq!(ask.place, ((1000, 1000), (0, 0)));
        assert!(ask.layers & 0b1000 != 0);
        rounds.back(ask.tag);
        // what is kept on the disk is not asked again
        let mut fresh = SkyRounds::default();
        kept.insert((1000, 1000), Some([u64::MAX; 16]));
        assert!(fresh.next(&around(t0, 760.0, &land, &kept)).is_none());
        assert!(fresh.next(&around(t0 + SETTLED + BETWEEN, 760.0, &land, &kept)).is_none());
        // nor while it is read
        kept.insert((1000, 1000), None);
        assert!(fresh.next(&around(t0 + SETTLED * 3, 760.0, &land, &kept)).is_none());
    }

    #[test]
    fn a_square_not_ready_is_put_off_and_one_changed_is_asked_again() {
        let land = HashMap::from([((1000, 1000), [u32::MAX; 2])]);
        let kept = HashMap::from([((1000, 1000), Some([0u64; 16]))]);
        let mut rounds = SkyRounds::default();
        let t0 = Instant::now();
        rounds.next(&around(t0, 760.0, &land, &kept));
        let t1 = t0 + SETTLED + BETWEEN;
        let ask = rounds.next(&around(t1, 760.0, &land, &kept)).expect("asked");
        assert!(rounds.waits(ask.floor, ask.place));
        rounds.not_ready(ask.tag, t1);
        let other = rounds
            .next(&around(t1 + BETWEEN, 760.0, &land, &kept))
            .expect("another square first");
        assert_ne!(other.place, ask.place);
        rounds.back(other.tag);
        rounds.kept(other.floor, other.place);
        let again = rounds
            .next(&around(t1 + SETTLED + BETWEEN * 2, 760.0, &land, &kept))
            .expect("asked again");
        assert_eq!(again.place, ask.place);
        rounds.back(again.tag);
        // its objects changed: as one never pictured this session
        let mut t = t1 + SETTLED + BETWEEN * 2;
        while let Some(ask) = {
            t += BETWEEN;
            rounds.next(&around(t, 760.0, &land, &kept))
        } {
            rounds.back(ask.tag);
        }
        rounds.changed(4, ask.place, WHOLE);
        let ask2 = rounds.next(&around(t + BETWEEN, 760.0, &land, &kept)).expect("asked");
        assert_eq!(ask2.place, ask.place);
        // what is kept lost a square pictured this session (its floor went
        // for newer ones, or started over): asked again, but one whose
        // picture is still to be added
        rounds.back(ask2.tag);
        assert!(rounds.next(&around(t + BETWEEN * 2, 760.0, &land, &kept)).is_none());
        rounds.held((1000, 1000), &RegionSky::default(), |_, place| place != ask.place);
        let ask3 = rounds.next(&around(t + BETWEEN * 3, 760.0, &land, &kept)).expect("asked");
        assert_eq!(ask3.place, ask.place);
        rounds.back(ask3.tag);
        rounds.held((1000, 1000), &RegionSky::default(), |_, _| false);
        let ask4 = rounds.next(&around(t + BETWEEN * 4, 760.0, &land, &kept)).expect("asked");
        assert_eq!(ask4.place, ask.place, "all of them again, the nearest first");
        rounds.forget((1000, 1000));
        assert!(rounds.due(t + BETWEEN * 5), "its request let go with it");
    }
}
