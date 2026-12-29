//! The maps' own pictures of the regions (Aurora's own, `MapSettings::
//! mini_surveyed`, off by default): what this viewer saw of a region from
//! above (`far_terrain::survey`), its objects with their textures, mesh
//! included, drawn over the map server's tile, which leaves most of them out.
//! Only the parts of 16 m surveyed show; the rest is clear, the server's
//! tile under it.
//!
//! What is built in the sky has pictures of its own, a floor at a time
//! (`far_terrain::sky`): the mini-map draws the floor it is on over the
//! ground's picture.
//!
//! The pictures are kept on this PC by the far terrain's store and never
//! leave it. Here they are only made into textures: decoded in the
//! background, dropped once no map has drawn them for a while.

use crate::far_terrain::sky::{Floor, RegionSky, SkyFloor, TALL};
use crate::far_terrain::survey::{COLORS, RegionSurvey, TOPS};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// `AURORA_MAP_SURVEYS` for this launch: 0 not set, 1 off, 2 on. While it
/// is set, the mini-map's switch changes it, not the saved setting, so a
/// test never leaves the option changed for the next viewers.
static FORCED: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(u8::MAX);

/// What `AURORA_MAP_SURVEYS` (1 or 0) says for this launch, as the switch
/// left it; None when it is not set.
pub fn forced() -> Option<bool> {
    use std::sync::atomic::Ordering;
    let mut v = FORCED.load(Ordering::Relaxed);
    if v == u8::MAX {
        v = match std::env::var("AURORA_MAP_SURVEYS").ok().as_deref().map(str::trim) {
            Some("1") => 2,
            Some("0") => 1,
            None => 0,
            Some(other) => {
                log::warn!("AURORA_MAP_SURVEYS={other}: 1 or 0, the mini-map's menu decides");
                0
            }
        };
        // a switch flipped meanwhile wins (Ok holds the old value, MAX)
        v = settle(&FORCED, v);
    }
    (v != 0).then_some(v == 2)
}

/// Stores the value read from the environment unless the switch set one
/// first, and returns the value that holds.
fn settle(slot: &std::sync::atomic::AtomicU8, read: u8) -> u8 {
    use std::sync::atomic::Ordering;
    match slot.compare_exchange(u8::MAX, read, Ordering::Relaxed, Ordering::Relaxed) {
        Ok(_) => read,
        Err(now) => now,
    }
}

/// The mini-map's switch while `AURORA_MAP_SURVEYS` is set.
pub fn set_forced(on: bool) {
    FORCED.store(if on { 2 } else { 1 }, std::sync::atomic::Ordering::Relaxed);
}

/// The setting for this launch: `AURORA_MAP_SURVEYS` over the saved option.
pub fn wanted(settings: &crate::settings::Settings) -> bool {
    forced().unwrap_or(settings.maps.mini_surveyed)
}

/// A texture no map drew for this long is dropped.
const UNUSED_DROP: Duration = Duration::from_secs(30);

/// How long the pictures stay while the grid's name is not sure
/// (`MapSurveys::grid_unsure`).
const GRID_WAIT: Duration = Duration::from_secs(10);

type Cell = (u32, u32);
type Decoded = (Cell, u64, Arc<RegionSurvey>, Option<egui::ColorImage>);
type SkyDecoded = ((Cell, Floor), u64, Arc<RegionSky>, Option<egui::ColorImage>);

/// A floor of a region's sky as it is drawn.
struct SkyShown {
    /// The sky the texture was made from: another one makes it again.
    from: Arc<RegionSky>,
    /// None when nothing shows on that floor.
    tex: Option<egui::TextureHandle>,
    used: Instant,
}

struct Shown {
    /// The survey the texture was made from: another one makes it again.
    from: Arc<RegionSurvey>,
    tex: Option<egui::TextureHandle>,
    used: Instant,
}

