//! Far terrain in the offline demo
//! (`AURORA_DEMO_FAR_TERRAIN=<eye height m>[:<option>…]`): a made-up coast of
//! some thousands of regions around the demo's, with islands, hills and
//! mountains, the sea and the void between them. Its regions answer the
//! world map's requests; three quarters of them have been seen before (their
//! heights are known), the others only have their map. The pictures are
//! painted here as the map server does, the sea included.
//!
//! Options: `flat` or `<radius km>r` the planet's curvature (the Earth's by
//! default), `<degrees>d` where the camera looks (clockwise from north, 300
//! by default), `<degrees>p` how far down (2), `<m>w` the draw distance,
//! `<km>` the far terrain's distance (16), `slow` the pictures come a few a
//! second, `<km>o` the camera starts that far out that way, `<m/s>v` it
//! flies that way at that speed, `towns` what was
//! seen of the regions around from above (houses and towers), `cliff` one
//! huge light object on the region to the east, which has not come, `bay` the
//! demo's region stands in a bay, its shores some 700 m away. A sign hangs
//! 70 m over the plaza: the survey of the demo's region leaves it out
//! (`AURORA_DEMO_FAR_SURVEY=<file.png>` writes it).

use crate::far_terrain::objects::{Light, RegionObjects};
use crate::far_terrain::survey::{RegionSurvey, Square};
use crate::far_terrain::tiles::{Answer, Pixels, TileSource};
use crate::far_terrain::tree::Key;
use crate::far_terrain::{Cell, RegionHeights};
use aurora_render::far_terrain::PICTURE;
use glam::Vec3;
use rayon::prelude::*;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

/// The demo region's water height (demo.rs) and place.
const WATER: f32 = 20.0;
const HOME: (i64, i64) = (1000, 1000);
/// Regions made up around it, each way.
const AROUND: i64 = 68;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scenario {
    /// The camera's height above the water (m).
    pub height: f32,
    /// The planet's radius (km); None: flat.
    pub radius_km: Option<f32>,
    /// Where the camera looks: degrees clockwise from north, and down.
    pub heading: f32,
    pub pitch: f32,
    pub draw_distance: Option<f32>,
    pub distance_km: f32,
    pub slow: bool,
    /// Towns seen from above on the regions around.
    pub towns: bool,
    /// The light objects of the regions around (the same towns).
    pub objects: bool,
    /// One of them huge, on the region to the east (`cliff`).
    pub cliff: bool,
    /// The coast moved so that the demo's region stands in a bay.
    pub bay: bool,
    /// How fast the camera flies (m/s).
    pub speed: f32,
    /// How far out that way the camera starts (m).
    pub out: f32,
}

/// The scenario asked for, None outside demo mode or when unset.
pub fn scenario() -> Option<Scenario> {
    static S: OnceLock<Option<Scenario>> = OnceLock::new();
    *S.get_or_init(|| {
        std::env::var_os("AURORA_DEMO")?;
        parse(&std::env::var("AURORA_DEMO_FAR_TERRAIN").ok()?)
    })
}

fn parse(value: &str) -> Option<Scenario> {
    let number = |s: &str| s.trim().parse::<f32>().ok().filter(|v| v.is_finite());
    let mut parts = value.trim().split(':').map(str::trim);
    let mut s = Scenario {
        height: number(parts.next()?)?.clamp(1.0, 4000.0),
        radius_km: Some(crate::settings::PLANET_RADIUS_KM),
        heading: 300.0,
        pitch: 2.0,
        draw_distance: None,
        distance_km: *crate::settings::FAR_TERRAIN_KM.end(),
        slow: false,
        towns: false,
        objects: false,
        cliff: false,
        bay: false,
        speed: 0.0,
        out: 0.0,
    };
    for part in parts.filter(|p| !p.is_empty()) {
        match part {
            "flat" => s.radius_km = None,
            "slow" => s.slow = true,
            "towns" => s.towns = true,
            "objects" => s.objects = true,
            "cliff" => (s.objects, s.cliff) = (true, true),
            "bay" => s.bay = true,
            _ => {
                if let Some(v) = part.strip_suffix('r') {
                    let range = crate::settings::PLANET_RADIUS_KM_RANGE;
                    s.radius_km = Some(number(v)?.clamp(*range.start(), *range.end()));
                } else if let Some(v) = part.strip_suffix('d') {
                    s.heading = number(v)?;
                } else if let Some(v) = part.strip_suffix('p') {
                    s.pitch = number(v)?.clamp(-80.0, 80.0);
                } else if let Some(v) = part.strip_suffix('o') {
                    s.out = number(v)?.clamp(0.0, 40.0) * 1000.0;
                } else if let Some(v) = part.strip_suffix('v') {
                    s.speed = number(v)?.clamp(0.0, 500.0);
                } else if let Some(v) = part.strip_suffix('w') {
                    s.draw_distance = Some(number(v)?.clamp(32.0, 1024.0));
                } else {
                    let range = crate::settings::FAR_TERRAIN_KM;
                    s.distance_km = number(part)?.clamp(*range.start(), *range.end());
                }
            }
        }
    }
    Some(s)
}

