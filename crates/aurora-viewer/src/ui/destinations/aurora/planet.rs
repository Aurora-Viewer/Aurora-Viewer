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
//! It stands in the night sky of the world map's globe, with the moon. Seen
//! close it lights up and becomes the grid's map, flat, down to its streets
//! (`ground.rs`), with the same places on it.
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
//! for the next start. The map up close is loaded as the world map loads it.

mod ground;

use super::lookup::{Frame, Squares};
use super::{Category, Place, guide, teleport};
use crate::place_search::kept;
use crate::place_search::planet::{self, CELL, Heat, Land, Lens, MAP_H, MAP_W, Spread, TILE_LEVEL, TILE_SPAN, TILES, View, Window};
use crate::theme::Palette;
use crate::ui::worldmap::sky::{self, Bodies, Sky};
use crate::ui::{place_card, widgets};
use aurora_net::search::AgentAccess;
use egui::{Color32, FontId, Pos2, Rect, RichText, Sense, Stroke, Vec2};
use glam::{DVec2, Quat};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Tiles looked at, and decoded, per frame.
const TILES_PER_FRAME: usize = 24;
const DECODES_PER_FRAME: usize = 2;
/// The shader's map is made again at most this often: the places come in
/// several a second while their regions are looked up.
const MAP_EVERY: Duration = Duration::from_secs(1);
/// The most regions "Live crowds" lights up, the busiest first (the map may
/// know the people of thousands).
const MAX_CROWDS: usize = 512;
const BUSIEST: usize = 8;
/// The moon's size, as a share of the globe's radius.
const MOON_SIZE: f32 = 0.2;
/// The gap round the glass cards over the widened planet.
pub const MARGIN: f32 = 14.0;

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
    /// The land is kept on the PC (not the demo's made-up one), and what was
    /// kept earlier is read back, or there is nothing to read.
    keep: bool,
    land_read: bool,
    /// The file being read, off the frame.
    reading: Option<crossbeam_channel::Receiver<Land>>,
    /// How many cells the file holds, and its writes.
    land_saved: usize,
    land_writes: kept::Writes,
    tiles: Vec<TileState>,
    tiles_done: usize,
    cursor: usize,
    /// The regions known (lower case): grid square and people (none for a
    /// region whose rating the account may not see, or found earlier).
    regions: HashMap<String, (u32, u32, Option<u32>)>,
    /// The map's `regions_stamp`, the squares' revision and the ratings the
    /// account may see they were taken at.
    regions_seen: Option<((u64, usize, usize), usize, AgentAccess)>,
    /// "Live crowds": the busiest of these regions with people, by square,
    /// and their hash (the map is made again when they change).
    crowds: Arc<[Crowd]>,
    crowds_key: u64,
    /// The region of a place picked in the side list, to look up once.
    lookup: Option<String>,
    /// The grid the land belongs to (its file in the cache folder).
    grid: String,
    /// The picked place, by slug.
    pub selected: Option<String>,
    show_destinations: bool,
    show_events: bool,
    show_crowds: bool,
    /// Drawn since `take_drawn` last asked.
    drawn: bool,
    last_tick: Option<Instant>,
    /// Where the agent is, in grid squares.
    me: Option<(f64, f64)>,
    /// The places drawn last frame: where, how far a click reaches, slug.
    marks: Vec<(Pos2, f32, String)>,
    /// The part of the grid laid over the globe, and how much land it was
    /// made for.
    spread: Spread,
    spread_land: usize,
    /// The shader's map and what it was made of; the one being made.
    map: Option<(u64, Arc<aurora_render::planet::Image>)>,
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
    /// The night sky behind it, and the moon's picture to load.
    sky: Sky,
    pub wanted_images: HashSet<uuid::Uuid>,
    /// The grid's map up close: its tiles, whether it may show, how far it
    /// had come out in the last frame (0 to 1).
    ground: ground::Ground,
    map_shows: bool,
    light: f32,
    /// The grid position held by a drag on the map, and what is left of a
    /// zoom that goes by itself (a double click, `zoom_out`): the wheel's
    /// points, and where it goes.
    held: Option<DVec2>,
    zooming: Option<(f64, DVec2)>,
    /// The demo's made-up land and map.
    made_up: bool,
}

impl Default for PlanetUi {
    fn default() -> Self {
        PlanetUi {
            view: View::default(),
            land: Land::default(),
            keep: false,
            land_read: false,
            reading: None,
            land_saved: 0,
            land_writes: kept::Writes::default(),
            tiles: vec![TileState::New; (TILES * TILES) as usize],
            tiles_done: 0,
            cursor: 0,
            regions: HashMap::new(),
            regions_seen: None,
            crowds: Arc::default(),
            crowds_key: 0,
            lookup: None,
            grid: String::new(),
            selected: None,
            show_destinations: true,
            show_events: true,
            show_crowds: false,
            drawn: false,
            last_tick: None,
            me: None,
            marks: Vec::new(),
            spread: Spread::default(),
            spread_land: usize::MAX,
            map: None,
            map_asked: 0,
            map_asked_at: None,
            building: None,
            started: None,
            autofocus: true,
            turn_to_list: false,
            sky: Sky::default(),
            wanted_images: HashSet::new(),
            ground: ground::Ground::default(),
            map_shows: false,
            light: 0.0,
            held: None,
            zooming: None,
            made_up: false,
        }
    }
}

// The planet's colours (the user's mockup, 2026-12-03): content, not chrome.
const SPACE: Color32 = Color32::from_rgb(7, 11, 24); // theme-guard: content — the planet's space
const DEEP_SPACE: Color32 = Color32::from_rgb(6, 9, 20); // theme-guard: content — the sky behind the stars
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

/// A place's name beside its marker: on a dark glass pill, or on the cards'
/// solid surface where the skin has no glass (`card_frame`).
fn label(painter: &egui::Painter, p: &Palette, at: Pos2, name: &str, color: Color32, light: f32) {
    let ctx = painter.ctx();
    let font = FontId::new(12.5, crate::ui::fonts::semibold(ctx));
    let galley = painter.layout_no_wrap(name.to_owned(), font, p.ink);
    let pin = 14.0;
    let pill = Rect::from_min_size(
        Pos2::new(at.x + 12.0, at.y - galley.size().y * 0.5 - 5.0),
        Vec2::new(galley.size().x + pin + 18.0, galley.size().y + 10.0),
    );
    if p.panel_alpha == 255 {
        let frame = card_frame(ctx, p, light);
        painter.add(frame.paint(pill.shrink(frame.stroke.width)));
    } else {
        let radius = ctx.global_style().visuals.window_corner_radius;
        painter.rect_filled(pill.expand(3.0), radius, alpha(color, 0.08));
        painter.rect_filled(pill, radius, alpha(SPACE, 0.72 + 0.16 * light));
        painter.rect_stroke(
            pill,
            radius,
            Stroke::new(1.0, alpha(color.lerp_to_gamma(CYAN, 0.4), 0.8)),
            egui::StrokeKind::Inside,
        );
    }
    painter.circle_filled(Pos2::new(pill.left() + 10.0, pill.center().y), 3.5, color);
    painter.galley(Pos2::new(pill.left() + pin + 6.0, pill.top() + 5.0), galley, p.ink);
}