pub struct MapSurveys {
    on: bool,
    shown: HashMap<Cell, Shown>,
    /// Cells a map wanted this frame and had no picture of.
    wanted: HashSet<Cell>,
    /// Cells whose picture is being made, with the number of that request:
    /// a request let go (Forget, the pictures off) is not taken back when
    /// it ends, nor in place of the one made after it.
    decoding: HashMap<Cell, u64>,
    next: u64,
    /// The grid the pictures are of (`set_grid`).
    grid: String,
    /// Since when the grid's name is not sure (`grid_unsure`), None while it is.
    unsure: Option<Instant>,
    tx: crossbeam_channel::Sender<Decoded>,
    rx: crossbeam_channel::Receiver<Decoded>,
    /// The same of the floors of the sky a map draws.
    sky: HashMap<(Cell, Floor), SkyShown>,
    sky_wanted: HashSet<(Cell, Floor)>,
    sky_decoding: HashMap<(Cell, Floor), u64>,
    sky_made: (crossbeam_channel::Sender<SkyDecoded>, crossbeam_channel::Receiver<SkyDecoded>),
}

impl Default for MapSurveys {
    fn default() -> Self {
        let (tx, rx) = crossbeam_channel::unbounded();
        MapSurveys {
            on: false,
            shown: HashMap::new(),
            wanted: HashSet::new(),
            decoding: HashMap::new(),
            next: 0,
            grid: String::new(),
            unsure: None,
            tx,
            rx,
            sky: HashMap::new(),
            sky_wanted: HashSet::new(),
            sky_decoding: HashMap::new(),
            sky_made: crossbeam_channel::unbounded(),
        }
    }
}

impl MapSurveys {
    /// Whether the maps draw them. Off, everything is let go.
    pub fn set_on(&mut self, on: bool) {
        if self.on && !on {
            self.clear();
        }
        self.on = on;
    }

    pub fn on(&self) -> bool {
        self.on
    }

    /// The picture of a 256 m cell of the grid to draw over its tile, None
    /// while there is none (asked for: `take_wanted`).
    pub fn get(&mut self, cell: Cell) -> Option<egui::TextureId> {
        if !self.on {
            return None;
        }
        match self.shown.get_mut(&cell) {
            Some(shown) => {
                shown.used = Instant::now();
                shown.tex.as_ref().map(egui::TextureHandle::id)
            }
            None => {
                self.wanted.insert(cell);
                None
            }
        }
    }

    /// The picture of a floor of the sky over a 256 m cell of the grid,
    /// None while there is none or nothing shows there (asked for:
    /// `take_sky_wanted`).
    pub fn get_sky(&mut self, cell: Cell, floor: Floor) -> Option<egui::TextureId> {
        if !self.on {
            return None;
        }
        match self.sky.get_mut(&(cell, floor)) {
            Some(shown) => {
                shown.used = Instant::now();
                shown.tex.as_ref().map(egui::TextureHandle::id)
            }
            None => {
                self.sky_wanted.insert((cell, floor));
                None
            }
        }
    }

    /// The floors the maps asked for and those they show; the caller
    /// answers with `put_sky` once the regions' skies are read.
    pub fn take_sky_wanted(&mut self) -> Vec<(Cell, Floor)> {
        self.sky_wanted.drain().chain(self.sky.keys().copied()).collect()
    }

    /// Whether a picture of that floor of the sky shows over a 256 m cell
    /// of the grid (asks for nothing, unlike `get_sky`).
    pub fn has_sky(&self, cell: Cell, floor: Floor) -> bool {
        self.on && self.sky.get(&(cell, floor)).is_some_and(|shown| shown.tex.is_some())
    }

    /// A region's sky as it is now, for a floor a map draws: its picture is
    /// made again in the background if it is another one.
    pub fn put_sky(&mut self, at: (Cell, Floor), sky: Arc<RegionSky>) {
        if !self.on || self.sky_decoding.contains_key(&at) {
            return;
        }
        if self.sky.get(&at).is_some_and(|s| Arc::ptr_eq(&s.from, &sky)) {
            return;
        }
        self.next += 1;
        let request = self.next;
        self.sky_decoding.insert(at, request);
        let tx = self.sky_made.0.clone();
        rayon::spawn(move || {
            let image = sky.floor(at.1).filter(|f| f.any()).and_then(sky_picture);
            let _ = tx.send((at, request, sky, image));
        });
    }