/// The settings as the scenario wants them, in memory (`apply_test_overrides`).
pub fn apply(settings: &mut crate::settings::Settings) {
    let Some(s) = scenario() else {
        return;
    };
    settings.planet_curvature = s.radius_km.is_some();
    if let Some(r) = s.radius_km {
        settings.planet_radius_km = r;
    }
    if let Some(dd) = s.draw_distance {
        settings.draw_distance = dd;
        settings.draw_stepping = None;
    }
}

/// Where the demo camera stands and looks.
pub fn view() -> Option<(Vec3, Vec3)> {
    let s = scenario()?;
    static STARTED: OnceLock<Instant> = OnceLock::new();
    let flown = s.out + s.speed * STARTED.get_or_init(Instant::now).elapsed().as_secs_f32();
    let (sin, cos) = s.heading.to_radians().sin_cos();
    let eye = Vec3::new(40.0 + sin * flown, 128.0 + cos * flown, WATER + s.height);
    Some((eye, eye + Vec3::new(sin, cos, -s.pitch.to_radians().tan()) * 1000.0))
}

/// The regions a world map request of the scenario answers with.
pub fn sims(x: std::ops::RangeInclusive<u16>, y: std::ops::RangeInclusive<u16>) -> Vec<(u16, u16)> {
    if scenario().is_none() {
        return Vec::new();
    }
    y.flat_map(|y| x.clone().map(move |x| (x, y)))
        .filter(|&(x, y)| region((u32::from(x), u32::from(y))))
        .collect()
}

/// The heights of the regions seen before.
pub fn seen() -> Vec<(Cell, RegionHeights)> {
    let cells: Vec<(i64, i64)> = (-AROUND..=AROUND).flat_map(|y| (-AROUND..=AROUND).map(move |x| (x, y))).collect();
    cells
        .into_par_iter()
        .filter_map(|(dx, dy)| {
            let cell = ((HOME.0 + dx) as u32, (HOME.1 + dy) as u32);
            if !region(cell) || !visited(dx, dy) {
                return None;
            }
            let n = crate::far_terrain::SAMPLES as i64;
            let step = f64::from(crate::far_terrain::STEP);
            let heights: Vec<f32> = (0..n * n)
                .map(|k| {
                    let (x, y) = ((k % n) as f64 * step, (k / n) as f64 * step);
                    land((dx * 256) as f64 + x, (dy * 256) as f64 + y)
                })
                .collect();
            RegionHeights::new(&heights, WATER, 0).map(|h| (cell, h))
        })
        .collect()
}

/// What was seen of the regions around: a town of houses and towers, on the
/// land of those seen before.
pub fn surveys() -> Vec<(Cell, RegionSurvey)> {
    let cells: Vec<(i64, i64)> = (-9..=9).flat_map(|y| (-9..=9).map(move |x| (x, y))).collect();
    cells
        .into_par_iter()
        .filter(|&(dx, dy)| (dx, dy) != (0, 0) && visited(dx, dy))
        .filter_map(|(dx, dy)| {
            let cell = ((HOME.0 + dx) as u32, (HOME.1 + dy) as u32);
            if !region(cell) {
                return None;
            }
            let mut survey = None;
            for k in 0..16u32 {
                let (sx, sy) = (k % 4, k / 4);
                let corner = ((dx * 256 + i64::from(sx) * 64) as f64, (dy * 256 + i64::from(sy) * 64) as f64);
                survey = RegionSurvey::with(survey.as_ref(), (sx, sy), 0, &town(corner), true, false);
            }
            survey.map(|s| (cell, s))
        })
        .collect()
}

