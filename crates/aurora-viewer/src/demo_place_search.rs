// Ported from MCD Next (the offline demo of docs/MCD-PLACES-DESTINATIONS.md,
// MCDUnreal/Source/MCDNext/MCDDestinations.cpp: w_dest_* evidence steps),
// Copyright (C) 2026 novamcdowell (McDowells), contributed by the author under
// GPL-3.0-or-later.
// See NOTICE.md.

//! Demo of the one place search without a grid or a network:
//! `AURORA_DEMO_PLACE_SEARCH=bar|menu|typo|find|all|discover|theme|place|planet[-cold|-near|-map]|earth[-cold]|map[-cold]|quick` serves the
//! made-up Destination Guide of `AURORA_DEMO_DESTINATIONS` (its pictures
//! drawn here), puts the guide's regions on the world map (at made-up grid
//! squares, a few with people), gives the planet made-up continents, and
//! shows one part:
//!
//! - `bar`: the Aurora style's place menu, "lantern" typed in its field:
//!   the sections (recently visited, landmarks, regions, destinations with
//!   their picture) and "Search everything".
//! - `menu`: `bar` in Aurora's place menu for this run (the setting
//!   Preferences › Aurora › Place search is left as it is).
//! - `typo`: the same with "harbormor" (Harbourmoor, two letters wrong).
//! - `find`: the same with "moonfall", which no region known is named:
//!   the last row "Find regions named …" (the grid asked only on a click).
//! - `discover`: Destinations, widened, on "neonvale": the best match with
//!   its Teleport, the other sources, then the guide's cards.
//! - `place`: Destinations on "lantrn isle", the place previewed.
//! - `planet`: Destinations on the planet, with every place ("Planet (All)").
//! - `planet-near`, `planet-map`: the same zoomed in: the grid's map (made up
//!   here, `map_tile`) as it comes out on the globe, and flat.
//! - `earth`, `map`: a category (Nature & Beaches), then "Show on Earth" or
//!   "Legacy map" over its list: its places on the planet, or marked on the
//!   flat world map.
//! - `planet-cold`, `earth-cold`, `map-cold`: the same with three of the
//!   regions on the map as it starts: the others are looked up one after
//!   another (the demo grid answers each by name) and the places come in.
//! - `quick`: the quick place search (Ctrl+J), "amberhld" typed.
//! - `theme`: Search on Destinations, "ruhiger japanischer Garten" (a quiet
//!   Japanese garden) read by the dictionary of themes: Saiko Gardens.
//! - `all`: Search on "All" with "lantern": the places first.
//!
//! Nothing is asked while typing; Enter or "Find regions named …" ask the
//! demo grid, which has no such region (Enter then opens Destinations).

use rayon::prelude::*;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Bar,
    /// `bar` with Aurora's place menu (Preferences › Aurora › Place search:
    /// in the place menu) for this run.
    Menu,
    Typo,
    /// A name no region known has: "Find regions named …".
    Find,
    Discover,
    Place,
    Planet,
    /// The planet zoomed in, its map coming out on the globe.
    PlanetNear,
    /// The planet zoomed in to its flat map.
    PlanetMap,
    /// A category's places on the planet ("Show on Earth").
    Earth,
    /// A category's places on the flat world map ("Legacy map").
    Map,
    Quick,
    /// Search on Destinations with a sentence read by the themes.
    Theme,
    /// Search on "All": the places first, then the directories.
    All,
}

pub fn mode() -> Option<Mode> {
    setup().map(|(mode, _)| mode)
}

/// The mode, and whether it starts `-cold`.
fn setup() -> Option<(Mode, bool)> {
    static SETUP: OnceLock<Option<(Mode, bool)>> = OnceLock::new();
    *SETUP.get_or_init(|| parse(&std::env::var("AURORA_DEMO_PLACE_SEARCH").ok()?))
}