    /// How much of a region its pictures cover, in percent, for the maps'
    /// tooltips: a region of `cells` 256 m cells from its south-west
    /// `corner` (an OpenSim region can span several), a cell with no picture
    /// counting for nothing (one the maps have not drawn yet too: its
    /// picture is not read for a tooltip). None while the pictures are off,
    /// no cell of it has one, or it is whole (a region pictured in full
    /// needs no line: human choice, 2026-12-12).
    pub fn pictured_over(&self, corner: Cell, cells: (u32, u32)) -> Option<u32> {
        if !self.on {
            return None;
        }
        let (w, h) = (cells.0.max(1), cells.1.max(1));
        let cell = |i: u32| (corner.0.saturating_add(i % w), corner.1.saturating_add(i / w));
        let parts = (0..w * h).map(|i| self.shown.get(&cell(i)).filter(|s| s.tex.is_some()).map(|s| &s.from.parts));
        percent_over(parts).filter(|p| *p < 100)
    }

    /// The cells the maps asked for and have no picture of; the caller
    /// answers with `put` once their surveys are read.
    pub fn take_wanted(&mut self) -> Vec<Cell> {
        self.wanted.drain().collect()
    }

    /// The cells shown, to see whether their surveys changed.
    pub fn shown_cells(&self) -> Vec<Cell> {
        self.shown.keys().copied().collect()
    }

    /// A cell's survey as it is now: its picture is made again in the
    /// background if it is another one.
    pub fn put(&mut self, cell: Cell, survey: Arc<RegionSurvey>) {
        if !self.on || self.decoding.contains_key(&cell) {
            return;
        }
        if self.shown.get(&cell).is_some_and(|s| Arc::ptr_eq(&s.from, &survey)) {
            return;
        }
        self.next += 1;
        let request = self.next;
        self.decoding.insert(cell, request);
        let tx = self.tx.clone();
        rayon::spawn(move || {
            let image = picture(&survey);
            let _ = tx.send((cell, request, survey, image));
        });
    }

    /// The grid we are on, as the far terrain names what it keeps: another
    /// one lets go of every picture, even when it shares its map server
    /// with the last (a Hypergrid destination that names none of its own).
    pub fn set_grid(&mut self, grid: &str) {
        self.unsure = None;
        if self.grid != grid {
            self.grid = grid.to_owned();
            self.clear();
        }
    }

    /// The grid's name is not sure yet (on OpenSim, a region that has not
    /// said which grid it is on, `far_terrain::maps_grid`): the pictures
    /// shown stay for `GRID_WAIT`, the time a region usually takes to say
    /// it, so that a crossing does not blink them; past it they are let go,
    /// as under a grid with no name, until the name is sure again. Those
    /// still being made are let go at once: they would be new pictures under
    /// a name that is not sure. The maps ask for them again once it is.
    pub fn grid_unsure(&mut self, now: Instant) {
        self.decoding.clear();
        let since = *self.unsure.get_or_insert(now);
        if now.saturating_duration_since(since) >= GRID_WAIT && !self.grid.is_empty() {
            self.grid.clear();
            self.clear();
        }
    }

    /// Everything shown or on the way let go: another grid (`set_grid`,
    /// `MapTiles::configure`), whose cells are not those of the pictures kept.
    pub fn clear(&mut self) {
        self.shown.clear();
        self.wanted.clear();
        self.decoding.clear();
        self.sky.clear();
        self.sky_wanted.clear();
        self.sky_decoding.clear();
    }

    /// A region of `grid` forgotten (Saved regions › Forget): its pictures
    /// go at once, and those being made are let go. Not while the pictures
    /// held are another grid's (on OpenSim, those of the last grid stay a
    /// moment while the window already lists the login grid's,
    /// `grid_unsure`): the same cell there is another region.
    pub fn forget(&mut self, grid: &str, cell: Cell) {
        if self.grid == grid {
            self.shown.remove(&cell);
            self.decoding.remove(&cell);
            self.sky.retain(|(c, _), _| *c != cell);
            self.sky_decoding.retain(|(c, _), _| *c != cell);
        }
    }