/// The house of a 16 m lot, if there is one: its middle and half its sides
/// (m), its ground and how high it is over it.
fn house(lot: (f64, f64)) -> Option<((f64, f64), (f64, f64), f32, f32)> {
    let chance = noise(lot.0 * 0.37 + 0.5, lot.1 * 0.37 + 0.5, 31);
    let middle = ((lot.0 + 0.5) * 16.0, (lot.1 + 0.5) * 16.0);
    let ground = land(middle.0, middle.1);
    if chance < 0.15 || !(WATER + 1.5..WATER + 50.0).contains(&ground) {
        return None;
    }
    let half = (
        3.0 + (noise(lot.0 + 0.5, lot.1 + 0.5, 32) + 1.0) * 2.4,
        3.0 + (noise(lot.0 + 0.5, lot.1 + 0.5, 33) + 1.0) * 2.4,
    );
    let high = noise(lot.0 + 0.5, lot.1 + 0.5, 34);
    let top = if high > 0.8 { 34.0 } else { 5.0 + (high + 1.0) * 3.0 };
    Some((middle, half, ground, top as f32))
}

/// A landscape in one piece, as large as a region: it stands 140 m east of
/// the plaza, and the sphere around it holds the plaza and our avatar.
fn cliff() -> Light {
    let (half, rock) = (Vec3::new(110.0, 110.0, 240.0), [96, 92, 88, 255]);
    Light::block(u64::MAX, Vec3::new(128.0, 128.0, WATER), half, rock, rock)
}

/// The light objects of the same towns: each house with its roof, and a
/// see-through tree beside it.
pub fn objects() -> Vec<(Cell, RegionObjects)> {
    let cells: Vec<(i64, i64)> = (-9..=9).flat_map(|y| (-9..=9).map(move |x| (x, y))).collect();
    cells
        .into_par_iter()
        .filter(|&(dx, dy)| (dx, dy) != (0, 0) && visited(dx, dy))
        .filter_map(|(dx, dy)| {
            let cell = ((HOME.0 + dx) as u32, (HOME.1 + dy) as u32);
            let mut all = Vec::new();
            for k in 0..256i64 {
                let lot = ((dx * 16 + k % 16) as f64, (dy * 16 + k / 16) as f64);
                let Some((middle, half, ground, top)) = house(lot) else { continue };
                let at = |x: f64, y: f64, z: f32| Vec3::new((x - (dx * 256) as f64) as f32, (y - (dy * 256) as f64) as f32, z);
                let red = (top * 7.0 % 60.0) as u8;
                let number = k as u64 * 3;
                let wall = [205, 196, 180, 255];
                let roof = [130 + red, 70 + red / 3, 62, 255];
                let sides = Vec3::new(half.0 as f32, half.1 as f32, top * 0.5 + 1.0);
                all.push(Light::block(
                    number,
                    at(middle.0, middle.1, ground + top * 0.5 - 1.0),
                    sides,
                    wall,
                    wall,
                ));
                let eaves = Vec3::new(sides.x + 0.6, sides.y + 0.6, 0.8);
                all.push(Light::block(
                    number + 1,
                    at(middle.0, middle.1, ground + top + 0.8),
                    eaves,
                    roof,
                    roof,
                ));
                let tree = at(middle.0 + half.0 + 2.0, middle.1 + half.1 + 1.0, ground + 4.0);
                let leaves = [58, 92, 44, 150];
                all.push(Light::block(number + 2, tree, Vec3::new(1.8, 1.8, 4.0), leaves, leaves));
            }
            if (dx, dy) == (1, 0) && scenario().is_some_and(|s| s.cliff) {
                all.push(cliff());
            }
            (region(cell) && !all.is_empty()).then(|| (cell, RegionObjects::of(0, all)))
        })
        .collect()
}