/// The legend at the foot of `rect`, under the planet: the activity scale
/// and the markers' kinds. It keeps to the globe's width: the cards beside
/// it lie over what is wider. `light`: see `backing`.
fn legend(ui: &egui::Ui, p: &Palette, rect: Rect, light: f32) {
    let painter = ui.painter_at(rect);
    let behind = painter.add(egui::Shape::Noop);
    let font = FontId::proportional(11.0);
    let title = RichText::new(aurora_i18n::tr!("planet-activity"))
        .font(FontId::new(11.5, crate::ui::fonts::semibold(ui.ctx())))
        .color(p.ink);
    let title = widgets::elided_galley(ui, title, rect.width() - 24.0);
    let low = painter.layout_no_wrap(aurora_i18n::tr!("planet-lower").to_owned(), font.clone(), p.muted);
    let high = painter.layout_no_wrap(aurora_i18n::tr!("planet-higher").to_owned(), font.clone(), p.muted);
    // the line of the scale and its title over it, further apart once the
    // text is larger
    let half = (low.size().y * 0.5).max(7.0);
    let y = rect.bottom() - 9.0 - half;
    let mut x = rect.left() + 12.0;
    let top = y - half - 5.0 - title.size().y.max(14.0);
    let titled = x + title.size().x;
    painter.galley(Pos2::new(x, top), title, p.ink);
    let w_low = low.size().x;
    painter.galley(Pos2::new(x, y - half), low, p.muted);
    x += w_low + 8.0;
    // the scale, a strip of the gradient, shorter once the words are larger
    let room = rect.right() - x - 8.0 - high.size().x;
    let bar = Rect::from_min_size(Pos2::new(x, y - 3.0), Vec2::new(room.clamp(40.0, 140.0), 6.0));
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
    let w_high = high.size().x;
    painter.galley(Pos2::new(x, y - half), high, p.muted);
    x += w_high + 24.0;
    for (color, size, text) in [
        (ORANGE, 5.0, aurora_i18n::tr!("planet-key-popular")),
        (PINK, 4.0, aurora_i18n::tr!("planet-key-active")),
        (VIOLET, 3.0, aurora_i18n::tr!("planet-key-destination")),
    ] {
        let g = painter.layout_no_wrap(text.to_owned(), font.clone(), p.muted);
        let w = g.size().x;
        // only the names there is room for, never one cut in two
        if x + 14.0 + w > rect.right() {
            break;
        }
        painter.circle_filled(Pos2::new(x + 5.0, y), size * 1.8, alpha(color, 0.25));
        painter.circle_filled(Pos2::new(x + 5.0, y), size, color);
        painter.galley(Pos2::new(x + 14.0, y - half), g, p.muted);
        x += w + 30.0;
    }
    let used = Rect::from_min_max(
        Pos2::new(rect.left() + 1.0, top - 5.0),
        Pos2::new((x - 5.0).max(titled + 11.0).min(rect.right() - 1.0), rect.bottom() - 1.0),
    );
    painter.set(behind, backing(ui.ctx(), p, used, light));
}

/// What goes round the planet, `r` large around `c`: the measuring ring, the
/// ring of dots, the orbits with their lights.
fn rings(painter: &egui::Painter, c: Pos2, r: f32, time: f32) {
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
}