    /// The pictures made, and those no map drew lately dropped. Once a frame.
    pub fn update(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        while let Ok((cell, request, from, image)) = self.rx.try_recv() {
            if self.decoding.get(&cell) != Some(&request) || !self.on {
                continue;
            }
            self.decoding.remove(&cell);
            match &image {
                Some(_) => log::info!(
                    "map pictures: {cell:?} shown, {} squares of 16 whole, {} parts of 256",
                    from.squares.count_ones(),
                    from.parts.iter().map(|p| p.count_ones()).sum::<u32>()
                ),
                None => log::warn!("map pictures: the survey of {cell:?} could not be read"),
            }
            let tex = image.map(|image| {
                let name = format!("map-survey-{}-{}", cell.0, cell.1);
                match self.shown.remove(&cell).and_then(|s| s.tex) {
                    Some(mut tex) => {
                        tex.set(image, egui::TextureOptions::LINEAR);
                        tex
                    }
                    None => ctx.load_texture(name, image, egui::TextureOptions::LINEAR),
                }
            });
            self.shown.insert(cell, Shown { from, tex, used: now });
        }
        self.shown.retain(|_, s| now.duration_since(s.used) < UNUSED_DROP);
        while let Ok((at, request, from, image)) = self.sky_made.1.try_recv() {
            if self.sky_decoding.get(&at) != Some(&request) || !self.on {
                continue;
            }
            self.sky_decoding.remove(&at);
            if image.is_some() {
                log::info!("map pictures: {:?} shown on floor {}", at.0, at.1);
            }
            let tex = image.map(|image| {
                let name = format!("map-sky-{}-{}-{}", at.0.0, at.0.1, at.1);
                match self.sky.remove(&at).and_then(|s| s.tex) {
                    Some(mut tex) => {
                        tex.set(image, egui::TextureOptions::LINEAR);
                        tex
                    }
                    None => ctx.load_texture(name, image, egui::TextureOptions::LINEAR),
                }
            });
            self.sky.insert(at, SkyShown { from, tex, used: now });
        }
        self.sky.retain(|_, s| now.duration_since(s.used) < UNUSED_DROP);
    }
}

/// The parts pictured of a region's cells (None: a cell with no picture) as
/// a percentage of the whole region, rounded down; None when no cell has a
/// picture.
fn percent_over<'a>(cells: impl Iterator<Item = Option<&'a [u16; 16]>>) -> Option<u32> {
    let (mut count, mut ones, mut any) = (0u64, 0u64, false);
    for parts in cells {
        count += 1;
        if let Some(parts) = parts {
            any = true;
            ones += u64::from(parts.iter().map(|p| p.count_ones()).sum::<u32>());
        }
    }
    any.then(|| (ones * 100 / (count.max(1) * 256)) as u32)
}