fn parse(value: &str) -> Option<(Mode, bool)> {
    Some(match value.trim() {
        "bar" | "1" => (Mode::Bar, false),
        "menu" => (Mode::Menu, false),
        "typo" => (Mode::Typo, false),
        "find" => (Mode::Find, false),
        "discover" => (Mode::Discover, false),
        "place" => (Mode::Place, false),
        "planet" => (Mode::Planet, false),
        "planet-cold" => (Mode::Planet, true),
        "planet-near" => (Mode::PlanetNear, false),
        "planet-map" => (Mode::PlanetMap, false),
        "earth" => (Mode::Earth, false),
        "earth-cold" => (Mode::Earth, true),
        "map" => (Mode::Map, false),
        "map-cold" => (Mode::Map, true),
        "quick" => (Mode::Quick, false),
        "theme" => (Mode::Theme, false),
        "all" => (Mode::All, false),
        _ => return None,
    })
}

/// What a mode types, and where.
pub fn typed(mode: Mode) -> &'static str {
    match mode {
        Mode::Bar | Mode::Menu => "lantern",
        Mode::Typo => "harbormor",
        Mode::Find => "moonfall",
        Mode::Discover => "neonvale",
        Mode::Place => "lantrn isle",
        Mode::Planet | Mode::PlanetNear | Mode::PlanetMap | Mode::Earth | Mode::Map => "",
        Mode::Quick => "amberhld",
        Mode::Theme => "ruhiger japanischer Garten",
        Mode::All => "lantern",
    }
}

/// The place menu opens at frame 300 (`ui/bars/islands.rs` demo_open); the
/// text is typed a little after.
pub const BAR_FRAME: u64 = 320;

/// The place menu opens by itself in these modes.
pub fn opens_place_menu() -> bool {
    matches!(mode(), Some(Mode::Bar | Mode::Menu | Mode::Typo | Mode::Find))
}

/// The text the place menu's field takes this frame, in `bar` and `typo`.
pub fn typed_in_bar(ctx: &egui::Context) -> Option<String> {
    let m = mode().filter(|_| opens_place_menu())?;
    (ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT) == BAR_FRAME).then(|| typed(m).to_owned())
}

/// The guide's regions on the made-up grid: (name, square, SIM_ACCESS_*,
/// people), spread over the globe's continents.
pub fn regions() -> &'static [(&'static str, (u32, u32), u8, i32)] {
    &[
        ("Harbourmoor", (1000, 1004), 13, 12),
        ("Neonvale", (1006, 998), 21, 21),
        ("Lantern Isle", (1240, 1150), 13, 8),
        ("Amberhold", (700, 1300), 21, 5),
        ("Pixelreach", (1010, 1012), 13, 4),
        ("Saikomori", (1560, 1180), 13, 6),
        ("Lowerbrook", (760, 820), 21, 0),
        ("Velvetmere", (1380, 760), 42, 3),
        ("Surfcrest", (1250, 1170), 13, 2),
        ("Wavelight", (420, 1050), 13, 0),
        ("Farlight Point", (1800, 1500), 13, 1),
        ("Foundersfield", (995, 990), 13, 0),
    ]
}

/// The regions the map has as the demo starts: all of them, or the first
/// three of a `-cold` mode.
pub fn known_at_start() -> &'static [(&'static str, (u32, u32), u8, i32)] {
    let cold = setup().is_some_and(|(_, cold)| cold);
    if cold { &regions()[..3] } else { regions() }
}

/// Made-up continents for the planet: (centre, radii in squares).
const CONTINENTS: [((f64, f64), (f64, f64)); 8] = [
    ((1000.0, 1000.0), (150.0, 110.0)),
    ((1250.0, 1160.0), (70.0, 50.0)),
    ((720.0, 1290.0), (110.0, 70.0)),
    ((1560.0, 1190.0), (90.0, 120.0)),
    ((760.0, 820.0), (80.0, 60.0)),
    ((1380.0, 760.0), (60.0, 90.0)),
    ((420.0, 1050.0), (50.0, 80.0)),
    ((1800.0, 1500.0), (60.0, 50.0)),
];