/// A square of the town: a house on some of its 16 m lots, now and then a tower.
fn town(corner: (f64, f64)) -> Square {
    let house = |x: f64, y: f64| {
        let (middle, half, _, top) = house(((x / 16.0).floor(), (y / 16.0).floor()))?;
        let inside = (x - middle.0).abs() < half.0 && (y - middle.1).abs() < half.1;
        inside.then_some(top)
    };
    let mut colors = Vec::with_capacity(64 * 64 * 3);
    for row in 0..64 {
        for column in 0..64 {
            let (x, y) = (corner.0 + f64::from(column) + 0.5, corner.1 + 63.5 - f64::from(row));
            let roof = house(x, y).map(|top| {
                let red = (f64::from(top) * 7.0 % 60.0) as u8;
                [120 + red, 70 + red / 3, 62]
            });
            colors.extend_from_slice(&roof.unwrap_or_else(|| painted(x, y, 1.0)));
        }
    }
    let mut tops = Vec::with_capacity(32 * 32);
    for row in 0..32 {
        for column in 0..32 {
            let (x, y) = (corner.0 + f64::from(column) * 2.0 + 1.0, corner.1 + f64::from(row) * 2.0 + 1.0);
            tops.push(house(x, y).map_or(0, |top| (top * 2.0) as u8));
        }
    }
    Square {
        colors,
        tops,
        parts: crate::far_terrain::survey::ALL,
        print: 0,
    }
}

/// `AURORA_DEMO_FAR_SURVEY=<file.png>`: what was seen of the demo's region,
/// written each time a square is added (to look at, and for the tests by eye).
pub fn dump(cell: Cell, survey: &RegionSurvey) {
    if std::env::var_os("AURORA_DEMO").is_none() || (i64::from(cell.0), i64::from(cell.1)) != HOME {
        return;
    }
    let Some(file) = std::env::var_os("AURORA_DEMO_FAR_SURVEY") else {
        return;
    };
    let Some(colors) = survey.colors() else { return };
    let side = crate::far_terrain::survey::COLORS as u32;
    if let Err(e) = image::save_buffer(&file, &colors, side, side, image::ExtendedColorType::Rgb8) {
        log::warn!("far survey: {e}");
    }
    let blocks = survey.blocks(|_, _| 0.0);
    log::info!(
        "far survey: {} squares, {} blocks, the highest {:.1} m",
        survey.squares.count_ones(),
        blocks.len(),
        blocks.iter().map(|b| b.top).fold(0.0, f32::max)
    );
}

/// One block of 5 x 5 regions in four has never been visited.
fn visited(dx: i64, dy: i64) -> bool {
    (dx.div_euclid(5) + dy.div_euclid(5) * 3).rem_euclid(4) != 2 || (dx.abs() < 2 && dy.abs() < 2)
}

/// Whether there is a region: where there is land, or sea near it.
fn region(cell: Cell) -> bool {
    let (dx, dy) = (i64::from(cell.0) - HOME.0, i64::from(cell.1) - HOME.1);
    if dx.abs() > AROUND || dy.abs() > AROUND {
        return false;
    }
    (0..9).any(|k| {
        let (x, y) = ((k % 3) as f64 * 128.0, (k / 3) as f64 * 128.0);
        land((dx * 256) as f64 + x, (dy * 256) as f64 + y) > 6.0
    })
}