/// A survey as a picture, north up: its colours where a square was
/// surveyed, clear elsewhere, shaded by the heights of what stands there so
/// that buildings stand out from the ground: lit from the north-west as maps
/// usually are (`relief`), each casting its shadow to the south-east
/// (`shadows`), and the higher a little brighter (`HIGHER`).
pub fn picture(survey: &RegionSurvey) -> Option<egui::ColorImage> {
    let rgb = survey.colors()?;
    let per_top = COLORS / TOPS;
    // (a place not surveyed, or out of the region, takes the height beside
    // it: no false edge or shadow where the picture stops)
    let height = |x: isize, y: isize, at: f32| {
        let inside = (0..TOPS as isize).contains(&x) && (0..TOPS as isize).contains(&y);
        if inside && survey.has(x as usize * per_top, y as usize * per_top) {
            survey.top(x as usize, y as usize)
        } else {
            at
        }
    };
    let shade = shadows(height);
    // (the shadow between texel centres, so its edge is not a staircase)
    let shadow_at = |x: usize, y: usize| {
        let fx = (x as f32 + 0.5) / per_top as f32 - 0.5;
        let fy = (y as f32 + 0.5) / per_top as f32 - 0.5;
        let (x0, y0) = (fx.floor(), fy.floor());
        let (ax, ay) = (fx - x0, fy - y0);
        let at = |dx: f32, dy: f32| {
            let (cx, cy) = ((x0 + dx).clamp(0.0, TOPS as f32 - 1.0), (y0 + dy).clamp(0.0, TOPS as f32 - 1.0));
            shade[cy as usize * TOPS + cx as usize]
        };
        let top = at(0.0, 1.0) * (1.0 - ax) + at(1.0, 1.0) * ax;
        let bottom = at(0.0, 0.0) * (1.0 - ax) + at(1.0, 0.0) * ax;
        bottom * (1.0 - ay) + top * ay
    };
    let mut pixels = Vec::with_capacity(COLORS * COLORS);
    for (i, px) in rgb.as_chunks::<3>().0.iter().enumerate() {
        // (row 0 is the north edge; `has` counts from the south)
        let (x, y) = (i % COLORS, COLORS - 1 - i / COLORS);
        if !survey.has(x, y) {
            pixels.push(egui::Color32::TRANSPARENT);
            continue;
        }
        let (tx, ty) = ((x / per_top) as isize, (y / per_top) as isize);
        let at = height(tx, ty, 0.0);
        let side = |dx: isize, dy: isize| height(tx + dx, ty + dy, at);
        let step = 2.0 * per_top as f32;
        let lit = relief((side(1, 0) - side(-1, 0)) / step, (side(0, 1) - side(0, -1)) / step);
        let higher = 1.0 + HIGHER * (at / HIGHEST).min(1.0);
        let k = lit * higher * (1.0 - SHADOW * shadow_at(x, y));
        let tone = |c: u8| (f32::from(c) * k).round().clamp(0.0, 255.0) as u8;
        pixels.push(egui::Color32::from_rgb(tone(px[0]), tone(px[1]), tone(px[2])));
    }
    Some(egui::ColorImage::new([COLORS, COLORS], pixels))
}

/// A floor of the sky as a picture, north up: its colours where something
/// stands, clear elsewhere (the ground's picture shows under it), the
/// higher a little brighter and each thing edged darker along its south and
/// east sides where it stands over what is beside it, as if lit from the
/// north-west like the ground's.
pub fn sky_picture(floor: &SkyFloor) -> Option<egui::ColorImage> {
    let rgb = floor.colors()?;
    let mut pixels = Vec::with_capacity(COLORS * COLORS);
    for (i, px) in rgb.as_chunks::<3>().0.iter().enumerate() {
        let (x, y) = (i % COLORS, i / COLORS);
        let Some(at) = floor.top(x, y) else {
            pixels.push(egui::Color32::TRANSPARENT);
            continue;
        };
        // (what stands to the north-west and is higher shades it)
        let over = if x > 0 && y > 0 {
            floor.top(x - 1, y - 1).map_or(0.0, |h| h - at)
        } else {
            0.0
        };
        let shaded = if over > SKY_STEP { 1.0 - SHADOW } else { 1.0 };
        let k = shaded * (1.0 - HIGHER + 2.0 * HIGHER * (at / TALL).min(1.0));
        let tone = |c: u8| (f32::from(c) * k).round().clamp(0.0, 255.0) as u8;
        pixels.push(egui::Color32::from_rgb(tone(px[0]), tone(px[1]), tone(px[2])));
    }
    Some(egui::ColorImage::new([COLORS, COLORS], pixels))
}

/// How much higher (m) what stands beside a place of the sky must be to
/// shade it.
const SKY_STEP: f32 = 2.0;

/// How much darker a place in a shadow is.
const SHADOW: f32 = 0.42;
/// How much brighter the top of something `HIGHEST` m high or more is than
/// the ground.
const HIGHER: f32 = 0.12;
const HIGHEST: f32 = 24.0;
/// How high the light stands: the tangent of its angle over the horizon
/// (about 40°, a shadow a little longer than what casts it).
const SUN: f32 = 0.84;