/// The planet's land cells (CELL × CELL squares each) of the continents,
/// with ragged coasts.
pub fn land_cells() -> Vec<(u32, u32)> {
    use crate::place_search::planet::{CELL, CELLS};
    let mut out = Vec::new();
    for cy in 0..CELLS {
        for cx in 0..CELLS {
            let (gx, gy) = ((cx * CELL) as f64 + 4.0, (cy * CELL) as f64 + 4.0);
            let land = CONTINENTS.iter().any(|&((x, y), (rx, ry))| {
                let (dx, dy) = ((gx - x) / rx, (gy - y) / ry);
                let coast = 1.0 + 0.18 * ((gx * 0.05).sin() + (gy * 0.07).cos());
                dx * dx + dy * dy < coast
            });
            if land {
                out.push((cx, cy));
            }
        }
    }
    out
}

/// A made-up tile of the world map (its level, and its south-west corner in
/// regions): the planet's continents from above, with beaches, meadows and
/// woods, then roads and roofs once they are large enough to show. Its rows
/// are drawn on every core: one after another a tile takes a whole frame.
pub fn map_tile(level: u32, x: u32, y: u32) -> egui::ColorImage {
    const PX: usize = 256;
    let span = (1u32 << (level - 1)) as f64;
    let pixel = span / PX as f64;
    let row = |row: usize| {
        // the top row is the north edge
        let gy = y as f64 + span - (row as f64 + 0.5) * pixel;
        (0..PX).flat_map(move |column| {
            let gx = x as f64 + (column as f64 + 0.5) * pixel;
            ground(gx, gy, pixel).map(|c| c as u8)
        })
    };
    let rgb: Vec<u8> = (0..PX).into_par_iter().flat_map_iter(row).collect();
    egui::ColorImage::from_rgb([PX, PX], &rgb)
}

/// The colour of the made-up map at a grid position, `pixel` regions wide.
fn ground(gx: f64, gy: f64, pixel: f64) -> [f64; 3] {
    // the world map's sea (`worldmap::OCEAN`)
    const SEA: [f64; 3] = [29.0, 71.0, 95.0];
    const SHALLOWS: [f64; 3] = [58.0, 118.0, 134.0];
    const SAND: [f64; 3] = [206.0, 192.0, 152.0];
    const MEADOW: [f64; 3] = [118.0, 146.0, 88.0];
    const WOOD: [f64; 3] = [66.0, 100.0, 60.0];
    const ROAD: [f64; 3] = [168.0, 162.0, 152.0];
    const ROOFS: [[f64; 3]; 3] = [[158.0, 92.0, 74.0], [196.0, 196.0, 200.0], [108.0, 104.0, 112.0]];
    let mix = |a: [f64; 3], b: [f64; 3], t: f64| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0));
    // how far inland, 0 at the coasts of `land_cells`, ragged up close
    let shape = 1.0 + 0.18 * ((gx * 0.05).sin() + (gy * 0.07).cos());
    let inland = CONTINENTS
        .iter()
        .map(|&((x, y), (rx, ry))| shape - ((gx - x) / rx).powi(2) - ((gy - y) / ry).powi(2))
        .fold(f64::MIN, f64::max)
        + 0.16 * (noise(gx * 0.12, gy * 0.12) - 0.5)
        + 0.05 * (noise(gx * 0.9, gy * 0.9) - 0.5);
    if inland < 0.0 {
        return mix(SHALLOWS, SEA, -inland * 9.0);
    }
    if inland < 0.02 {
        return SAND;
    }
    // a road along every other region, roofs in the lots between
    let to_road = |v: f64| ((v * 0.5).fract() - 0.5).abs() * 2.0;
    if pixel < 0.07 && to_road(gx).min(to_road(gy)) < 0.05 {
        return ROAD;
    }
    let lot = |v: f64| (v * 4.0).floor();
    let built = hash(lot(gx), lot(gy) + 700.0);
    let inside = |v: f64| ((v * 4.0).fract() - 0.5).abs() < 0.18 + 0.12 * built;
    if pixel < 0.035 && built < 0.45 && inside(gx) && inside(gy) {
        return ROOFS[(built * 40.0) as usize % ROOFS.len()];
    }
    let woods = noise(gx * 0.3 + 90.0, gy * 0.3) * 0.7 + noise(gx * 2.1, gy * 2.1 + 40.0) * 0.3;
    mix(MEADOW, WOOD, (woods - 0.4) * 4.0)
}