/// Where the moon stands in the first view, and its size: over the right
/// shoulder of a globe of this `radius`, clear of the card beside it.
fn moon_at(globe_area: Rect, radius: f32) -> (Pos2, f32) {
    let size = radius * MOON_SIZE;
    let across = (radius * 1.02).min(globe_area.width() * 0.5 - size * 0.7);
    (globe_area.center() + Vec2::new(across, -radius * 0.92), size)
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

/// The surface of the planet view's cards: the panels' own
/// (`widgets::overlay_frame`), with a clearer tint and a faint glowing edge
/// where the skin has glass; less clear as the grid's bright map comes out
/// behind it (`light`, 0 to 1). A skin without glass, "Disable glass" and high
/// contrast (Preferences › Accessibility) keep it as it is: solid.
fn card_frame(ctx: &egui::Context, p: &Palette, light: f32) -> egui::Frame {
    let frame = widgets::overlay_frame(ctx, p);
    if p.panel_alpha == 255 {
        return frame;
    }
    frame
        .fill(p.panel.gamma_multiply(0.42 + 0.48 * light))
        .stroke(Stroke::new(1.0, alpha(p.violet_light, 0.35)))
        .shadow(egui::Shadow::NONE)
}

/// A floating card of the immersive planet view. Not `widgets::overlay`: its
/// blur is of the world, which would show in place of the planet's sky
/// behind the card. `light`: `card_frame`.
pub fn glass_card(ui: &egui::Ui, p: &Palette, rect: Rect, light: f32) {
    let frame = card_frame(ui.ctx(), p, light);
    let painter = ui.painter();
    let surface = frame.paint(rect.shrink(frame.stroke.width));
    if p.panel_alpha == 255 {
        painter.add(surface);
        return;
    }
    painter.rect_filled(rect.expand(3.0), frame.corner_radius, alpha(VIOLET, 0.05));
    painter.add(surface);
    // a lighter line along the top edge
    painter.line_segment(
        [rect.left_top() + Vec2::new(18.0, 0.5), rect.right_top() + Vec2::new(-18.0, 0.5)],
        Stroke::new(1.0, alpha(CYAN, 0.25)),
    );
}

/// What stands on the sky without a card (the pills, the legend) gets one as
/// the bright map comes out behind it.
pub fn backing(ctx: &egui::Context, p: &Palette, rect: Rect, light: f32) -> egui::Shape {
    if light <= 0.0 {
        return egui::Shape::Noop;
    }
    let frame = card_frame(ctx, p, light);
    let edge = frame.stroke.width;
    let faded = |c: Color32| c.gamma_multiply(light);
    let stroke = Stroke::new(edge, faded(frame.stroke.color));
    frame
        .fill(faded(frame.fill))
        .stroke(stroke)
        .shadow(egui::Shadow::NONE)
        .paint(rect.shrink(edge))
}

/// The land of one grid (`social_history::grid_key`: agni, aditi, or a
/// custom grid's digest), never another grid's.
fn land_file(grid: &str) -> std::path::PathBuf {
    crate::settings::cache_dir().join("planet").join(format!("{grid}.bin"))
}

/// The regions the map knows, by lower-case name: square and people. The
/// people of a region rated above what the account may see are left out
/// (no crowd lights there), as the place search leaves such regions out.
fn region_table(map: &crate::world::worldmap::WorldMap, access: AgentAccess) -> HashMap<String, (u32, u32, Option<u32>)> {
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

/// A region with people: its square, and how many.
type Crowd = (u32, u32, u32);

/// The regions "Live crowds" lights up: those with people the account may
/// see (`region_table`), the busiest first when they are many, by square.
fn crowds(regions: &HashMap<String, (u32, u32, Option<u32>)>) -> Vec<Crowd> {
    let mut out: Vec<Crowd> = regions.values().filter_map(|&(gx, gy, people)| Some((gx, gy, people?))).collect();
    if out.len() > MAX_CROWDS {
        out.sort_unstable_by_key(|&(gx, gy, people)| (std::cmp::Reverse(people), gx, gy));
        out.truncate(MAX_CROWDS);
    }
    out.sort_unstable();
    out
}

/// The crowds' heat, on their own scale: the guide counts a place's
/// visitors, the map a region's.
fn crowd_heat<'a>(spread: &'a Spread, crowds: &'a [Crowd]) -> impl Iterator<Item = Heat> + 'a {
    let most = crowds.iter().map(|c| c.2).max().unwrap_or(0);
    crowds.iter().map(move |&(gx, gy, people)| {
        let (lat, lon) = spread.lat_lon(gx as f64 + 0.5, gy as f64 + 0.5);
        let value = planet::heat_value(people, most);
        Heat { lat, lon, value }
    })
}

fn events(categories: &[Category]) -> HashSet<&str> {
    categories
        .iter()
        .filter(|c| c.key == EVENTS)
        .flat_map(|c| c.places.iter().map(|p| p.slug.as_str()))
        .collect()
}

fn hash_of<T: std::hash::Hash + ?Sized>(value: &T) -> u64 {
    use std::hash::{BuildHasher, BuildHasherDefault, DefaultHasher};
    BuildHasherDefault::<DefaultHasher>::default().hash_one(value)
}

impl PlanetUi {
    /// The demo's made-up land (cells), and no tile asked.
    pub fn demo_land(&mut self, cells: Vec<(u32, u32)>) {
        for (cx, cy) in cells {
            self.land.mark_region(cx * CELL, cy * CELL);
        }
        self.land_read = true;
        self.tiles_done = self.tiles.len();
        self.made_up = true;
        self.map_shows = true;
    }

    /// How far the grid's bright map had come out in the last frame, 0 to 1.
    pub fn light(&self) -> f32 {
        self.light
    }

    /// Whether it was drawn since this was last asked (each frame, before or
    /// after its window).
    pub fn take_drawn(&mut self) -> bool {
        std::mem::take(&mut self.drawn)
    }

    /// The grid the planet shows: its land file, unless nothing is kept
    /// (`keep`). Another grid forgets the land and the regions held (the
    /// land of the next is read again).
    pub fn set_grid(&mut self, grid: &str, keep: bool) {
        // the first grid named keeps what is held: nothing was read for
        // another one (the demo's made-up land is given before)
        if self.grid.is_empty() {
            grid.clone_into(&mut self.grid);
        } else if self.grid != grid {
            // what the last seconds found, first; a file still being read
            // is dropped with the rest
            self.save_land_now(Instant::now());
            // its planet whole: the spot looked at was the other grid's
            let mut view = self.view;
            view.zoom = view.zoom.min(1.0);
            *self = PlanetUi {
                view,
                grid: grid.to_owned(),
                ..PlanetUi::default()
            };
        }
        self.keep = keep;
    }

    /// The land kept on the PC, read off the frame on its file's save
    /// thread, so after the saves under way. What was found meanwhile stays.
    fn read_land(&mut self) {
        if self.land_read {
            return;
        }
        if !self.keep || self.grid.is_empty() {
            self.land_read = true;
            return;
        }
        let grid = &self.grid;
        let parse = |bytes: &[u8]| Land::from_bytes(bytes).unwrap_or_default();
        let reading = self.reading.get_or_insert_with(|| kept::read(land_file(grid), parse));
        let Some(kept) = kept::answer(reading) else { return };
        self.reading = None;
        self.land_read = true;
        self.land_saved = kept.count();
        self.land.add(&kept);
    }

    /// Writes the land for the next start, now and then while it grows.
    fn save_land(&mut self, now: Instant) {
        if self.land_writes.failed(now) {
            self.land_saved = 0;
        }
        if self.land_writes.due(now) {
            self.save_land_now(now);
        }
    }

    /// Writes what is new, off the frame. Never before the file was read:
    /// it would lose the land it holds.
    fn save_land_now(&mut self, now: Instant) {
        // land is only ever added: as many cells are the same cells
        if !self.keep || self.grid.is_empty() || !self.land_read || self.land.count() == self.land_saved {
            return;
        }
        self.land_saved = self.land.count();
        self.land_writes.write(land_file(&self.grid), self.land.to_bytes(), now);
    }

    /// The regions and tiles it needs, each frame while it is drawn: the
    /// map's regions and the guide's found earlier (`squares`) taken in
    /// (again whenever one is learnt), the picked place's region looked up,
    /// the next tiles read. `frame.me`: the agent's grid position (none
    /// under RLVa @showloc); `frame.access`: the ratings the account may
    /// see, for the regions' crowds. `drawn`: `take_drawn`.
    pub fn serve(
        &mut self,
        map: &mut crate::world::worldmap::WorldMap,
        squares: &Squares,
        tiles: &mut crate::ui::map_tiles::MapTiles,
        frame: &Frame,
        drawn: bool,
    ) {
        // once it is closed too: the land its last seconds found
        self.save_land(frame.now);
        if !drawn {
            return;
        }
        self.me = frame.me;
        self.map_shows = frame.map_allowed && (self.made_up || tiles.enabled());
        if !frame.bodies.moon.is_nil() {
            self.wanted_images.insert(frame.bodies.moon);
        }
        self.sky.bodies = Bodies {
            moon: frame.moon.cloned(),
            moon_scale: frame.bodies.moon_scale,
            ..Bodies::default()
        };
        self.read_land();
        // the regions known: land, where the places are, and their people,
        // taken again whenever a reply changed them, or the ratings shown
        let stamp = (map.regions_stamp(), squares.revision, frame.access);
        if self.regions_seen != Some(stamp) {
            self.regions_seen = Some(stamp);
            self.regions = region_table(map, frame.access);
            for (region, &(gx, gy)) in &squares.by_name {
                if !self.regions.contains_key(region) {
                    self.regions.insert(region.clone(), (gx, gy, None));
                }
            }
            for &(gx, gy, _) in self.regions.values() {
                self.land.mark_region(gx, gy);
            }
            self.crowds = crowds(&self.regions).into();
            self.crowds_key = hash_of(&self.crowds);
        }
        // the picked place's region, once (the map keeps it a minute) and not
        // on the way elsewhere, where nobody answers; not one the map already
        // holds, picked before the planet first read it
        if frame.in_region
            && let Some(region) = self.lookup.take()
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
                    // pending, or to be asked again later
                    Err(false) => {}
                }
            }
        }
    }

    /// The part of the grid spread over the globe: around the land, made
    /// again when it grows. The places are on it: every region known is land
    /// (`serve`).
    fn update_spread(&mut self) {
        if self.land.count() != self.spread_land {
            self.spread_land = self.land.count();
            let spread = Spread::around(self.land.squares());
            // the map up close stays where it is
            if self.light > 0.0 && spread != self.spread {
                self.view.respread(&self.spread, &spread);
            }
            self.spread = spread;
        }
    }

    /// The map's tiles for the next frame, each frame after `serve`; none is
    /// held once the planet is no longer drawn.
    pub fn serve_ground(&mut self, ctx: &egui::Context, tiles: &mut crate::ui::map_tiles::MapTiles, drawn: bool) {
        if drawn {
            self.ground.serve(ctx, tiles, self.made_up);
        } else {
            self.ground = ground::Ground::default();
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

    /// The whole planet again, from however close its map was seen.
    pub fn zoom_out(&mut self) {
        if self.light > 0.0 {
            // the wheel's steps back to zoom 1 (`View::wheel`)
            self.zooming = Some((-150.0 * self.view.zoom.log2(), DVec2::ZERO));
        }
    }

    /// "Show on Earth": the listed places are drawn (destinations and
    /// events), and the globe turns to the first one whose region is known.
    pub fn reveal(&mut self) {
        self.zoom_out();
        self.show_destinations = true;
        self.show_events = true;
        self.map_asked_at = None;
        self.selected = None;
        self.turn_to_list = true;
    }

    /// The layer pills and the count of the places on the map.
    pub fn layers(&mut self, ui: &mut egui::Ui, p: &Palette, list: &[&Place]) {
        let before = (self.show_destinations, self.show_events, self.show_crowds);
        ui.horizontal(|ui| {
            const GAP: f32 = 6.0;
            ui.spacing_mut().item_spacing.x = GAP;
            let pills = [
                (
                    "sparkles-filled",
                    aurora_i18n::tr!("planet-destinations"),
                    None,
                    &mut self.show_destinations,
                ),
                (
                    "calendar-event-filled",
                    aurora_i18n::tr!("planet-events"),
                    None,
                    &mut self.show_events,
                ),
                (
                    "users",
                    aurora_i18n::tr!("planet-crowds"),
                    Some(aurora_i18n::tr!("planet-crowds-tip")),
                    &mut self.show_crowds,
                ),
            ];
            // their icons alone where their names would run on over the card
            // beside the globe (a larger text, a narrow window)
            let width: f32 = pills
                .iter()
                .map(|(icon, name, ..)| widgets::pills::filter_pill_width(ui, icon, name) + GAP)
                .sum();
            let named = width - GAP <= ui.available_width();
            for (icon, name, tip, on) in pills {
                let mut pill = widgets::filter_pill(ui, p, icon, if named { name } else { "" }, *on);
                if !named {
                    pill = pill.on_hover_text(name);
                }
                if let Some(tip) = tip {
                    pill = pill.on_hover_text(tip);
                }
                if pill.clicked() {
                    *on = !*on;
                }
            }
            let known = list.iter().filter(|pl| self.grid_of(pl).is_some()).count();
            ui.add_space(6.0);
            // the numbers alone where the words would run on over that card
            let count = aurora_i18n::tr!("planet-on-map", known = known as i64, total = list.len() as i64);
            let numbers = format!("{known} / {}", list.len());
            let room = ui.available_width();
            let fits = |text: &str| {
                let font = FontId::proportional(11.5);
                ui.painter().layout_no_wrap(text.to_owned(), font, p.muted).size().x <= room
            };
            if let Some(text) = [&count, &numbers].into_iter().find(|text| fits(text)) {
                let mut label = ui.label(RichText::new(text).size(11.5).color(p.muted));
                if *text == numbers {
                    label = label.on_hover_text(&count);
                }
                label.on_hover_text(aurora_i18n::tr!("planet-lookup-tip"));
            }
        });
        if before != (self.show_destinations, self.show_events, self.show_crowds) {
            // the user's click shows at once
            self.map_asked_at = None;
        }
    }

    /// Whether the layers show a place of the guide: its events, or the
    /// other places.
    fn layer_on(&self, event: bool) -> bool {
        if event { self.show_events } else { self.show_destinations }
    }

    /// The map for the shader, made again (off the frame, and not at every
    /// place that comes in) when the land, the spread, the layers or their
    /// people changed. `shown`: the places of the layers that are on, lit up
    /// next to the `busiest` place of the whole list.
    fn update_map(&mut self, ctx: &egui::Context, shown: &[&Place], busiest: u32, now: Instant) {
        use std::hash::{Hash, Hasher};
        if let Some(rx) = &self.building
            && let Ok((key, rgba)) = rx.try_recv()
        {
            self.building = None;
            self.map = Some((
                key,
                Arc::new(aurora_render::planet::Image {
                    size: [MAP_W as u32, MAP_H as u32],
                    rgba: rgba.into(),
                }),
            ));
        }
        let spread = self.spread;
        let mut heat: Vec<Heat> = shown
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
        self.show_crowds.then_some(self.crowds_key).hash(&mut h);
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
        let crowds = self.show_crowds.then(|| self.crowds.clone());
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.building = Some(rx);
        rayon::spawn(move || {
            heat.extend(crowds.iter().flat_map(|c| crowd_heat(&spread, c)));
            let _ = tx.send((key, planet::build_map(&land, &spread, &heat)));
        });
    }

    /// The planet: the night sky over `rect` and the globe the GPU draws in
    /// `globe_area`, or the grid's map up close, dragged and zoomed over the
    /// whole height; then its rings, ticks, markers and labels.
    pub fn globe(&mut self, ui: &mut egui::Ui, p: &Palette, categories: &[Category], list: &[&Place], rect: Rect, globe_area: Rect) {
        let now = Instant::now();
        self.drawn = true;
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
        self.update_spread();
        let spread = self.spread;
        let c = globe_area.center();
        let window = Window {
            radius: (planet::globe_radius(globe_area.width().min(globe_area.height()) * 1.1) as f64).max(1.0),
            reach: [rect.left_top(), rect.right_top(), rect.left_bottom(), rect.right_bottom()]
                .map(|corner| corner.distance(c) as f64)
                .into_iter()
                .fold(1.0, f64::max),
            map: self.map_shows,
        };
        self.view.fit(&spread, window);
        let lens = Lens::new(self.view, spread, window);
        let from_middle = |at: Pos2| DVec2::new((at.x - c.x) as f64, (at.y - c.y) as f64);
        // up to the cards beside the globe, and over the whole height: the
        // map up close lies there too
        let within = Rect::from_x_y_ranges(globe_area.x_range().expand(MARGIN), rect.y_range()).intersect(rect);
        let resp = ui.interact(within, egui::Id::unique("destinations_planet_globe"), Sense::click_and_drag());
        if resp.drag_started() {
            self.zooming = None;
            // on the map a drag holds what is under the pointer; the globe
            // is spun
            let from = ui.input(|i| i.pointer.press_origin()).filter(|_| lens.light > 0.0);
            self.held = from.and_then(|at| lens.hold(from_middle(at)));
        }
        if resp.dragged() {
            let follows = match (self.held, resp.interact_pointer_pos()) {
                (Some(g), Some(at)) => self.view.grab(g, from_middle(at), &spread, window),
                _ => false,
            };
            if !follows {
                // spun, also on from where it could not follow any more
                self.held = None;
                let d = resp.drag_delta();
                self.view.drag(d.x as f64, d.y as f64);
            }
        }
        if resp.drag_stopped() && self.held.take().is_none() && !still {
            let v = ui.input(|i| i.pointer.velocity());
            self.view.fling(v.x as f64, v.y as f64);
        }
        let hover = resp.hover_pos();
        if let Some(at) = hover {
            let points = ui.input(|i| i.smooth_scroll_delta.y) as f64;
            self.view.wheel(points, from_middle(at), &spread, window);
        }
        if resp.double_clicked() {
            // the whole planet again; on the map, closer, as the wheel would
            match hover.filter(|_| lens.light > 0.0) {
                Some(at) => self.zooming = Some((150.0, from_middle(at))),
                None => self.view.reset(),
            }
        }
        if let Some((left, at)) = self.zooming.take() {
            let last = still || left.abs() < 1.0;
            let step = if last { left } else { left * (1.0 - (-10.0 * dt).exp()) };
            self.view.wheel(step, at, &spread, window);
            self.zooming = (!last).then_some((left - step, at));
        }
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
        let moving = self.view.tick(dt, still, lens.light <= 0.0) || self.zooming.is_some();
        // the places of the layers that are on, with whether each is an event
        let event_slugs = events(categories);
        let (shown, is_event): (Vec<&Place>, Vec<bool>) = list
            .iter()
            .map(|&pl| (pl, event_slugs.contains(pl.slug.as_str())))
            .filter(|&(_, event)| self.layer_on(event))
            .unzip();
        let busiest = list.iter().map(|p| p.population).max().unwrap_or(0);
        self.update_map(ui.ctx(), &shown, busiest, now);
        let view = self.view;
        let lens = Lens::new(view, spread, window);
        let light = lens.light as f32;
        self.light = light;
        let r = lens.radius as f32;
        let painter = ui.painter_at(rect);
        // the sky and the planet itself, until the map hides them
        if light < 1.0 {
            painter.rect_filled(rect, 0.0, DEEP_SPACE);
            if lens.radius < window.reach {
                self.paint_sky(&painter, rect, globe_area, window.radius as f32);
            }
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
                        heat: self.show_destinations || self.show_events || self.show_crowds,
                        glow: 1.0,
                        motion: !still,
                    },
                );
            }
        }
        // the grid's map, loaded where the view stays: not what flies past on
        // the way to a place
        let arriving = view.target.is_none_or(|(lon, tilt)| {
            let (gx, gy) = spread.grid_of(tilt, lon);
            let (at, facing) = lens.at(DVec2::new(gx, gy));
            facing > 0.0 && at.length() < window.reach
        });
        self.ground.paint(&painter, rect, c, &lens, arriving, still);
        let at = |gx: f64, gy: f64| {
            let (q, facing) = lens.at(DVec2::new(gx, gy));
            (Pos2::new(c.x + q.x as f32, c.y + q.y as f32), facing as f32)
        };
        if light < 1.0 {
            let mut fading = painter.clone();
            fading.multiply_opacity(1.0 - light);
            rings(&fading, c, r, time);
        }
        // the live crowds: the planet's own picture has them, the map gets
        // them here
        if self.show_crowds && light > 0.0 {
            let most = self.crowds.iter().map(|c| c.2).max().unwrap_or(0);
            for &(gx, gy, people) in self.crowds.iter() {
                let (pt, facing) = at(gx as f64 + 0.5, gy as f64 + 0.5);
                if facing < 0.05 || !rect.expand(40.0).contains(pt) {
                    continue;
                }
                let v = planet::heat_value(people, most) as f32;
                let size = (lens.scale as f32 * 0.6).clamp(7.0, 40.0) * (0.6 + 0.4 * v);
                for (share, a) in [(1.0, 0.16), (0.65, 0.2), (0.35, 0.35)] {
                    painter.circle_filled(pt, size * share, alpha(activity(v), a * light));
                }
            }
        }
        // the agent
        if let Some((gx, gy)) = self.me {
            let (pt, z) = at(gx, gy);
            if z > 0.0 {
                painter.circle_filled(pt, 9.0, alpha(p.success, 0.25));
                painter.circle_filled(pt, 4.0, p.success);
            }
        }
        // the places: a hot core in layers of glow, rings spreading from the
        // busy ones, side by side when one region holds several
        self.marks.clear();
        let mut chosen_at = None;
        let mut hovered_at = None;
        let mut in_region: HashMap<String, Vec<Pos2>> = HashMap::new();
        for (place, event) in shown.into_iter().zip(is_event) {
            let Some((gx, gy)) = self.grid_of(place) else { continue };
            let (mut pt, z) = at(gx, gy);
            if z < 0.05 {
                continue;
            }
            // those too near to tell apart; the map up close has each in its
            // own place
            let others = in_region.entry(place.region.trim().to_lowercase()).or_default();
            let n = others.iter().filter(|other| other.distance(pt) < 12.0).count() as f32;
            others.push(pt);
            if n > 0.0 {
                pt += Vec2::angled(n * 2.399_963) * 9.0 * n.sqrt();
            }
            if !rect.expand(80.0).contains(pt) {
                continue;
            }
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
            if light > 0.0 {
                // set off from the bright map
                painter.circle_filled(pt, core + 2.5, alpha(SPACE, 0.7 * light));
                painter.circle_filled(pt, core + 1.0, alpha(color, light));
            }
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
                p,
                pt + if strong { Vec2::new(8.0, -26.0) } else { Vec2::ZERO },
                &name,
                color,
                light,
            );
        }
        // the legend, where there is room for it under the globe (not in the
        // narrow window)
        let under = globe_area.expand2(Vec2::new(0.0, 44.0));
        if rect.contains_rect(under) {
            legend(ui, p, under, light);
        }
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
                // the globe turns to it; the map stays under the pointer
                self.autofocus = light < 1.0;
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

    /// The night sky behind the globe (the world map's: the real stars and
    /// the Milky Way), and the region's moon beside it. It turns with the
    /// user's drags (`View::sky`).
    fn paint_sky(&mut self, painter: &egui::Painter, rect: Rect, globe_area: Rect, radius: f32) {
        let (lon, tilt) = self.view.sky;
        let turn = Quat::from_rotation_x(tilt.to_radians() as f32) * Quat::from_rotation_y(-lon.to_radians() as f32);
        self.sky.paint(painter, rect, &turn, None);
        let (at, size) = moon_at(globe_area, radius);
        let moon = sky::direction(rect, at);
        self.sky.paint_moon(painter, rect, &turn, moon, size);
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
            let (go, details) = (aurora_i18n::tr!("common-teleport-3"), aurora_i18n::tr!("planet-details"));
            // "Details" as wide as its name and Teleport the rest, or one
            // under the other where a large text leaves no room for both
            let details_w = widgets::action_button_fit(ui, "info-circle-filled", details).max(90.0);
            let beside = widgets::action_button_fit(ui, "location-filled", go) + 6.0 + details_w <= width;
            let (go_w, details_w) = if beside {
                (width - 6.0 - details_w, details_w)
            } else {
                (width, width)
            };
            let direction = if beside {
                egui::Direction::LeftToRight
            } else {
                egui::Direction::TopDown
            };
            ui.with_layout(egui::Layout::from_main_dir_and_cross_align(direction, egui::Align::Min), |ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(6.0);
                let (primary, flat) = (widgets::ActionKind::Primary, widgets::ActionKind::Flat);
                let size = Vec2::new(go_w, 32.0);
                let allowed = super::may_teleport(ui.ctx());
                if widgets::action_button_if(ui, p, "location-filled", go, primary, size, allowed).clicked() {
                    teleport(ui.ctx(), place);
                }
                let size = Vec2::new(details_w, 32.0);
                if widgets::action_button(ui, p, "info-circle-filled", details, flat, size).clicked() {
                    action = Some(PlanetAction::Details(place.slug.clone()));
                }
            });
            ui.add_space(6.0);
            let map = ui.add_enabled_ui(!place.region.trim().is_empty(), |ui| {
                widgets::action_button(
                    ui,
                    p,
                    "map",
                    aurora_i18n::tr!("common-legacy-map"),
                    widgets::ActionKind::Flat,
                    Vec2::new(width, 32.0),
                )
            });
            if map.inner.clicked() {
                super::show_on_map(ui.ctx(), place);
            }
        }
        ui.add_space(10.0);
        let (title, rows) = match heading {
            Some(title) => (title, list.len()),
            None => (aurora_i18n::tr!("planet-busiest"), BUSIEST),
        };
        let mut picked = None;
        // the title and the names keep to the card: a long one is cut, a name
        // whole on hover
        crate::ui::menu::fixed_width(ui, width, |ui| {
            crate::ui::menu::heading(ui, p, title);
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
        let note = |text: &str| egui::Label::new(RichText::new(text).size(11.0).color(p.muted_dim)).wrap();
        if self.map_shows {
            ui.add(note(aurora_i18n::tr!("planet-note-zoom")));
        }
        ui.add(note(aurora_i18n::tr!("planet-note")));
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::map_tiles::MapTiles;
    use crate::world::worldmap::{SimInfo, WorldMap};

    const ADULT: AgentAccess = AgentAccess { max: 42, preferred: 42 };

    /// What the app says of a frame of the demo.
    fn frame() -> Frame<'static> {
        Frame {
            grid: "test",
            keep: false,
            map_drawn: false,
            in_region: true,
            me: None,
            access: ADULT,
            map_allowed: true,
            bodies: Default::default(),
            moon: None,
            now: Instant::now(),
        }
    }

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
        // chosen while the planet is open: its crowds go, and come back
        let mut ui = PlanetUi::default();
        ui.land_read = true;
        ui.tiles_done = ui.tiles.len();
        for (access, crowd) in [(adult, Some(7)), (general, None), (adult, Some(7))] {
            let frame = Frame { access, ..frame() };
            ui.serve(&mut map, &Squares::default(), &mut MapTiles::new(), &frame, true);
            assert_eq!(ui.regions["night"].2, crowd);
        }
    }

    #[test]
    fn new_people_show_with_as_many_regions_and_a_picked_place_is_asked_once() {
        let none = Squares::default();
        let mut ui = PlanetUi::default();
        ui.land_read = true;
        ui.tiles_done = ui.tiles.len();
        let mut map = WorldMap::default();
        let mut tiles = MapTiles::new();
        map.sims.insert((1, 1), sim("Calm", 13));
        map.agents.insert((1, 1), vec![(300, 300, 2)]);
        ui.serve(&mut map, &none, &mut tiles, &frame(), true);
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
        ui.serve(&mut map, &none, &mut tiles, &frame(), true);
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
        let away = Frame {
            in_region: false,
            ..frame()
        };
        ui.serve(&mut map, &none, &mut tiles, &away, true);
        assert!(map.take_commands().is_empty(), "between two regions it waits");
        ui.serve(&mut map, &none, &mut tiles, &frame(), true);
        ui.serve(&mut map, &none, &mut tiles, &frame(), true);
        let asked = map.take_commands();
        assert!(matches!(asked.as_slice(), [aurora_net::NetCommand::MapNameRequest { name }] if name == "faraway"));
        // picked from a list before the planet read the map: nothing asked
        // for a region the map holds
        let mut fresh = PlanetUi {
            land_read: true,
            tiles_done: ui.tiles.len(),
            ..PlanetUi::default()
        };
        fresh.pick(&Place {
            region: "Calm".into(),
            ..place.clone()
        });
        fresh.serve(&mut map, &none, &mut tiles, &frame(), true);
        assert!(map.take_commands().is_empty());
        // nor for one found earlier: it is drawn where it was, with no crowd,
        // and where the map says once it has it
        let mut found = Squares::default();
        found.revision = 1;
        found.by_name.insert("faraway".into(), (7, 8));
        found.by_name.insert("calm".into(), (9, 9));
        fresh.pick(&place);
        fresh.serve(&mut map, &found, &mut tiles, &frame(), true);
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
            ui.update_map(&ctx, &[], 0, t0 + Duration::from_millis(250) * quarter);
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
        ui.set_grid("agni", false);
        assert!(ui.land.count() > 0, "the first grid keeps the land already given");
        ui.regions.insert("ahern".into(), (1, 1, None));
        ui.land.mark_region(1000, 1000);
        ui.set_grid("agni", false);
        assert!(!ui.regions.is_empty(), "the same grid keeps what it holds");
        ui.set_grid("aditi", false);
        assert!(
            ui.regions.is_empty() && ui.land.count() == 0 && !ui.land_read,
            "another grid starts afresh"
        );
    }

    /// The land is read and written on its file's save thread. What is found
    /// while the file is read stays, and nothing is written before; a region
    /// learnt once every tile was looked at is kept as well, the planet
    /// closed or not.
    #[test]
    fn the_land_is_kept_off_the_frame_whenever_it_grows() {
        const GRID: &str = "planet-land-test";
        const OTHER: &str = "planet-land-test-other";
        for grid in [GRID, OTHER] {
            let _ = std::fs::remove_file(land_file(grid));
        }
        let t0 = Instant::now();
        let mut map = WorldMap::default();
        let mut tiles = MapTiles::new();
        let mut serve = |ui: &mut PlanetUi, map: &mut WorldMap, second: u64, drawn: bool| {
            let frame = Frame {
                keep: true,
                now: t0 + Duration::from_secs(second),
                ..frame()
            };
            ui.serve(map, &Squares::default(), &mut tiles, &frame, drawn);
        };
        let opened = || {
            let mut ui = PlanetUi::default();
            ui.tiles_done = ui.tiles.len();
            ui.set_grid(GRID, true);
            ui
        };
        // the cells in the file, once its thread is done with it
        let kept = |grid: &str| {
            let file = land_file(grid);
            assert!(crate::saves::wait_for(&file, crate::saves::BEFORE_READ));
            let bytes = std::fs::read(&file).ok()?;
            Some(Land::from_bytes(&bytes).expect("a land").count())
        };
        let mut ui = opened();
        map.sims.insert((1000, 1000), sim("Calm", 13));
        serve(&mut ui, &mut map, 0, true);
        assert_eq!((ui.land.count(), kept(GRID)), (1, None), "nothing written before it was read");
        serve(&mut ui, &mut map, 1, true);
        assert!(ui.land_read && ui.reading.is_none());
        serve(&mut ui, &mut map, 2, true);
        assert_eq!(kept(GRID), Some(1));
        // every tile is done: another region is kept, a few seconds later
        map.sims.insert((1200, 900), sim("Night", 42));
        serve(&mut ui, &mut map, 3, true);
        assert_eq!(ui.land.count(), 2);
        serve(&mut ui, &mut map, 4, false);
        assert_eq!(kept(GRID), Some(1));
        serve(&mut ui, &mut map, 7, false);
        assert_eq!(kept(GRID), Some(2));
        // the next start, with land found before the file is read
        let mut next = opened();
        next.land.mark_region(700, 700);
        let mut unknown = WorldMap::default();
        serve(&mut next, &mut unknown, 10, true);
        assert_eq!(kept(GRID), Some(2));
        serve(&mut next, &mut unknown, 11, true);
        assert_eq!((next.land.count(), next.land_saved), (3, 2));
        // another grid: this one's land is written first
        next.set_grid(OTHER, true);
        assert_eq!((next.land.count(), kept(GRID), kept(OTHER)), (0, Some(3), None));
        // the demo's made-up land is never kept
        let mut demo = PlanetUi::default();
        demo.demo_land(vec![(10, 10)]);
        demo.set_grid(OTHER, false);
        serve(&mut demo, &mut unknown, 20, true);
        assert_eq!((demo.land.count(), kept(OTHER)), (1, None));
        for grid in [GRID, OTHER] {
            let _ = std::fs::remove_file(land_file(grid));
        }
    }

    fn place(slug: &str, region: &str, population: u32) -> Place {
        Place {
            slug: slug.into(),
            name: slug.into(),
            description: String::new(),
            region: region.into(),
            pos: glam::Vec3::new(128.0, 128.0, 20.0),
            rating: 13,
            population,
            published: String::new(),
            until: None,
            card: None,
            photo: None,
        }
    }

    fn category(key: &str, place: Place) -> Category {
        Category {
            key: key.into(),
            name: key.into(),
            places: vec![place],
            feed: crate::destination_guide::Feed::Ready,
        }
    }

    const SCREEN: Rect = Rect {
        min: Pos2::ZERO,
        max: Pos2::new(900.0, 600.0),
    };

    /// A context with the viewer's fonts and style.
    fn styled() -> (egui::Context, Palette) {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        crate::ui::fonts::apply(&ctx, crate::ui::fonts::DEFAULT);
        (ctx, theme.skin_palette())
    }

    /// A frame of the planet, its layers over it. Every mesh in it has
    /// triangles: egui-wgpu panics on one without.
    fn draw(ctx: &egui::Context, p: &Palette, ui: &mut PlanetUi, categories: &[Category], events: Vec<egui::Event>) -> egui::FullOutput {
        let list: Vec<&Place> = categories.iter().flat_map(|c| &c.places).collect();
        let input = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        let out = ctx.run_ui(input, |u| {
            ui.globe(u, p, categories, &list, SCREEN, SCREEN.shrink(60.0));
            let pills = Rect::from_min_size(Pos2::new(10.0, 4.0), Vec2::new(880.0, 32.0));
            ui.layers(&mut u.new_child(egui::UiBuilder::new().max_rect(pills)), p, &list);
        });
        let out = crate::ui::login::test_output(out);
        for primitive in ctx.tessellate(out.shapes.clone(), out.pixels_per_point) {
            if let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive {
                assert!(!mesh.indices.is_empty(), "at zoom {}", ui.view.zoom);
            }
        }
        out
    }

    /// The pointer goes to `pos`, the button pressed or let go there.
    fn button(pos: Pos2, pressed: bool) -> Vec<egui::Event> {
        let button = egui::Event::PointerButton {
            pos,
            pressed,
            button: egui::PointerButton::Primary,
            modifiers: Default::default(),
        };
        vec![egui::Event::PointerMoved(pos), button]
    }

    /// The heat is that of the layers that are on, like the markers: the
    /// guide's places, its events, and with "Live crowds" the people the map
    /// counted. A click on a pill shows at once.
    #[test]
    fn each_layer_lights_up_its_own() {
        fn find(shape: &egui::Shape, label: &str) -> Option<Pos2> {
            match shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos + t.galley.size() * 0.5),
                egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| find(s, label)),
                _ => None,
            }
        }
        let (ctx, p) = styled();
        let categories = [
            category("nature", place("garden", "Garden", 40)),
            category(EVENTS, place("concert", "Concert", 40)),
        ];
        let mut ui = PlanetUi::default();
        ui.land_read = true;
        ui.tiles_done = ui.tiles.len();
        let mut map = WorldMap::default();
        let squares = [(960, 1000), (1000, 1000), (1040, 1000)];
        for (at, name) in squares.into_iter().zip(["Garden", "Concert", "Crowd"]) {
            map.sims.insert(at, sim(name, 13));
        }
        map.agents.insert(squares[2], vec![(squares[2].0 * 256, squares[2].1 * 256, 50)]);
        ui.serve(&mut map, &Squares::default(), &mut MapTiles::new(), &frame(), true);

        let draw = |ui: &mut PlanetUi, events| draw(&ctx, &p, ui, &categories, events);
        let click = |ui: &mut PlanetUi, label: &str| {
            let out = draw(ui, Vec::new());
            let pos = out.shapes.iter().find_map(|s| find(&s.shape, label)).expect("the pill");
            for pressed in [true, false] {
                draw(ui, button(pos, pressed));
            }
        };
        // whether the garden, the concert and the crowd are lit up on the
        // map of the layers as they are now
        let lit = |ui: &mut PlanetUi| {
            draw(ui, Vec::new());
            let asked = ui.building.as_ref().expect("a new map, asked at once").clone();
            while asked.is_empty() {
                std::thread::sleep(Duration::from_millis(2));
            }
            draw(ui, Vec::new());
            let (_, map) = ui.map.as_ref().expect("the map");
            squares.map(|(gx, gy)| {
                let (lat, lon) = ui.spread.lat_lon(gx as f64 + 0.5, gy as f64 + 0.5);
                let x = ((lon + 180.0) / 360.0 * MAP_W as f64) as usize;
                let y = ((90.0 - lat) / 180.0 * MAP_H as f64) as usize;
                map.rgba[(y * MAP_W + x) * 4 + 2] > 60
            })
        };
        let (destinations, events, crowds) = (
            aurora_i18n::tr!("planet-destinations"),
            aurora_i18n::tr!("planet-events"),
            aurora_i18n::tr!("planet-crowds"),
        );
        assert_eq!(lit(&mut ui), [true, true, false]);
        click(&mut ui, events);
        assert_eq!(lit(&mut ui), [true, false, false]);
        click(&mut ui, crowds);
        assert_eq!(lit(&mut ui), [true, false, true]);
        click(&mut ui, destinations);
        assert_eq!(lit(&mut ui), [false, false, true]);
        // nobody is there any more
        map.agents.clear();
        ui.serve(&mut map, &Squares::default(), &mut MapTiles::new(), &frame(), true);
        ui.map_asked_at = None;
        assert_eq!(lit(&mut ui), [false; 3]);
        click(&mut ui, events);
        assert_eq!(lit(&mut ui), [false, true, false]);
    }

    /// Zoomed in, the planet is the grid's map: each place on its square,
    /// taken along by a drag; a click picks one where it is, a pick in a
    /// list goes there. Where the world map may not show it stays a globe.
    #[test]
    fn the_planet_opens_into_the_map_where_it_may_show() {
        let (ctx, p) = styled();
        // Reduce motion: a picked place is turned to at once
        ctx.all_styles_mut(|s| s.animation_time = 0.0);
        let categories = [
            category("nature", place("garden", "Garden", 40)),
            category(EVENTS, place("concert", "Concert", 40)),
        ];
        let (garden, concert) = (&categories[0].places[0], &categories[1].places[0]);
        let mut map = WorldMap::default();
        map.sims.insert((960, 1000), sim("Garden", 13));
        map.sims.insert((962, 1001), sim("Concert", 13));
        let mut ui = PlanetUi::default();
        // the demo's planet, whose map is made up
        ui.demo_land(Vec::new());
        let serve = |ui: &mut PlanetUi, map: &mut WorldMap, map_allowed: bool| {
            let frame = Frame { map_allowed, ..frame() };
            ui.serve(map, &Squares::default(), &mut MapTiles::new(), &frame, true);
        };
        serve(&mut ui, &mut map, true);
        let draw = |ui: &mut PlanetUi, events| _ = draw(&ctx, &p, ui, &categories, events);
        let at = |ui: &PlanetUi, slug: &str| ui.marks.iter().find(|m| m.2 == slug).map(|m| m.0);
        ui.pick(garden);
        draw(&mut ui, Vec::new());
        assert_eq!(ui.light(), 0.0, "the whole planet");
        // the closest zoom: a region is 512 points large
        ui.view.zoom = 1e9;
        draw(&mut ui, Vec::new());
        assert_eq!(ui.light(), 1.0);
        let middle = SCREEN.center();
        assert!(at(&ui, "garden").expect("in view").distance(middle) < 0.1);
        // four regions wide: the concert is two to the east, one to the north
        ui.view.zoom *= 0.25;
        draw(&mut ui, Vec::new());
        let there = middle + Vec2::new(256.0, -128.0);
        assert!(at(&ui, "concert").expect("in view").distance(there) < 0.1);
        // a drag takes the map along
        let by = Vec2::new(-90.0, 60.0);
        draw(&mut ui, button(middle, true));
        for part in [0.3, 0.7, 1.0] {
            draw(&mut ui, vec![egui::Event::PointerMoved(middle + by * part)]);
        }
        draw(&mut ui, button(middle + by, false));
        assert!(at(&ui, "garden").expect("in view").distance(middle + by) < 0.1);
        // a click on a place picks it, and the map stays
        let view = ui.view;
        for pressed in [true, false] {
            draw(&mut ui, button(there + by, pressed));
        }
        draw(&mut ui, Vec::new());
        assert_eq!(ui.selected.as_deref(), Some("concert"));
        assert_eq!((ui.view.lon0, ui.view.tilt, ui.view.zoom), (view.lon0, view.tilt, view.zoom));
        // picked in a list, it comes to the middle
        ui.pick(concert);
        draw(&mut ui, Vec::new());
        assert!(at(&ui, "concert").expect("in view").distance(middle) < 0.1);
        // two clicks go closer, as a map does, also before it is flat
        for zoom in [view.zoom, 4.0] {
            ui.view.zoom = zoom;
            // (apart from the clicks before)
            for _ in 0..60 {
                draw(&mut ui, Vec::new());
            }
            assert_eq!(ui.light(), 1.0);
            for pressed in [true, false, true, false] {
                draw(&mut ui, button(middle + Vec2::new(0.0, 150.0), pressed));
            }
            assert!((ui.view.zoom / zoom - 2.0).abs() < 1e-6, "{} from {zoom}", ui.view.zoom);
        }
        // the wheel over the strip under the globe, which the map fills too
        let zoom = ui.view.zoom;
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: Vec2::new(0.0, 1.0),
            phase: egui::TouchPhase::Move,
            modifiers: Default::default(),
            source: egui::MouseWheelSource::Wheel,
        };
        draw(
            &mut ui,
            vec![egui::Event::PointerMoved(Pos2::new(middle.x, SCREEN.bottom() - 20.0)), wheel],
        );
        for _ in 0..30 {
            draw(&mut ui, Vec::new());
        }
        assert!(ui.view.zoom > zoom * 1.05, "{} from {zoom}", ui.view.zoom);
        // "Show on Earth" shows the planet, whole
        ui.reveal();
        draw(&mut ui, Vec::new());
        assert!((ui.view.zoom - 1.0).abs() < 1e-6 && ui.light() == 0.0, "{}", ui.view.zoom);
        // the lit globe follows a drag as far as it can, then it is spun on
        ui.pick(garden);
        ui.view.zoom = 2.2;
        draw(&mut ui, Vec::new());
        assert!(ui.light() > 0.0 && ui.light() < 1.0);
        draw(&mut ui, button(middle, true));
        let mut turned = 0.0;
        for step in 1..=80 {
            let before = ui.view.lon0;
            draw(
                &mut ui,
                vec![egui::Event::PointerMoved(middle + Vec2::new(step as f32 * 10.0, 0.0))],
            );
            let by = (before - ui.view.lon0 + 540.0).rem_euclid(360.0) - 180.0;
            assert!((-1e-6..8.0).contains(&by), "{by} at step {step}");
            turned += by;
        }
        assert!(ui.held.is_none() && turned > 90.0, "{turned}");
        draw(&mut ui, button(middle + Vec2::new(800.0, 0.0), false));
        ui.view.zoom = 50.0;
        draw(&mut ui, Vec::new());
        assert_eq!(ui.light(), 1.0);
        // RLVa @showworldmap
        serve(&mut ui, &mut map, false);
        draw(&mut ui, Vec::new());
        assert_eq!(ui.light(), 0.0);
        assert!(ui.view.zoom <= 4.0);
    }

    /// Beside the whole globe, in the window, short of the card at its
    /// right, in the widened window, the narrow one and a low one.
    #[test]
    fn the_moon_stands_beside_the_globe() {
        for (w, h) in [(568.0, 542.0), (340.0, 340.0), (340.0, 250.0), (900.0, 700.0)] {
            let area = Rect::from_min_size(Pos2::new(244.0, 46.0), Vec2::new(w, h));
            let radius = planet::globe_radius(w.min(h) * 1.1);
            let (at, size) = moon_at(area, radius);
            assert!(area.contains_rect(Rect::from_center_size(at, Vec2::splat(size))), "{w} x {h}");
            assert!(at.distance(area.center()) > radius + size * 0.5, "{w} x {h}");
        }
    }

    #[test]
    fn the_busiest_regions_are_the_crowds() {
        let most = MAX_CROWDS as u32 + 100;
        let mut regions: HashMap<String, (u32, u32, Option<u32>)> =
            (0..most).map(|i| (format!("region {i}"), (i, 7, Some(1 + i)))).collect();
        // one the account may not see the people of
        regions.insert("hidden".into(), (5000, 5000, None));
        let busiest = crowds(&regions);
        assert_eq!((busiest.len(), busiest[0]), (MAX_CROWDS, (100, 7, 101)));
        let heat: Vec<Heat> = crowd_heat(&Spread::default(), &[(1000, 1000, 1), (1001, 1000, 60)]).collect();
        assert!(heat[0].value > 0.0 && heat[0].value < 0.5, "{heat:?}");
        assert_eq!(heat[1].value, 1.0);
        assert_eq!(crowd_heat(&Spread::default(), &[]).count(), 0);
    }

    /// Clear on a glass skin; the shared, solid surface without glass and in
    /// high contrast.
    #[test]
    fn the_cards_are_solid_without_glass() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let glass = theme.skin_palette();
        assert!(glass.panel_alpha < 255 && card_frame(&ctx, &glass, 0.0).fill.a() < 128);
        assert!(
            card_frame(&ctx, &glass, 1.0).fill.a() > 180,
            "the bright map does not show through the text"
        );
        let solid = Palette { panel_alpha: 255, ..glass };
        for p in [solid, crate::high_contrast::palette()] {
            let (card, shared) = (card_frame(&ctx, &p, 1.0), widgets::overlay_frame(&ctx, &p));
            assert_eq!(card.fill.a(), 255);
            assert_eq!((card.fill, card.stroke, card.shadow), (shared.fill, shared.stroke, shared.shadow));
        }
    }
}