/// Which places of a region (`TOPS` texels, south up, row by row) lie in
/// the shadow of what stands north-west of them, from 0 (lit) to 1:
/// `height(x, y, at)` how high what stands at a texel is (m), `at` where it
/// is unknown.
fn shadows(height: impl Fn(isize, isize, f32) -> f32) -> Vec<f32> {
    // (a texel is `COLORS / TOPS` m; a diagonal step toward the light)
    let step = (COLORS / TOPS) as f32 * std::f32::consts::SQRT_2;
    let mut out = vec![0.0; TOPS * TOPS];
    let mut highest = 0.0f32;
    for y in 0..TOPS as isize {
        for x in 0..TOPS as isize {
            highest = highest.max(height(x, y, 0.0));
        }
    }
    for y in 0..TOPS as isize {
        for x in 0..TOPS as isize {
            let here = height(x, y, 0.0);
            let mut k = 1;
            loop {
                let ray = here + k as f32 * step * SUN;
                if ray >= highest {
                    break;
                }
                // (north-west: west is -x, north +y)
                let (nx, ny) = (x - k, y + k);
                if nx < 0 || ny >= TOPS as isize {
                    break;
                }
                if height(nx, ny, here) > ray {
                    out[y as usize * TOPS + x as usize] = 1.0;
                    break;
                }
                k += 1;
            }
        }
    }
    out
}

/// How much brighter (over 1) or darker a place is for the slope of what
/// stands there, lit from the north-west as maps usually are: `gx` and `gy`
/// how much higher it gets eastward and northward per metre. 1 on the flat.
fn relief(gx: f32, gy: f32) -> f32 {
    // (the light: west, north and up)
    const A: f32 = 0.5;
    const C: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let lit = (A * gx - A * gy + C) / (gx * gx + gy * gy + 1.0).sqrt();
    (lit / C).clamp(0.55, 1.35)
}

#[cfg(test)]
mod tests {
    #[test]
    fn what_faces_the_light_is_brighter_and_the_flat_is_unchanged() {
        use super::relief;
        assert_eq!(relief(0.0, 0.0), 1.0, "flat");
        // a wall falling to the west faces the light; one falling east not
        assert!(relief(1.0, 0.0) > 1.0);
        assert!(relief(-1.0, 0.0) < 1.0);
        // the same northward
        assert!(relief(0.0, -1.0) > 1.0);
        assert!(relief(0.0, 1.0) < 1.0);
        // never to black or white
        assert!((0.55..=1.35).contains(&relief(50.0, -50.0)) && (0.55..=1.35).contains(&relief(-50.0, 50.0)));
    }

    #[test]
    fn a_floor_of_the_sky_shows_what_stands_on_it_alone_shaded_by_height() {
        use crate::far_terrain::sky::{RegionSky, SkySquare, WHOLE};
        use crate::far_terrain::survey::ALL;
        // the north-west square: a deck 10 m over the floor's bottom, one
        // post 100 m over it
        let mut square = SkySquare::empty(ALL, WHOLE);
        square.colors.fill(100);
        square.tops.fill(11);
        square.tops[10 * 64 + 10] = 101;
        let sky = RegionSky::with(None, 5, (0, 3), 50, &square, true, 0).expect("sky");
        let picture = super::sky_picture(sky.floor(5).expect("floor")).expect("picture");
        let at = |x: usize, y: usize| picture.pixels[y * super::COLORS + x];
        assert_eq!(at(100, 100), egui::Color32::TRANSPARENT, "nothing there: the ground shows through");
        assert_eq!(at(30, 30).a(), 255);
        assert!(at(10, 10).r() > at(30, 30).r(), "what stands higher is brighter");
        assert!(at(11, 11).r() < at(30, 30).r(), "the post shades what is south-east of it");
        assert_eq!(at(9, 9), at(30, 30), "not what is north-west of it");
        assert!(!super::MapSurveys::default().has_sky((1000, 1000), 5), "none shown yet");
    }

