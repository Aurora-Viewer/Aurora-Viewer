// Ported from MCD Next (MCDUnreal/Source/MCDNext/MCDPlanet.cpp,
// MCDUnreal/Source/MCDNext/MCDDestinations.cpp: PagePlanet; the user's own
// logic, no Unreal Engine code),
// Copyright (C) 2026 novamcdowell (McDowells), contributed by the author under
// GPL-3.0-or-later.
// See NOTICE.md.

//! Discover's planet: the grid as a globe (`place_search::planet`), its land
//! from the world map's level-8 tiles and the regions the map knows, the
//! Destination Guide's places glowing by their people (events in their own
//! colour), the regions' live crowds, and where the agent is. A drag turns
//! it, the wheel zooms, a click picks a place and turns the globe to it;
//! beside it the picked place (Teleport, Details) and the busiest places.
//!
//! The network follows the viewer's own ways. The places drawn are those
//! whose region is known: the world map's regions, from its own browsing,
//! the place search's lookups and teleports, and the guide's found earlier.
//! The others come in one after another while the planet is drawn
//! (`lookup.rs`). A place picked in the side list whose region is not known
//! yet is looked up at once by name (MapNameRequest, as the world map's
//! trackURL does for a place shown on it), then the globe turns to it. The
//! land comes from the world map's level-8 tiles, through its tile cache,
//! only while the planet is drawn, and is kept per grid in the cache folder
//! for the next start.