/// A number in 0..1 for a pair of whole numbers, always the same.
fn hash(x: f64, y: f64) -> f64 {
    ((x * 127.1 + y * 311.7).sin() * 43_758.545_3).rem_euclid(1.0)
}

/// Smooth noise in 0..1.
fn noise(x: f64, y: f64) -> f64 {
    let (i, j) = (x.floor(), y.floor());
    let ease = |t: f64| t * t * (3.0 - 2.0 * t);
    let (u, v) = (ease(x - i), ease(y - j));
    let mix = |a: f64, b: f64, t: f64| a + (b - a) * t;
    let south = mix(hash(i, j), hash(i + 1.0, j), u);
    let north = mix(hash(i, j + 1.0), hash(i + 1.0, j + 1.0), u);
    mix(south, north, v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modes_parse_and_type_their_text() {
        assert_eq!(parse("bar"), Some((Mode::Bar, false)));
        assert_eq!(parse(" planet "), Some((Mode::Planet, false)));
        assert_eq!(parse("map-cold"), Some((Mode::Map, true)));
        assert_eq!(parse("planet-map"), Some((Mode::PlanetMap, false)));
        assert_eq!(parse("bar-cold"), None);
        assert_eq!(parse("nope"), None);
        assert_eq!(typed(Mode::Typo), "harbormor");
    }

    #[test]
    fn every_guide_region_is_on_the_land() {
        let land: std::collections::HashSet<(u32, u32)> = land_cells().into_iter().collect();
        let cell = crate::place_search::planet::CELL;
        for (name, (gx, gy), _, _) in regions() {
            assert!(land.contains(&(gx / cell, gy / cell)), "{name}");
        }
    }

    /// The made-up map and the planet's made-up land are the same continents,
    /// and its tiles join: north up, whatever their level.
    #[test]
    fn the_made_up_map_has_the_planets_land() {
        let land = |rgb: [f64; 3]| rgb[1] > rgb[2];
        for (name, (gx, gy), _, _) in regions() {
            assert!(land(ground(*gx as f64 + 0.3, *gy as f64 + 0.3, 1.0)), "{name}");
        }
        assert!(!land(ground(100.5, 100.5, 1.0)));
        // the same row of the grid, across a coast, on tiles of two levels
        let (coarse, fine) = (map_tile(8, 896, 1024), map_tile(7, 896, 1088));
        let is_land = |c: egui::Color32| c.g() > c.b();
        let (rows_land, same) = (0..128).fold((0, 0), |(l, s), x| {
            let (a, b) = (is_land(coarse[(x, 104)]), is_land(fine[(x * 2, 208)]));
            (l + usize::from(a), s + usize::from(a == b))
        });
        assert!((30..98).contains(&rows_land), "land and sea: {rows_land}");
        assert!(same > 118, "the tiles of two levels show the same land: {same}");
    }

    #[test]
    fn the_typed_texts_find_their_place() {
        use crate::place_search::fuzzy::{Query, Text, match_text};
        assert!(match_text(&Query::new(typed(Mode::Typo)), &Text::new("Harbourmoor")).full);
        assert!(match_text(&Query::new(typed(Mode::Quick)), &Text::new("Amberhold")).full);
        assert!(match_text(&Query::new(typed(Mode::Place)), &Text::new("Lantern Isle")).full);
    }
}