    #[test]
    fn a_building_casts_its_shadow_to_the_south_east() {
        use super::{TOPS, shadows};
        // a block 10 m high, texels 60..64 both ways
        let block = |x: isize, y: isize| {
            if (60..64).contains(&x) && (60..64).contains(&y) {
                10.0
            } else {
                0.0
            }
        };
        let shade = shadows(|x, y, _| block(x, y));
        let at = |x: usize, y: usize| shade[y * TOPS + x];
        assert_eq!(at(65, 58), 1.0, "just south-east of it");
        assert_eq!(at(58, 65), 0.0, "north-west of it: lit");
        assert_eq!(at(61, 61), 0.0, "its own top");
        assert_eq!(at(80, 40), 0.0, "far away");
        // the flat casts nothing
        assert!(shadows(|_, _, _| 0.0).iter().all(|s| *s == 0.0));
    }

    #[test]
    fn the_part_pictured_is_a_percentage_of_the_region() {
        let one = |parts: &[u16; 16]| super::percent_over([Some(parts)].into_iter()).expect("a picture");
        assert_eq!(one(&[0; 16]), 0);
        assert_eq!(one(&[u16::MAX; 16]), 100);
        let mut most = [u16::MAX; 16];
        most[0] = !1;
        assert_eq!(one(&most), 99, "one part missing is not all of it");
        let mut half = [0; 16];
        half[..8].fill(u16::MAX);
        assert_eq!(one(&half), 50);
    }

    /// A region of several cells (OpenSim): its share pictured is that of
    /// the whole region, not of its south-west cell.
    #[test]
    fn a_large_regions_share_counts_all_its_cells() {
        let (whole, none) = ([u16::MAX; 16], [0u16; 16]);
        assert_eq!(super::percent_over([Some(&whole)].into_iter()), Some(100));
        // 512 m: the south-west cell whole, the three others without a picture
        assert_eq!(super::percent_over([Some(&whole), None, None, None].into_iter()), Some(25));
        assert_eq!(
            super::percent_over([Some(&whole), Some(&whole), Some(&none), None].into_iter()),
            Some(50)
        );
        assert_eq!(super::percent_over([Some(&whole); 4].into_iter()), Some(100));
        assert_eq!(super::percent_over([None, None].into_iter()), None, "no picture: no line");
        assert_eq!(super::percent_over(std::iter::empty()), None);
    }

    #[test]
    fn the_launch_switch_is_read_once_and_a_flip_meanwhile_wins() {
        use std::sync::atomic::AtomicU8;
        // (the first read used to return the old MAX: "off" with no
        // variable set, for that one call)
        let slot = AtomicU8::new(u8::MAX);
        assert_eq!(super::settle(&slot, 0), 0, "not set");
        let slot = AtomicU8::new(u8::MAX);
        assert_eq!(super::settle(&slot, 2), 2, "AURORA_MAP_SURVEYS=1");
        let slot = AtomicU8::new(1);
        assert_eq!(super::settle(&slot, 2), 1, "the switch turned it off first");
    }

    #[test]
    fn a_picture_let_go_is_not_taken_in_place_of_the_next_one() {
        use std::sync::Arc;
        let ctx = egui::Context::default();
        let mut maps = super::MapSurveys::default();
        maps.set_on(true);
        let cell = (1000, 1000);
        let (old, new) = (Arc::new(super::RegionSurvey::blank()), Arc::new(super::RegionSurvey::blank()));
        let image = || Some(egui::ColorImage::filled([4, 4], egui::Color32::BLACK)); // theme-guard: content — a test image
        // the picture of request 1 was let go (Forget), request 2 is the new one
        maps.decoding.insert(cell, 2);
        maps.tx.send((cell, 1, old, image())).expect("open channel");
        maps.update(&ctx);
        assert!(!maps.shown.contains_key(&cell), "the old picture is dropped");
        assert_eq!(maps.decoding.get(&cell), Some(&2), "the new one is still awaited");
        maps.tx.send((cell, 2, new.clone(), image())).expect("open channel");
        maps.update(&ctx);
        assert!(maps.shown.get(&cell).is_some_and(|s| Arc::ptr_eq(&s.from, &new)));
        assert!(maps.decoding.is_empty());
    }