use super::lookup::Squares;
use super::{Category, Place, guide, teleport};
use crate::place_search::planet::{self, CELL, Heat, Land, MAP_H, MAP_W, Spread, TILE_LEVEL, TILE_SPAN, TILES, View};
use crate::theme::Palette;
use crate::ui::{place_card, widgets};
use egui::{Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

/// The planet is let go this long after it was last drawn.
const IDLE: Duration = Duration::from_secs(3);
/// Tiles looked at, and decoded, per frame.
const TILES_PER_FRAME: usize = 24;
const DECODES_PER_FRAME: usize = 2;
/// The shader's map is made again at most this often: the places come in
/// several a second while their regions are looked up.
const MAP_EVERY: Duration = Duration::from_secs(1);
const BUSIEST: usize = 8;

/// The category of the guide that holds its events.
const EVENTS: &str = "events";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TileState {
    New,
    Asked,
    Done,
}

/// What the planet does for the window.
pub enum PlanetAction {
    /// Show the place in the guide's view.
    Details(String),
}

pub struct PlanetUi {
    pub view: View,
    land: Land,
    land_read: bool,
    land_saved: usize,
    tiles: Vec<TileState>,
    tiles_done: usize,
    cursor: usize,
    /// The regions known (lower case): grid square and people (none for a
    /// region whose rating the account may not see, or found earlier).
    regions: HashMap<String, (u32, u32, Option<u32>)>,
    /// The map's `regions_stamp` and the squares' revision they were taken
    /// at.
    regions_seen: Option<((u64, usize, usize), usize)>,
    /// The region of a place picked in the side list, to look up once.
    lookup: Option<String>,
    /// The grid the land belongs to (its file in the cache folder).
    grid: String,
    /// The picked place, by slug.
    pub selected: Option<String>,
    show_destinations: bool,
    show_events: bool,
    show_crowds: bool,
    last_paint: Option<Instant>,
    last_tick: Option<Instant>,
    /// Where the agent is, in grid squares.
    me: Option<(f64, f64)>,
    /// The places drawn last frame: where, how far a click reaches, slug.
    marks: Vec<(Pos2, f32, String)>,
    /// The part of the grid laid over the globe, and the land and region
    /// counts it was made for.
    spread: Spread,
    spread_key: (usize, usize),
    /// The shader's map and what it was made of; the one being made.
    map: Option<(u64, std::sync::Arc<aurora_render::planet::Image>)>,
    map_asked: u64,
    map_asked_at: Option<Instant>,
    building: Option<crossbeam_channel::Receiver<(u64, Vec<u8>)>>,
    /// When the planet was first drawn: the clock of its lights.
    started: Option<Instant>,
    /// The globe still has to turn to the picked place once it is found.
    autofocus: bool,
    /// "Show on Earth" was just asked: turn to the first listed place whose
    /// region is known.
    turn_to_list: bool,
}

impl Default for PlanetUi {
    fn default() -> Self {
        PlanetUi {
            view: View::default(),
            land: Land::default(),
            land_read: false,
            land_saved: 0,
            tiles: vec![TileState::New; (TILES * TILES) as usize],
            tiles_done: 0,
            cursor: 0,
            regions: HashMap::new(),
            regions_seen: None,
            lookup: None,
            grid: String::new(),
            selected: None,
            show_destinations: true,
            show_events: true,
            show_crowds: false,
            last_paint: None,
            last_tick: None,
            me: None,
            marks: Vec::new(),
            spread: Spread::default(),
            spread_key: (usize::MAX, usize::MAX),
            map: None,
            map_asked: 0,
            map_asked_at: None,
            building: None,
            started: None,
            autofocus: true,
            turn_to_list: false,
        }
    }
}

// The planet's colours (the user's mockup, 2026-12-03): content, not chrome.
const SPACE: Color32 = Color32::from_rgb(7, 11, 24); // theme-guard: content — the planet's space
const VIOLET: Color32 = Color32::from_rgb(148, 98, 255); // theme-guard: content — the planet's violet
const BLUE: Color32 = Color32::from_rgb(86, 140, 255); // theme-guard: content — the atmosphere's blue
const CYAN: Color32 = Color32::from_rgb(111, 231, 255); // theme-guard: content — the coasts' cyan
const PINK: Color32 = Color32::from_rgb(228, 90, 255); // theme-guard: content — medium activity
const ORANGE: Color32 = Color32::from_rgb(255, 174, 89); // theme-guard: content — high activity
const YELLOW: Color32 = Color32::from_rgb(255, 231, 163); // theme-guard: content — the busiest

fn alpha(color: Color32, a: f32) -> Color32 {
    color.gamma_multiply(a.clamp(0.0, 1.0))
}

/// The activity gradient (the shader's): violet, magenta, orange, yellow.
fn activity(v: f32) -> Color32 {
    let v = v.clamp(0.0, 1.0);
    if v < 0.35 {
        VIOLET.lerp_to_gamma(PINK, v / 0.35)
    } else if v < 0.75 {
        PINK.lerp_to_gamma(ORANGE, (v - 0.35) / 0.4)
    } else {
        ORANGE.lerp_to_gamma(YELLOW, (v - 0.75) / 0.25)
    }
}

/// A place's name beside its marker, on a dark glass pill.
fn label(painter: &egui::Painter, ctx: &egui::Context, p: &Palette, at: Pos2, name: &str, color: Color32) {
    let font = FontId::new(12.5, crate::ui::fonts::semibold(ctx));
    let galley = painter.layout_no_wrap(name.to_owned(), font, p.ink);
    let pin = 14.0;
    let pill = Rect::from_min_size(
        Pos2::new(at.x + 12.0, at.y - galley.size().y * 0.5 - 5.0),
        Vec2::new(galley.size().x + pin + 18.0, galley.size().y + 10.0),
    );
    let radius = ctx.global_style().visuals.window_corner_radius;
    painter.rect_filled(pill.expand(3.0), radius, alpha(color, 0.08));
    painter.rect_filled(pill, radius, alpha(SPACE, 0.72));
    painter.rect_stroke(
        pill,
        radius,
        Stroke::new(1.0, alpha(color.lerp_to_gamma(CYAN, 0.4), 0.8)),
        egui::StrokeKind::Inside,
    );
    painter.circle_filled(Pos2::new(pill.left() + 10.0, pill.center().y), 3.5, color);
    painter.galley(Pos2::new(pill.left() + pin + 6.0, pill.top() + 5.0), galley, p.ink);
}

/// The legend under the planet: the activity scale and the markers' kinds.
fn legend(painter: &egui::Painter, ctx: &egui::Context, p: &Palette, rect: Rect) {
    let font = FontId::proportional(11.0);
    let y = rect.bottom() - 16.0;
    let mut x = rect.left() + 12.0;
    let title = painter.layout_no_wrap(
        aurora_i18n::tr!("planet-activity").to_owned(),
        FontId::new(11.5, crate::ui::fonts::semibold(ctx)),
        p.ink,
    );
    painter.galley(Pos2::new(x, y - 26.0), title, p.ink);
    let low = painter.layout_no_wrap(aurora_i18n::tr!("planet-lower").to_owned(), font.clone(), p.muted);
    let w_low = low.size().x;
    painter.galley(Pos2::new(x, y - 7.0), low, p.muted);
    x += w_low + 8.0;
    // the scale, a strip of the gradient
    let bar = Rect::from_min_size(Pos2::new(x, y - 3.0), Vec2::new(140.0, 6.0));
    let mut mesh = egui::Mesh::default();
    const STEPS: usize = 24;
    for i in 0..STEPS {
        let (t0, t1) = (i as f32 / STEPS as f32, (i + 1) as f32 / STEPS as f32);
        let r = Rect::from_min_max(
            Pos2::new(bar.left() + bar.width() * t0, bar.top()),
            Pos2::new(bar.left() + bar.width() * t1, bar.bottom()),
        );
        mesh.add_colored_rect(r, activity((t0 + t1) * 0.5));
    }
    painter.add(mesh);
    x = bar.right() + 8.0;
    let high = painter.layout_no_wrap(aurora_i18n::tr!("planet-higher").to_owned(), font.clone(), p.muted);
    let w_high = high.size().x;
    painter.galley(Pos2::new(x, y - 7.0), high, p.muted);
    x += w_high + 24.0;
    for (color, size, text) in [
        (ORANGE, 5.0, aurora_i18n::tr!("planet-key-popular")),
        (PINK, 4.0, aurora_i18n::tr!("planet-key-active")),
        (VIOLET, 3.0, aurora_i18n::tr!("planet-key-destination")),
    ] {
        if x > rect.right() - 60.0 {
            break;
        }
        painter.circle_filled(Pos2::new(x + 5.0, y), size * 1.8, alpha(color, 0.25));
        painter.circle_filled(Pos2::new(x + 5.0, y), size, color);
        let g = painter.layout_no_wrap(text.to_owned(), font.clone(), p.muted);
        let w = g.size().x;
        painter.galley(Pos2::new(x + 14.0, y - 7.0), g, p.muted);
        x += w + 30.0;
    }
}

/// The picked place's pin: a glowing drop standing on its spot.
fn pin(painter: &egui::Painter, at: Pos2, color: Color32, time: f32) {
    let head = at + Vec2::new(0.0, -26.0);
    let bob = (time * 1.2).sin() * 1.5;
    let head = head + Vec2::new(0.0, bob);
    painter.circle_filled(at, 7.0, alpha(color, 0.25));
    painter.circle_stroke(
        at,
        9.0 + (time * 0.8).fract() * 10.0,
        Stroke::new(1.2, alpha(CYAN, 0.6 * (1.0 - (time * 0.8).fract()))),
    );
    painter.circle_filled(head, 13.0, alpha(color, 0.18));
    // the drop: a circle and the point under it
    painter.add(egui::Shape::convex_polygon(
        vec![
            head + Vec2::new(-10.0, 4.0),
            head + Vec2::new(10.0, 4.0),
            Pos2::new(at.x, at.y - 2.0 + bob * 0.3),
        ],
        alpha(color.lerp_to_gamma(Color32::WHITE, 0.2), 0.95), // theme-guard: content — the pin's body
        Stroke::NONE,
    ));
    painter.circle_filled(head, 11.0, alpha(color.lerp_to_gamma(Color32::WHITE, 0.2), 0.95)); // theme-guard: content — the pin's head
    painter.circle_stroke(head, 11.0, Stroke::new(1.5, alpha(CYAN, 0.9)));
    painter.circle_filled(head, 4.0, alpha(SPACE, 0.9));
}

/// A floating glass card of the immersive planet view: the window's own
/// panel tint, see-through, with a faint glowing edge.
pub fn glass_card(ui: &egui::Ui, p: &Palette, rect: Rect) {
    let radius = ui.visuals().window_corner_radius;
    let painter = ui.painter();
    painter.rect_filled(rect.expand(3.0), radius, alpha(VIOLET, 0.05));
    painter.rect_filled(rect, radius, p.panel.gamma_multiply(0.42));
    painter.rect_stroke(
        rect,
        radius,
        Stroke::new(1.0, alpha(p.violet_light, 0.35)),
        egui::StrokeKind::Inside,
    );
    // a lighter line along the top edge
    painter.line_segment(
        [rect.left_top() + Vec2::new(18.0, 0.5), rect.right_top() + Vec2::new(-18.0, 0.5)],
        Stroke::new(1.0, alpha(CYAN, 0.25)),
    );
}

/// The land of one grid (`social_history::grid_key`: agni, aditi, or a
/// custom grid's digest), never another grid's.
fn land_file(grid: &str) -> std::path::PathBuf {
    crate::settings::cache_dir().join("planet").join(format!("{grid}.bin"))
}

/// The regions the map knows, by lower-case name: square and people. The
/// people of a region rated above what the account may see are left out
/// (no crowd lights there), as the place search leaves such regions out.
fn region_table(
    map: &crate::world::worldmap::WorldMap,
    access: aurora_net::search::AgentAccess,
) -> HashMap<String, (u32, u32, Option<u32>)> {
    map.sims
        .iter()
        .map(|(&(gx, gy), sim)| {
            let seen = match sim.access {
                42 => access.can_access_adult(),
                21 => access.can_access_mature(),
                _ => true,
            };
            let people: i32 = map.agents.get(&(gx, gy)).map_or(0, |a| a.iter().map(|(_, _, n)| *n).sum());
            (
                sim.name.trim().to_lowercase(),
                (gx, gy, (seen && people > 0).then_some(people as u32)),
            )
        })
        .collect()
}

/// The guide's places, each once, busiest first.
fn places(categories: &[Category]) -> Vec<&Place> {
    let mut seen = HashSet::new();
    let mut out: Vec<&Place> = categories
        .iter()
        .flat_map(|c| c.places.iter())
        .filter(|p| seen.insert(p.slug.as_str()))
        .collect();
    out.sort_by(|a, b| b.population.cmp(&a.population).then_with(|| a.name.cmp(&b.name)));
    out
}

fn events(categories: &[Category]) -> HashSet<&str> {
    categories
        .iter()
        .filter(|c| c.key == EVENTS)
        .flat_map(|c| c.places.iter().map(|p| p.slug.as_str()))
        .collect()
}

impl PlanetUi {
    /// The demo's made-up land (cells), and no tile asked.
    pub fn demo_land(&mut self, cells: Vec<(u32, u32)>) {
        for (cx, cy) in cells {
            self.land.mark_region(cx * CELL, cy * CELL);
        }
        self.land_read = true;
        self.tiles_done = self.tiles.len();
    }

    /// Drawn lately: the app serves it.
    pub fn visible(&self) -> bool {
        self.last_paint.is_some_and(|at| at.elapsed() < IDLE)
    }

    /// The grid the planet shows: its land file. Another grid forgets the
    /// land and the regions held (the land of the next is read again).
    pub fn set_grid(&mut self, grid: &str) {
        // the first grid named keeps what is held: nothing was read for
        // another one (the demo's made-up land is given before)
        if self.grid.is_empty() {
            grid.clone_into(&mut self.grid);
        } else if self.grid != grid {
            let view = self.view;
            *self = PlanetUi {
                view,
                grid: grid.to_owned(),
                ..PlanetUi::default()
            };
        }
    }

    /// The regions and tiles it needs, each frame while it is drawn: the
    /// map's regions and the guide's found earlier (`squares`) taken in
    /// (again whenever one is learnt), the picked place's region looked up,
    /// the next tiles read. `me`: the agent's grid position (none under RLVa
    /// @showloc); `access`: the ratings the account may see, for the
    /// regions' crowds.
    pub fn serve(
        &mut self,
        map: &mut crate::world::worldmap::WorldMap,
        squares: &Squares,
        tiles: &mut crate::ui::map_tiles::MapTiles,
        me: Option<(f64, f64)>,
        access: aurora_net::search::AgentAccess,
    ) {
        if !self.visible() {
            return;
        }
        self.me = me;
        if !self.land_read {
            self.land_read = true;
            if !self.grid.is_empty()
                && let Ok(bytes) = std::fs::read(land_file(&self.grid))
                && let Some(land) = Land::from_bytes(&bytes)
            {
                self.land_saved = land.count();
                self.land = land;
            }
        }
        // the regions known: land, where the places are, and their people,
        // taken again whenever a reply changed them
        let stamp = (map.regions_stamp(), squares.revision);
        if self.regions_seen != Some(stamp) {
            self.regions_seen = Some(stamp);
            self.regions = region_table(map, access);
            for (region, &(gx, gy)) in &squares.by_name {
                if !self.regions.contains_key(region) {
                    self.regions.insert(region.clone(), (gx, gy, None));
                }
            }
            for &(gx, gy, _) in self.regions.values() {
                self.land.mark_region(gx, gy);
            }
        }
        // the picked place's region, once (the map keeps it a minute); not one
        // the map already holds, picked before the planet first read it
        if let Some(region) = self.lookup.take()
            && !self.regions.contains_key(&region.trim().to_lowercase())
        {
            map.want_named_region(&region);
        }
        // the land from the level-8 tiles, a few each frame
        if tiles.enabled() && self.tiles_done < self.tiles.len() {
            let mut decoded = 0;
            for _ in 0..TILES_PER_FRAME {
                let i = self.cursor;
                self.cursor = (self.cursor + 1) % self.tiles.len();
                if self.tiles[i] == TileState::Done {
                    continue;
                }
                let (tx, ty) = (i as u32 % TILES, i as u32 / TILES);
                let first = self.tiles[i] == TileState::New;
                if first {
                    self.tiles[i] = TileState::Asked;
                }
                if !first && decoded >= DECODES_PER_FRAME {
                    continue;
                }
                match tiles.pixels(TILE_LEVEL, tx * TILE_SPAN, ty * TILE_SPAN) {
                    Ok(image) => {
                        let [w, h] = image.size;
                        self.land.add_tile(tx, ty, w, h, image.as_raw());
                        decoded += 1;
                        self.tiles[i] = TileState::Done;
                        self.tiles_done += 1;
                    }
                    // no tile: sea, or no map server
                    Err(true) => {
                        self.tiles[i] = TileState::Done;
                        self.tiles_done += 1;
                    }
                    Err(false) => {}
                }
            }
            if self.tiles_done == self.tiles.len() && self.land.count() != self.land_saved && !self.grid.is_empty() {
                self.land_saved = self.land.count();
                let file = land_file(&self.grid);
                if let Some(dir) = file.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                if let Err(e) = crate::atomic_file::write(&file, &self.land.to_bytes()) {
                    log::warn!("planet: the land could not be kept: {e}");
                }
            }
        }
    }

    /// The part of the grid spread over the globe: around the land and the
    /// places found, made again when either grows.
    fn update_spread(&mut self, categories: &[Category]) {
        let key = (self.land.count(), self.regions.len());
        if key == self.spread_key {
            return;
        }
        self.spread_key = key;
        let mut points = self.land.squares();
        points.extend(places(categories).into_iter().filter_map(|p| self.grid_of(p)));
        let spread = Spread::around(points);
        if spread != self.spread {
            self.spread = spread;
        }
    }

    fn grid_of(&self, place: &Place) -> Option<(f64, f64)> {
        let &(gx, gy, _) = self.regions.get(&place.region.trim().to_lowercase())?;
        Some((gx as f64 + place.pos.x as f64 / 256.0, gy as f64 + place.pos.y as f64 / 256.0))
    }

    /// Pick a place: the globe turns to it at its next draw, on the spread
    /// of then. A place whose region is not known has it looked up (once:
    /// the user's own pick), and the globe turns once it is found.
    pub fn pick(&mut self, place: &Place) {
        self.turn_to_list = false;
        self.selected = Some(place.slug.clone());
        self.autofocus = true;
        if self.grid_of(place).is_none() && !place.region.trim().is_empty() {
            self.lookup = Some(place.region.clone());
        }
    }

    /// "Show on Earth": the listed places are drawn (destinations and
    /// events), and the globe turns to the first one whose region is known.
    pub fn reveal(&mut self) {
        self.show_destinations = true;
        self.show_events = true;
        self.selected = None;
        self.turn_to_list = true;
    }

    /// The layer pills and the count of the places on the map.
    pub fn layers(&mut self, ui: &mut egui::Ui, p: &Palette, list: &[&Place]) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if widgets::filter_pill(
                ui,
                p,
                "sparkles-filled",
                aurora_i18n::tr!("planet-destinations"),
                self.show_destinations,
            )
            .clicked()
            {
                self.show_destinations = !self.show_destinations;
            }
            if widgets::filter_pill(ui, p, "calendar-event-filled", aurora_i18n::tr!("planet-events"), self.show_events).clicked() {
                self.show_events = !self.show_events;
            }
            if widgets::filter_pill(ui, p, "users", aurora_i18n::tr!("planet-crowds"), self.show_crowds).clicked() {
                self.show_crowds = !self.show_crowds;
            }
            let known = list.iter().filter(|pl| self.grid_of(pl).is_some()).count();
            ui.add_space(6.0);
            ui.label(
                RichText::new(aurora_i18n::tr!("planet-on-map", known = known as i64, total = list.len() as i64))
                    .size(11.5)
                    .color(p.muted),
            )
            .on_hover_text(aurora_i18n::tr!("planet-lookup-tip"));
        });
    }

    /// The map for the shader, made again (off the frame, and not at every
    /// place that comes in) when the land, the spread or the places' people
    /// changed.
    fn update_map(&mut self, ctx: &egui::Context, list: &[&Place], now: Instant) {
        use std::hash::{Hash, Hasher};
        if let Some(rx) = &self.building
            && let Ok((key, rgba)) = rx.try_recv()
        {
            self.building = None;
            self.map = Some((
                key,
                std::sync::Arc::new(aurora_render::planet::Image {
                    size: [MAP_W as u32, MAP_H as u32],
                    rgba: rgba.into(),
                }),
            ));
        }
        let spread = self.spread;
        let busiest = list.iter().map(|p| p.population).max().unwrap_or(0);
        let heat: Vec<Heat> = list
            .iter()
            .filter_map(|p| {
                let (gx, gy) = self.grid_of(p)?;
                let (lat, lon) = spread.lat_lon(gx, gy);
                Some(Heat {
                    lat,
                    lon,
                    value: planet::heat_value(p.population, busiest),
                })
            })
            .collect();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        self.land.count().hash(&mut h);
        [spread.x0, spread.x1, spread.y0, spread.y1].map(f64::to_bits).hash(&mut h);
        for x in &heat {
            [x.lat, x.lon, x.value].map(f64::to_bits).hash(&mut h);
        }
        let key = h.finish();
        if self.building.is_some() || self.map.as_ref().is_some_and(|(k, _)| *k == key) || self.map_asked == key {
            return;
        }
        if let Some(wait) = self.map_asked_at.and_then(|t| (t + MAP_EVERY).checked_duration_since(now))
            && !wait.is_zero()
        {
            ctx.request_repaint_after(wait);
            return;
        }
        self.map_asked_at = Some(now);
        self.map_asked = key;
        let land = self.land.clone();
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.building = Some(rx);
        rayon::spawn(move || {
            let _ = tx.send((key, planet::build_map(&land, &spread, &heat)));
        });
    }

    /// The planet: the GPU draws the sky over `rect` and the globe in
    /// `globe_area` (where it is dragged and zoomed); then its rings, ticks,
    /// markers and labels. `sky`: stars, nebulae and aurora behind it.
    #[allow(clippy::too_many_arguments)]
    pub fn globe(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        categories: &[Category],
        list: &[&Place],
        rect: Rect,
        globe_area: Rect,
        sky: bool,
    ) {
        let now = Instant::now();
        self.last_paint = Some(now);
        let dt = self.last_tick.map_or(0.0, |t| now.duration_since(t).as_secs_f64());
        self.last_tick = Some(now);
        // Reduce motion (Preferences, egui's animation time at 0): the lights
        // and the sky hold still, the globe neither drifts nor swings, and
        // a picked place is turned to at once (`View::tick`)
        let still = ui.ctx().global_style().animation_time == 0.0;
        let time = if still {
            0.0
        } else {
            self.started.get_or_insert(now).elapsed().as_secs_f32()
        };
        let resp = ui.interact(globe_area, egui::Id::unique("destinations_planet_globe"), Sense::click_and_drag());
        if resp.dragged() {
            let d = resp.drag_delta();
            self.view.drag(d.x as f64, d.y as f64);
        }
        if resp.drag_stopped() && !still {
            let v = ui.input(|i| i.pointer.velocity());
            self.view.fling(v.x as f64, v.y as f64);
        }
        if resp.double_clicked() {
            self.view.reset();
        }
        let hover = resp.hover_pos();
        if resp.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.5 {
                self.view.wheel(scroll as f64);
            }
        }
        self.update_spread(categories);
        // "Show on Earth": the first listed place whose region is known, in
        // front
        if self.turn_to_list
            && !self.regions.is_empty()
            && let Some((place, (gx, gy))) = list.iter().find_map(|pl| self.grid_of(pl).map(|at| (pl, at)))
        {
            self.turn_to_list = false;
            self.selected = Some(place.slug.clone());
            let (lat, lon) = self.spread.lat_lon(gx, gy);
            self.view.focus(lat, lon);
        }
        // the first time, turn to the picked place once its region is known
        if self.autofocus
            && let Some(place) = self.selected.as_deref().and_then(|s| list.iter().find(|pl| pl.slug == s))
            && let Some((gx, gy)) = self.grid_of(place)
        {
            self.autofocus = false;
            let (lat, lon) = self.spread.lat_lon(gx, gy);
            self.view.focus(lat, lon);
        }
        let moving = self.view.tick(dt, still);
        self.update_map(ui.ctx(), list, now);
        let spread = self.spread;
        let view = self.view;
        let c = globe_area.center();
        let r = view.radius(globe_area.width().min(globe_area.height()) * 1.1);
        // the sky and the planet itself
        if let Some((_, map)) = &self.map {
            aurora_render::planet::paint_in(
                ui.painter(),
                rect,
                egui::Id::unique("destinations_planet"),
                map.clone(),
                aurora_render::planet::PlanetParams {
                    lon0: view.lon0.to_radians() as f32,
                    tilt: view.tilt.to_radians() as f32,
                    centre: [
                        (c.x - rect.left()) / rect.width().max(1.0),
                        (c.y - rect.top()) / rect.height().max(1.0),
                    ],
                    radius: r / rect.height().max(1.0),
                    time,
                    heat: self.show_crowds || self.show_destinations,
                    glow: 1.0,
                    motion: !still,
                    sky,
                },
            );
        } else {
            ui.painter().rect_filled(rect, 0.0, SPACE);
        }
        let painter = ui.painter_at(rect);
        let at = |lat: f64, lon: f64| {
            let q = view.project(lat, lon);
            (Pos2::new(c.x + q.x as f32 * r, c.y + q.y as f32 * r), q.z as f32)
        };
        // a point of the sky is hidden behind the planet when it is behind
        // its middle plane and inside its disc
        let hidden = |pt: Pos2, z: f32| z < 0.0 && pt.distance(c) < r;
        let tau = std::f32::consts::TAU;
        // the measuring ring: ticks every 5°, longer every 30°
        for i in 0..72 {
            let a = i as f32 * 5.0_f32.to_radians();
            let long = i % 6 == 0;
            let (r0, r1) = (r * 1.07, r * if long { 1.105 } else { 1.085 });
            let d = Vec2::angled(a);
            painter.line_segment(
                [c + d * r0, c + d * r1],
                Stroke::new(1.0, alpha(BLUE, if long { 0.7 } else { 0.38 })),
            );
        }
        // the outer ring of dots, turning very slowly, every fourth brighter
        for i in 0..144 {
            let a = i as f32 / 144.0 * tau + time * 0.01;
            let pt = c + Vec2::angled(a) * r * 1.17;
            let bright = if i % 4 == 0 { 0.55 } else { 0.2 };
            painter.circle_filled(pt, if i % 4 == 0 { 1.4 } else { 0.9 }, alpha(CYAN, bright));
        }
        // orbits: tilted circles around the planet, a light running along each
        // section by section, particles with a tail
        for (k, (radius, incline, turn, speed)) in [
            (1.24f32, 73f32, -16f32, 0.035f32),
            (1.42, 66.0, 22.0, -0.025),
            (1.13, 80.0, 8.0, 0.05),
        ]
        .into_iter()
        .enumerate()
        {
            let (inc, rot) = (incline.to_radians(), turn.to_radians());
            let point = |t: f32| {
                // a circle in the plane tipped by `inc` about x, turned by `rot`
                let (x, y, z) = (t.cos(), t.sin() * inc.cos(), t.sin() * inc.sin());
                let (xr, yr) = (x * rot.cos() - y * rot.sin(), x * rot.sin() + y * rot.cos());
                (c + Vec2::new(xr, -yr) * r * radius, z)
            };
            let tint = if k == 1 { CYAN } else { VIOLET };
            // the section that lights up, travelling round
            let glow_at = (time * speed * 0.6 + k as f32 * 0.37).rem_euclid(1.0) * tau;
            const N: usize = 180;
            for i in 0..N {
                let (t0, t1) = (i as f32 / N as f32 * tau, (i + 1) as f32 / N as f32 * tau);
                let ((a0, z0), (a1, z1)) = (point(t0), point(t1));
                if hidden(a0, z0) && hidden(a1, z1) {
                    continue;
                }
                let gap = ((t0 - glow_at + tau * 1.5).rem_euclid(tau) - tau * 0.5).abs();
                let lit = (-gap * gap * 6.0).exp();
                let fade = 0.28 + 0.34 * ((z0 + 1.0) * 0.5) + 0.5 * lit;
                painter.line_segment([a0, a1], Stroke::new(1.0 + lit, alpha(tint.lerp_to_gamma(CYAN, lit), fade)));
            }
            for j in 0..3 {
                let head = time * speed * tau + j as f32 * 2.1 + k as f32;
                // the tail, fading behind the light
                for tail in (0..10).rev() {
                    let (pt, z) = point(head - tail as f32 * 0.018 * speed.signum());
                    if hidden(pt, z) {
                        continue;
                    }
                    let f = 1.0 - tail as f32 / 10.0;
                    painter.circle_filled(pt, 0.8 + 1.2 * f, alpha(CYAN, 0.35 * f));
                }
                let (pt, z) = point(head);
                if !hidden(pt, z) {
                    painter.circle_filled(pt, 5.0, alpha(CYAN, 0.18));
                    painter.circle_filled(pt, 1.9, alpha(Color32::WHITE, 0.95)); // theme-guard: content — a light on the orbit
                }
            }
        }
        // the agent
        if let Some((gx, gy)) = self.me {
            let (lat, lon) = spread.lat_lon(gx, gy);
            let (pt, z) = at(lat, lon);
            if z > 0.0 {
                painter.circle_filled(pt, 9.0, alpha(p.success, 0.25));
                painter.circle_filled(pt, 4.0, p.success);
            }
        }
        // the places: a hot core in layers of glow, rings spreading from the
        // busy ones, side by side when one region holds several
        self.marks.clear();
        let event_slugs = events(categories);
        let busiest = list.iter().map(|p| p.population).max().unwrap_or(1);
        let mut chosen_at = None;
        let mut hovered_at = None;
        let mut in_region: HashMap<String, u32> = HashMap::new();
        for &place in list {
            let event = event_slugs.contains(place.slug.as_str());
            if (event && !self.show_events) || (!event && !self.show_destinations) {
                continue;
            }
            let Some((gx, gy)) = self.grid_of(place) else { continue };
            let (lat, lon) = spread.lat_lon(gx, gy);
            let (mut pt, z) = at(lat, lon);
            if z < 0.05 {
                continue;
            }
            let n = in_region.entry(place.region.trim().to_lowercase()).or_insert(0);
            if *n > 0 {
                pt += Vec2::angled(*n as f32 * 2.399_963) * 9.0 * (*n as f32).sqrt();
            }
            *n += 1;
            let v = planet::heat_value(place.population, busiest) as f32;
            let color = if event { ORANGE } else { activity(v) };
            let a = 0.35 + 0.65 * z;
            let selected = self.selected.as_deref() == Some(place.slug.as_str());
            let over = hover.is_some_and(|h| h.distance(pt) < 10.0);
            // a slow pulse, faster and stronger the busier the place
            let pulse = 1.0 + 0.12 * v * (time * (0.8 + v)).sin();
            let core = (2.6 + 2.4 * v + if over { 1.2 } else { 0.0 }) * pulse;
            painter.circle_filled(pt, core * 4.2, alpha(color, 0.06 * a));
            painter.circle_filled(pt, core * 2.8, alpha(color, 0.12 * a));
            painter.circle_filled(pt, core * 1.8, alpha(color, 0.3 * a));
            painter.circle_filled(pt, core, alpha(color.lerp_to_gamma(Color32::WHITE, 0.5), a)); // theme-guard: content — the hot core
            // rings spreading out, two at once for the busiest
            if v > 0.35 || selected {
                for ring in 0..if v > 0.75 { 2 } else { 1 } {
                    let phase = (time * 0.35 + ring as f32 * 0.5 + place.population as f32 * 0.013).fract();
                    painter.circle_stroke(
                        pt,
                        core + 4.0 + phase * 18.0,
                        Stroke::new(1.2, alpha(color, (1.0 - phase) * 0.55 * a)),
                    );
                }
            }
            self.marks.push((pt, (core * 2.0 + 4.0).max(10.0), place.slug.clone()));
            if selected {
                chosen_at = Some((pt, place.name.clone(), color));
            } else if over {
                hovered_at = Some((pt, place.name.clone(), color));
            }
        }
        for (pt, name, color, strong) in hovered_at
            .map(|(a, b, c)| (a, b, c, false))
            .into_iter()
            .chain(chosen_at.map(|(a, b, c)| (a, b, c, true)))
        {
            if strong {
                pin(&painter, pt, color, time);
            }
            label(
                &painter,
                ui.ctx(),
                p,
                pt + if strong { Vec2::new(8.0, -26.0) } else { Vec2::ZERO },
                &name,
                color,
            );
        }
        // the legend
        legend(&painter, ui.ctx(), p, globe_area.expand2(Vec2::new(0.0, 44.0)));
        // a click (not a drag) on a place picks it
        if resp.clicked()
            && let Some(at) = resp.interact_pointer_pos()
        {
            let hit = self
                .marks
                .iter()
                .filter(|(pt, reach, _)| pt.distance(at) < *reach)
                .min_by(|a, b| a.0.distance(at).total_cmp(&b.0.distance(at)))
                .map(|(_, _, slug)| slug.clone());
            if let Some(slug) = hit
                && let Some(place) = list.iter().find(|pl| pl.slug == slug)
            {
                self.pick(place);
            }
        }
        if hover.is_some_and(|h| self.marks.iter().any(|(pt, reach, _)| pt.distance(h) < *reach)) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        } else if resp.hovered() {
            ui.ctx().set_cursor_icon(if resp.dragged() {
                egui::CursorIcon::Grabbing
            } else {
                egui::CursorIcon::Grab
            });
        }
        // the lights and the sky move: a steady redraw while it is drawn
        // (30 a second; every frame while it turns), none when still
        if moving || resp.dragged() {
            ui.ctx().request_repaint();
        } else if !still {
            ui.ctx().request_repaint_after(Duration::from_millis(33));
        }
    }

    /// The side: the picked place, then the busiest ones (or, under
    /// `heading`, the whole list asked for), then where it all comes from.
    pub fn side(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        list: &[&Place],
        pictures: &mut guide::Pictures,
        heading: Option<&str>,
    ) -> Option<PlanetAction> {
        let mut action = None;
        let width = ui.available_width();
        if !self.selected.as_deref().is_some_and(|s| list.iter().any(|pl| pl.slug == s))
            && let Some(first) = list.first()
        {
            self.selected = Some(first.slug.clone());
        }
        if let Some(place) = self.selected.as_deref().and_then(|s| list.iter().copied().find(|pl| pl.slug == s)) {
            let tex = place.card.as_deref().and_then(|u| pictures.texture(u, guide::CARD_SIDE));
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, (width * 0.55).round()), Sense::hover());
            place_card::picture(ui, p, tex.as_ref(), rect, 30.0);
            ui.add_space(8.0);
            ui.add(
                egui::Label::new(
                    RichText::new(&place.name)
                        .font(FontId::new(16.0, crate::ui::fonts::semibold(ui.ctx())))
                        .color(p.ink),
                )
                .wrap(),
            );
            let line = format!(
                "{}/{}/{}/{} · {}",
                place.region,
                place.pos.x.round(),
                place.pos.y.round(),
                place.pos.z.round(),
                aurora_i18n::tr!("place-search-people", count = place.population as i64)
            );
            ui.label(RichText::new(line).size(11.5).color(p.muted));
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let tp_w = (width - 96.0).max(80.0);
                // greyed under RLVa @tploc (or seated under @unsit)
                let allowed = crate::ui::place_search::gate(ui.ctx()).location;
                let go = ui.add_enabled_ui(allowed, |ui| {
                    widgets::action_button(
                        ui,
                        p,
                        "location-filled",
                        aurora_i18n::tr!("common-teleport-3"),
                        widgets::ActionKind::Primary,
                        Vec2::new(tp_w, 32.0),
                    )
                });
                if go.inner.clicked() {
                    teleport(ui.ctx(), place);
                }
                if widgets::action_button(
                    ui,
                    p,
                    "info-circle-filled",
                    aurora_i18n::tr!("planet-details"),
                    widgets::ActionKind::Flat,
                    Vec2::new(90.0, 32.0),
                )
                .clicked()
                {
                    action = Some(PlanetAction::Details(place.slug.clone()));
                }
            });
            // on to the world map, whose globe shares this one's geometry
            ui.add_space(6.0);
            let map = ui.add_enabled_ui(!place.region.trim().is_empty(), |ui| {
                widgets::action_button(
                    ui,
                    p,
                    "map",
                    aurora_i18n::tr!("common-show-on-map"),
                    widgets::ActionKind::Flat,
                    Vec2::new(width, 32.0),
                )
            });
            if map.inner.clicked() {
                crate::ui::context::request(ui.ctx(), crate::ui::context::CtxAction::ShowPlace(place.region.clone(), place.pos));
            }
        }
        ui.add_space(10.0);
        let (title, rows) = match heading {
            Some(title) => (title, list.len()),
            None => (aurora_i18n::tr!("planet-busiest"), BUSIEST),
        };
        crate::ui::menu::heading(ui, p, title);
        let mut picked = None;
        // the names keep to the card: a long one is cut, whole on hover
        crate::ui::menu::fixed_width(ui, width, |ui| {
            for &place in list.iter().take(rows) {
                let on_it = self.selected.as_deref() == Some(place.slug.as_str());
                let count = aurora_i18n::tr!("place-search-people", count = place.population as i64);
                if crate::ui::menu::suggestion_row(ui, p, "map-pin-filled", &place.name, &count, on_it).clicked() {
                    picked = Some(place);
                }
            }
        });
        if let Some(place) = picked {
            self.pick(place);
        }
        ui.add_space(10.0);
        ui.add(egui::Label::new(RichText::new(aurora_i18n::tr!("planet-note")).size(11.0).color(p.muted_dim)).wrap());
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::worldmap::{SimInfo, WorldMap};

    fn sim(name: &str, access: u8) -> SimInfo {
        SimInfo {
            name: name.into(),
            access,
            flags: 0,
            image: uuid::Uuid::nil(),
            size_x: 256,
            size_y: 256,
        }
    }

    #[test]
    fn the_crowds_follow_the_ratings_the_account_may_see() {
        let mut map = WorldMap::default();
        map.sims.insert((1, 1), sim("Calm", 13));
        map.sims.insert((2, 2), sim("Night", 42));
        map.agents.insert((1, 1), vec![(300, 300, 4)]);
        map.agents.insert((2, 2), vec![(600, 600, 7)]);
        let general = aurora_net::search::AgentAccess::from_login("PG", "PG");
        let t = region_table(&map, general);
        assert_eq!(t["calm"], (1, 1, Some(4)));
        assert_eq!(t["night"], (2, 2, None), "the land is drawn, its crowd is not");
        let adult = aurora_net::search::AgentAccess::from_login("A", "A");
        assert_eq!(region_table(&map, adult)["night"].2, Some(7));
    }

    #[test]
    fn new_people_show_with_as_many_regions_and_a_picked_place_is_asked_once() {
        let none = Squares::default();
        let mut ui = PlanetUi::default();
        ui.land_read = true;
        ui.tiles_done = ui.tiles.len();
        ui.last_paint = Some(Instant::now());
        let mut map = WorldMap::default();
        let mut tiles = crate::ui::map_tiles::MapTiles::new();
        let access = aurora_net::search::AgentAccess::from_login("A", "A");
        map.sims.insert((1, 1), sim("Calm", 13));
        map.agents.insert((1, 1), vec![(300, 300, 2)]);
        ui.serve(&mut map, &none, &mut tiles, None, access);
        assert_eq!(ui.regions["calm"].2, Some(2));
        // the same region, more people (a MapItemReply)
        map.apply_items(
            aurora_net::map_item::AGENT_LOCATIONS,
            vec![aurora_net::MapItem {
                x: 300,
                y: 300,
                id: uuid::Uuid::nil(),
                extra: 11,
                extra2: 0,
                name: String::new(),
            }],
        );
        ui.serve(&mut map, &none, &mut tiles, None, access);
        assert_eq!(ui.regions["calm"].2, Some(11));
        assert!(map.take_commands().is_empty(), "the planet itself looks nothing up");
        // a place picked whose region is unknown: one lookup, once
        let place = Place {
            slug: "far".into(),
            name: "Far".into(),
            description: String::new(),
            region: "Faraway".into(),
            pos: glam::Vec3::new(1.0, 2.0, 3.0),
            rating: 13,
            population: 0,
            published: String::new(),
            until: None,
            card: None,
            photo: None,
        };
        ui.pick(&place);
        ui.serve(&mut map, &none, &mut tiles, None, access);
        ui.serve(&mut map, &none, &mut tiles, None, access);
        let asked = map.take_commands();
        assert!(matches!(asked.as_slice(), [aurora_net::NetCommand::MapNameRequest { name }] if name == "faraway"));
        // picked from a list before the planet read the map: nothing asked
        // for a region the map holds
        let mut fresh = PlanetUi {
            land_read: true,
            tiles_done: ui.tiles.len(),
            last_paint: Some(Instant::now()),
            ..PlanetUi::default()
        };
        fresh.pick(&Place {
            region: "Calm".into(),
            ..place.clone()
        });
        fresh.serve(&mut map, &none, &mut tiles, None, access);
        assert!(map.take_commands().is_empty());
        // nor for one found earlier: it is drawn where it was, with no crowd,
        // and where the map says once it has it
        let mut found = Squares::default();
        found.revision = 1;
        found.by_name.insert("faraway".into(), (7, 8));
        found.by_name.insert("calm".into(), (9, 9));
        fresh.pick(&place);
        fresh.serve(&mut map, &found, &mut tiles, None, access);
        assert!(map.take_commands().is_empty());
        assert_eq!(fresh.regions["faraway"], (7, 8, None));
        assert_eq!(fresh.regions["calm"], (1, 1, Some(11)));
    }

    /// The places come in several a second: the shader's map waits for its
    /// second, the first one after a quiet time is made at once.
    #[test]
    fn the_shaders_map_is_made_once_a_second_at_most() {
        let ctx = egui::Context::default();
        let mut ui = PlanetUi::default();
        let t0 = Instant::now();
        let mut asked = Vec::new();
        for quarter in 0..9u32 {
            // another region at every step
            ui.land.mark_region(quarter * 100, 0);
            if let Some(rx) = ui.building.take() {
                let _ = rx.recv();
            }
            let before = ui.map_asked;
            ui.update_map(&ctx, &[], t0 + Duration::from_millis(250) * quarter);
            if ui.map_asked != before {
                asked.push(quarter);
            }
        }
        assert_eq!(asked, [0, 4, 8]);
    }

    #[test]
    fn each_grid_keeps_its_own_land() {
        assert_ne!(land_file("agni"), land_file("aditi"));
        assert!(land_file("custom-ab").ends_with(std::path::Path::new("planet").join("custom-ab.bin")));
        let mut ui = PlanetUi::default();
        ui.land.mark_region(1000, 1000);
        ui.set_grid("agni");
        assert!(ui.land.count() > 0, "the first grid keeps the land already given");
        ui.regions.insert("ahern".into(), (1, 1, None));
        ui.land.mark_region(1000, 1000);
        ui.set_grid("agni");
        assert!(!ui.regions.is_empty(), "the same grid keeps what it holds");
        ui.set_grid("aditi");
        assert!(
            ui.regions.is_empty() && ui.land.count() == 0 && !ui.land_read,
            "another grid starts afresh"
        );
    }
}