/// Smooth noise (-1..1) with a feature every metre of `x`, `y`.
fn noise(x: f64, y: f64, seed: u64) -> f64 {
    let at = |ix: i64, iy: i64| {
        let mut h = (ix as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ (iy as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f) ^ seed;
        h = (h ^ (h >> 31)).wrapping_mul(0xff51_afd7_ed55_8ccd);
        h = (h ^ (h >> 33)).wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        ((h >> 33) as f64) / f64::from(1u32 << 31) * 2.0 - 1.0
    };
    let (ix, iy) = (x.floor(), y.floor());
    let (fx, fy) = (x - ix, y - iy);
    let s = |t: f64| t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
    let (sx, sy) = (s(fx), s(fy));
    let (ix, iy) = (ix as i64, iy as i64);
    let a = at(ix, iy) + (at(ix + 1, iy) - at(ix, iy)) * sx;
    let b = at(ix, iy + 1) + (at(ix + 1, iy + 1) - at(ix, iy + 1)) * sx;
    a + (b - a) * sy
}

/// The land's height at a place (m from the demo region's corner): the demo's
/// own around it, then the made-up coast.
fn land(x: f64, y: f64) -> f32 {
    land_from(x, y, if scenario().is_some_and(|s| s.bay) { BAY } else { (0.0, 0.0) })
}

/// Where the bay of `bay` lies (m from the demo's region).
const BAY: (f64, f64) = (-2300.0, 2100.0);

/// `land`, the coast around moved by `from`.
fn land_from(x: f64, y: f64, from: (f64, f64)) -> f32 {
    let demo = (x, y);
    let (x, y) = (x + from.0, y + from.1);
    let broad = noise(x / 5200.0, y / 5200.0, 11) * 46.0 + noise(x / 2100.0, y / 2100.0, 12) * 24.0;
    let hills = noise(x / 800.0, y / 800.0, 13) * 11.0 + noise(x / 260.0, y / 260.0, 14) * 4.0 + noise(x / 90.0, y / 90.0, 15) * 1.2;
    // ridges, where the land is already high
    let ridge = 1.0 - noise(x / 3300.0, y / 3300.0, 16).abs() * 2.2;
    let mountains = ridge.max(0.0).powi(2) * 190.0 * ((broad + 12.0) / 40.0).clamp(0.0, 1.0);
    let far = 12.0 + broad + hills + mountains;
    let (x, y) = demo;
    let (ox, oy) = ((x - 128.0).abs() - 128.0, (y - 128.0).abs() - 128.0);
    let away = ox.max(0.0).hypot(oy.max(0.0));
    let near = (-(away / 420.0).powi(2)).exp();
    let home = f64::from(super::height(x.clamp(-600.0, 900.0) as f32, y.clamp(-600.0, 900.0) as f32));
    (far + (home - far) * near) as f32
}

/// The colour the map server would paint: sea, sand, grass, forest, rock and
/// snow, with the relief's shade and some fields.
fn painted(x: f64, y: f64, step: f64) -> [u8; 3] {
    let h = land(x, y);
    if h < WATER {
        let deep = ((WATER - h) / 12.0).clamp(0.0, 1.0);
        let mix = |a: f32, b: f32| (a + (b - a) * deep) as u8;
        return [mix(62.0, 29.0), mix(108.0, 71.0), mix(140.0, 95.0)];
    }
    let slope = (land(x + step, y) - h) / step as f32;
    let shade = (1.0 - slope * 0.6).clamp(0.55, 1.25);
    let field = noise(x / 70.0, y / 70.0, 21) * 0.5 + noise(x / 24.0, y / 24.0, 22) * 0.5;
    let over = h - WATER;
    let base: [f32; 3] = if over < 2.5 {
        [172.0, 155.0, 116.0]
    } else if over > 120.0 + field as f32 * 20.0 {
        [214.0, 218.0, 222.0]
    } else if over > 75.0 + field as f32 * 22.0 {
        [112.0, 106.0, 98.0]
    } else if field > 0.12 {
        [52.0, 78.0, 40.0]
    } else {
        [88.0, 108.0, 58.0]
    };
    base.map(|c| (c * shade * (1.0 + field as f32 * 0.12)).clamp(0.0, 255.0) as u8)
}

/// The pictures, painted on the worker threads.
pub struct Painter {
    queue: Vec<Key>,
    slow: bool,
    last: Instant,
    tx: crossbeam_channel::Sender<Answer>,
    rx: crossbeam_channel::Receiver<Answer>,
}

impl Painter {
    pub fn new(slow: bool) -> Painter {
        let (tx, rx) = crossbeam_channel::unbounded();
        Painter {
            queue: Vec::new(),
            slow,
            last: Instant::now(),
            tx,
            rx,
        }
    }
}

impl TileSource for Painter {
    fn want(&mut self, key: Key, _rank: f32) {
        if !self.queue.contains(&key) {
            self.queue.push(key);
        }
    }

    fn poll(&mut self) -> Vec<Answer> {
        let now = match (self.slow, self.last.elapsed() > Duration::from_millis(150)) {
            (true, false) => 0,
            (true, true) => 1,
            (false, _) => self.queue.len(),
        };
        for key in self.queue.drain(..now.min(self.queue.len())) {
            self.last = Instant::now();
            let tx = self.tx.clone();
            rayon::spawn(move || {
                let _ = tx.send((key, picture(key)));
            });
        }
        self.rx.try_iter().collect()
    }

    fn forget(&mut self, gone: &dyn Fn(Key) -> bool) -> Vec<Key> {
        let gone: Vec<Key> = self.queue.iter().copied().filter(|k| gone(*k)).collect();
        self.queue.retain(|k| !gone.contains(k));
        gone
    }
}

fn picture(key: Key) -> Option<Arc<Pixels>> {
    let side = PICTURE as usize;
    let step = f64::from(key.size()) / side as f64;
    let corner = [
        ((i64::from(key.x) - HOME.0) * 256) as f64,
        ((i64::from(key.y) - HOME.1) * 256) as f64,
    ];
    let mut rgba = Vec::with_capacity(side * side * 4);
    for row in 0..side {
        for column in 0..side {
            let x = corner[0] + (column as f64 + 0.5) * step;
            let y = corner[1] + (side as f64 - row as f64 - 0.5) * step;
            let [r, g, b] = painted(x, y, step);
            rgba.extend_from_slice(&[r, g, b, 255]);
        }
    }
    Pixels::new(rgba).map(Arc::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heights_planets_and_looks_are_read() {
        let s = parse("300").expect("scenario");
        assert_eq!((s.height, s.radius_km, s.distance_km), (300.0, Some(6371.0), 16.0));
        let s = parse("50:flat:90d:5p:64w:4:slow").expect("scenario");
        assert_eq!(
            (s.radius_km, s.heading, s.pitch, s.draw_distance, s.distance_km, s.slow),
            (None, 90.0, 5.0, Some(64.0), 4.0, true)
        );
        let s = parse("30:flat:cliff").expect("scenario");
        assert!(s.objects && s.cliff, "the cliff is one of the light objects");
        assert_eq!(parse("10:2000r").and_then(|s| s.radius_km), Some(2000.0));
        assert_eq!(parse("10:50r").and_then(|s| s.radius_km), Some(1000.0));
        assert!(parse("30:bay").is_some_and(|s| s.bay));
        assert_eq!(parse("high"), None);
        assert_eq!(parse("10:near"), None);
    }

    #[test]
    fn the_coast_has_land_sea_mountains_and_regions_never_seen() {
        let (mut highest, mut sea, mut none, mut new) = (0.0f32, 0, 0, 0);
        for dy in (-AROUND..=AROUND).step_by(4) {
            for dx in (-AROUND..=AROUND).step_by(4) {
                let h = land((dx * 256) as f64, (dy * 256) as f64);
                highest = highest.max(h);
                sea += i32::from(h < WATER);
                let cell = ((HOME.0 + dx) as u32, (HOME.1 + dy) as u32);
                none += i32::from(!region(cell));
                new += i32::from(region(cell) && !visited(dx, dy));
            }
        }
        assert!(highest > 120.0, "{highest}");
        assert!(sea > 100 && none > 20 && new > 50, "{sea} {none} {new}");
    }

    /// `bay`: sea all round the demo's region, and shores within a
    /// kilometre of it.
    #[test]
    fn the_bay_has_its_shores_within_a_kilometre() {
        let round = |r: f64| {
            (0..72).filter(move |k| {
                let (sin, cos) = (f64::from(*k) * 5.0).to_radians().sin_cos();
                land_from(128.0 + sin * r, 128.0 + cos * r, BAY) < WATER
            })
        };
        let (near, far) = (round(500.0).count(), round(1000.0).count());
        assert!(near > 45 && far < 60, "{near} {far} of 72 are sea");
    }

    /// What the cliff is there for: the plaza is inside the sphere around
    /// it, and far from its rock.
    #[test]
    fn the_cliff_s_sphere_holds_the_plaza() {
        let (cliff, plaza) = (cliff(), Vec3::new(132.0 - 256.0, 126.0, 33.0));
        let centre = Vec3::from_array(cliff.center);
        assert!(plaza.distance(centre) < cliff.radius - 10.0);
        assert!(centre.x - 110.0 - plaza.x > 100.0);
    }

    #[test]
    fn the_demo_region_keeps_its_own_land() {
        for (x, y) in [(10.0, 10.0), (128.0, 200.0), (250.0, 5.0)] {
            assert!((land(x, y) - super::super::height(x as f32, y as f32)).abs() < 0.01);
        }
        assert!(visited(0, 0) && region((1000, 1000)));
    }
}