    #[test]
    fn a_grid_of_another_name_lets_go_of_the_pictures_and_the_same_keeps_them() {
        let mut maps = super::MapSurveys::default();
        maps.set_grid("one");
        maps.decoding.insert((1000, 1000), 1);
        maps.set_grid("one");
        assert_eq!(maps.decoding.len(), 1);
        maps.set_grid("two");
        assert!(maps.decoding.is_empty());
    }

    #[test]
    fn a_forget_takes_the_picture_of_its_own_grid_only() {
        let mut maps = super::MapSurveys::default();
        maps.set_grid("one");
        maps.decoding.insert((1000, 1000), 1);
        maps.forget("two", (1000, 1000));
        assert_eq!(maps.decoding.len(), 1);
        maps.forget("one", (1000, 1001));
        assert_eq!(maps.decoding.len(), 1);
        maps.forget("one", (1000, 1000));
        assert!(maps.decoding.is_empty());
    }

    #[test]
    fn a_grid_name_that_stays_unsure_lets_go_of_the_pictures_after_a_while() {
        use std::sync::Arc;
        use std::time::{Duration, Instant};
        let shown = |at: Instant| super::Shown {
            from: Arc::new(super::RegionSurvey::blank()),
            tex: None,
            used: at,
        };
        let mut maps = super::MapSurveys::default();
        let start = Instant::now();
        maps.set_grid("one");
        maps.shown.insert((1000, 1000), shown(start));
        // a region crossing: the name comes back in time, the pictures stay
        maps.grid_unsure(start);
        maps.grid_unsure(start + super::GRID_WAIT - Duration::from_millis(1));
        assert_eq!(maps.shown.len(), 1);
        maps.set_grid("one");
        assert_eq!(maps.shown.len(), 1);
        // the wait starts over at each time the name stops being sure
        maps.grid_unsure(start + super::GRID_WAIT * 2);
        assert_eq!(maps.shown.len(), 1);
        // a region that never says its grid: the pictures go
        maps.grid_unsure(start + super::GRID_WAIT * 3);
        assert!(maps.shown.is_empty());
        // and the same name, once sure, reads them again
        maps.shown.insert((1000, 1000), shown(start));
        maps.set_grid("one");
        assert!(maps.shown.is_empty());
    }

    #[test]
    fn a_picture_still_being_made_is_not_shown_once_the_grid_name_is_unsure() {
        use std::sync::Arc;
        let ctx = egui::Context::default();
        let mut maps = super::MapSurveys::default();
        maps.set_on(true);
        maps.set_grid("one");
        let cell = (1000, 1000);
        maps.decoding.insert(cell, 1);
        maps.grid_unsure(std::time::Instant::now());
        let image = Some(egui::ColorImage::filled([4, 4], egui::Color32::BLACK)); // theme-guard: content — a test image
        maps.tx
            .send((cell, 1, Arc::new(super::RegionSurvey::blank()), image))
            .expect("open channel");
        maps.update(&ctx);
        assert!(maps.shown.is_empty(), "it came under a name that is not sure");
        // the name sure again: the maps ask for it as for any other
        maps.set_grid("one");
        assert!(maps.get(cell).is_none());
        assert_eq!(maps.take_wanted(), vec![cell]);
    }

    #[test]
    fn another_grid_lets_go_of_every_picture() {
        use std::sync::Arc;
        let ctx = egui::Context::default();
        let mut maps = super::MapSurveys::default();
        maps.set_on(true);
        let cell = (1000, 1000);
        let image = || Some(egui::ColorImage::filled([4, 4], egui::Color32::BLACK)); // theme-guard: content — a test image
        maps.decoding.insert(cell, 1);
        maps.tx
            .send((cell, 1, Arc::new(super::RegionSurvey::blank()), image()))
            .expect("open channel");
        maps.update(&ctx);
        assert!(maps.shown.contains_key(&cell));
        maps.decoding.insert(cell, 2);
        maps.tx
            .send((cell, 2, Arc::new(super::RegionSurvey::blank()), image()))
            .expect("open channel");
        maps.clear();
        maps.update(&ctx);
        assert!(
            maps.shown.is_empty() && maps.decoding.is_empty(),
            "nothing of the other grid is drawn"
        );
    }
}
