// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloatercreatelandmark.cpp, newview/llfloatercreatelandmark.h,
//   newview/llfloatersearch.cpp, newview/llfloatersearch.h
//     Copyright (C) 2011-2021, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// Discover's typo-tolerant search, best match and planet page: ported from
// MCD Next (MCDSLCore/src/destinations.cpp,
// MCDUnreal/Source/MCDNext/MCDDestinations.cpp: PageResults, PagePlanet),
// Copyright (C) 2026 novamcdowell (McDowells), contributed by the author under
// GPL-3.0-or-later.
// See NOTICE.md.

//! Aurora's Destinations window (Preferences › Aurora › Destinations): the
//! Destination Guide's places drawn by the viewer, from the feed the guide's
//! page reads (`destination_guide.rs`). It opens compact (search, category
//! chips, G / M / A, order, one list whose rows open in place) and widens
//! into a rail of categories, a grid of cards and a preview, like Aurora's
//! Places.
//!
//! Every action is one the guide's page or the viewer already offers: a
//! teleport goes the way of the page's `secondlife:///app/teleport/` links
//! (the web view's `clicked_link_action`, with the teleport confirmation),
//! the map, About Land and the SLurl as for any place link. A landmark is
//! made where the agent stands (LLFloaterCreateLandmark, no place of one's
//! choice in the protocol): its two buttons wait until the agent is in the
//! place's region.
//!
//! The lists are built again only when the guide, the filters, the order or
//! the teleport history change; a frame only draws them, and asks for the
//! pictures of the rows and cards on screen.

use crate::destination_guide::{self as guide, Category, DestinationGuide, Load, Place};
use crate::place_search::regions::KeptRegions;
use crate::theme::Palette;
use crate::ui::context::{CtxAction, request, request as request_ctx};
use crate::ui::menu;
use crate::ui::place_card::{self, Extras, Row, RowSize, Thumb};
use crate::ui::widgets::{self, ActionKind};
use crate::world::tphistory::HistoryItem;
use aurora_net::search::AgentAccess;
use egui::{Color32, FontId, Pos2, Rect, RichText, Sense, Vec2};
use std::collections::{HashMap, HashSet};
use std::time::Instant;

/// The mockup's compact window, and its widened one.
pub const COMPACT_SIZE: Vec2 = Vec2::new(440.0, 680.0);
pub const WIDE_SIZE: Vec2 = Vec2::new(1120.0, 720.0);
pub const MIN_SIZE: Vec2 = Vec2::new(360.0, 420.0);
/// From this body width the window lays out its rail, cards and preview.
pub const WIDE: f32 = 860.0;
const RAIL_W: f32 = 200.0;
const PANEL_W: f32 = 340.0;
const TOOLBAR_H: f32 = 52.0;
const COLUMNS: usize = 3;
const CARD_GAP: f32 = 10.0;
const SAME_CATEGORY: usize = 3;

/// What the window needs of the viewer.
pub struct Env<'a> {
    pub history: &'a [HistoryItem],
    pub access: AgentAccess,
    /// The agent's region, None before it has one.
    pub here: Option<&'a str>,
    /// Where the agent is in grid squares (the distance to a place).
    pub me: Option<(f64, f64)>,
}

/// The people filter: any place, the busy ones, the quiet ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum People {
    #[default]
    Any,
    Busy,
    Quiet,
}

/// People at a busy place, at most at a quiet one.
const BUSY: u32 = 20;
const QUIET: u32 = 5;

impl People {
    fn label(self) -> &'static str {
        match self {
            People::Any => aurora_i18n::tr!("destinations-people-any"),
            People::Busy => aurora_i18n::tr!("destinations-people-busy"),
            People::Quiet => aurora_i18n::tr!("destinations-people-quiet"),
        }
    }

    fn keeps(self, population: u32) -> bool {
        match self {
            People::Any => true,
            People::Busy => population >= BUSY,
            People::Quiet => population <= QUIET,
        }
    }
}

/// The squares of the regions known, by lower-case name, and the agent's:
/// the distance to a place.
struct Near<'a> {
    squares: &'a HashMap<String, (u32, u32)>,
    me: (f64, f64),
}

/// A place's region as the known regions are keyed.
fn region_key(place: &Place) -> String {
    place.region.trim().to_lowercase()
}

fn distance_to(near: &Near, place: &Place) -> f64 {
    match near.squares.get(&region_key(place)) {
        Some(&(gx, gy)) => {
            let (x, y) = (gx as f64 + place.pos.x as f64 / 256.0, gy as f64 + place.pos.y as f64 / 256.0);
            ((x - near.me.0).powi(2) + (y - near.me.1).powi(2)).sqrt()
        }
        None => f64::MAX,
    }
}

/// What the app does for the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// A landmark where the agent stands, in Favorites when `favorite`.
    Landmark { favorite: bool },
    /// The world map, flat, where the places listed are marked.
    LegacyMap,
}

/// Where a demo shows a category's list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DemoList {
    Earth,
    Map,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Sort {
    /// The search's best match first, then the busiest (without a search:
    /// the busiest), as MCD Next's Sort::Relevance.
    #[default]
    Relevance,
    Population,
    Name,
    Newest,
    /// The nearest first (the regions the map knows; the others last).
    Distance,
}

impl Sort {
    fn label(self) -> &'static str {
        match self {
            Sort::Relevance => aurora_i18n::tr!("destinations-sort-relevance"),
            Sort::Population => aurora_i18n::tr!("destinations-sort-population"),
            Sort::Name => aurora_i18n::tr!("destinations-sort-name"),
            Sort::Newest => aurora_i18n::tr!("destinations-sort-newest"),
            Sort::Distance => aurora_i18n::tr!("destinations-sort-distance"),
        }
    }
}

/// A place of the list, with what its row shows made once.
struct Item {
    /// `categories[cat].places[idx]`.
    cat: usize,
    idx: usize,
    /// The category it is shown under: its own, also for What's Hot Now
    /// and the search results.
    home: usize,
    visited: bool,
    people: String,
    /// "Until 14 Nov", for a listing that ends.
    until: Option<String>,
    /// The third line of a compact row: the end date, a past visit, or both.
    third: Option<(&'static str, String, bool)>,
    /// "Region · 128, 96, 23".
    location: String,
    /// "Category · Moderate".
    kind: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Key {
    generation: u64,
    category: usize,
    ratings: [bool; 3],
    sort: Sort,
    hide_visited: bool,
    visited: (usize, u64),
    language: &'static str,
}

struct Cache {
    key: Key,
    filter: String,
    /// The people filter it was built with and, for the nearest first
    /// alone, the regions known and where the agent was (in quarters of a
    /// region).
    extra: (People, Option<(usize, i64, i64)>),
    /// By category: its name, and its places the ratings let through.
    labels: Vec<String>,
    counts: Vec<usize>,
    /// The places of the whole guide the ratings let through, each once.
    total: usize,
    /// The categories that have places, in the feed's order.
    shown: Vec<usize>,
    items: Vec<Item>,
    count_line: String,
}

/// The window's state; the guide's data is `DestinationGuide`'s.
pub struct AuroraState {
    filter: String,
    /// The chosen category's key; None: What's Hot Now, else the first.
    category: Option<String>,
    /// G, M, A as toggled; a rating above the account's never counts.
    ratings: [bool; 3],
    sort: Sort,
    hide_visited: bool,
    /// The wide window's previewed place and the compact list's opened
    /// row, by slug.
    selected: Option<String>,
    opened: Option<String>,
    cache: Option<Cache>,
    visited: ((usize, u64), HashSet<String>),
    footer: (Option<u64>, Load, &'static str, String),
    people_line: (u32, &'static str, String),
    /// The demo opens a row (the first one visited) once the guide came.
    pub demo_open: bool,
    /// The demo opens a category and shows its list there.
    pub demo_list: Option<DemoList>,
    /// The guide's places, or the planet.
    pub page: Page,
    pub planet: planet::PlanetUi,
    /// The planet was opened with "Show on Earth": it shows the places
    /// listed (the category's, or the search's); else every place of the
    /// guide. The toolbar's filters apply to both.
    planet_list: bool,
    /// Discover's hits of the other sources for the search, and what they
    /// were made for: the index's revision, the text and how many are listed
    /// (the two views list as many as they have room for).
    discover: Option<((u64, String, crate::place_search::Limits), crate::place_search::Results)>,
    /// Drawn inside the Search window, whose field is its search: no field
    /// of its own.
    embedded: bool,
    people: People,
    /// "Legacy map" was asked for the list: its places stay marked on the
    /// world map, and follow it, until the map closes.
    on_map: bool,
    /// The list, or the regions known, changed since they were marked.
    marks_stale: bool,
    /// The window's list was drawn since `look_up_places`.
    drawn: bool,
    /// Where the regions are, the guide's kept on the PC, and the lookups of
    /// those still missing (`lookup.rs`).
    squares: lookup::Squares,
    regions: KeptRegions,
    lookups: lookup::Lookups,
    /// Where the agent stands may be used ("Nearest first"): not under
    /// RLVa @showloc, which hides where we are (the app gives no position).
    distance_ok: bool,
}

/// What the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Page {
    #[default]
    Guide,
    /// The grid as a globe (`planet.rs`).
    Planet,
}

impl Default for AuroraState {
    fn default() -> Self {
        Self {
            filter: String::new(),
            category: None,
            // LLFloaterSearch's defaults: General and Moderate
            ratings: [true, true, false],
            sort: Sort::Relevance,
            hide_visited: false,
            selected: None,
            opened: None,
            cache: None,
            visited: ((usize::MAX, 0), HashSet::new()),
            footer: (None, Load::Idle, "", String::new()),
            people_line: (u32::MAX, "", String::new()),
            demo_open: false,
            demo_list: None,
            page: Page::Guide,
            planet: planet::PlanetUi::default(),
            planet_list: false,
            discover: None,
            embedded: false,
            people: People::Any,
            on_map: false,
            marks_stale: false,
            drawn: false,
            squares: Default::default(),
            regions: KeptRegions::default(),
            lookups: Default::default(),
            distance_ok: false,
        }
    }
}

/// The ratings that count: as toggled, never above the account's access.
fn effective(ratings: [bool; 3], access: AgentAccess) -> [bool; 3] {
    [
        ratings[0],
        ratings[1] && access.can_access_mature(),
        ratings[2] && access.can_access_adult(),
    ]
}

fn rating_ok(rating: u8, on: [bool; 3]) -> bool {
    match rating {
        42 => on[2],
        21 => on[1],
        _ => on[0],
    }
}

/// The category a place is shown under: the first of the server's own
/// that lists it, else the one it was found in.
fn home_of(categories: &[Category], found: usize, slug: &str) -> usize {
    if categories[found].key != guide::HOT {
        return found;
    }
    categories
        .iter()
        .position(|c| c.key != guide::HOT && c.places.iter().any(|p| p.slug == slug))
        .unwrap_or(found)
}

/// The regions of the teleport history, from its "Parcel, Region" titles.
fn visited_regions(history: &[HistoryItem]) -> HashSet<String> {
    history
        .iter()
        .map(|h| {
            h.title
                .rsplit_once(", ")
                .map_or(h.title.as_str(), |(_, region)| region)
                .trim()
                .to_lowercase()
        })
        .filter(|r| !r.is_empty())
        .collect()
}

/// The places of the whole guide that `text` finds, each once (where it was
/// first listed), with their (full, score) by slug. Port of MCD Next's
/// dest::rank (MCDSLCore/src/destinations.cpp).
fn search<'a>(categories: &'a [Category], text: &str, scores: &mut HashMap<&'a str, (bool, i32)>) -> Vec<(usize, usize)> {
    use crate::place_search::fuzzy::{Query, Text};
    let query = Query::smart(text);
    // the names of the categories that list each place, folded once
    let mut listed: HashMap<&str, String> = HashMap::new();
    for c in categories.iter().filter(|c| c.key != guide::HOT) {
        for p in &c.places {
            let names = listed.entry(p.slug.as_str()).or_default();
            names.push_str(&c.name);
            names.push(' ');
        }
    }
    let mut found = Vec::new();
    let mut seen = HashSet::new();
    for (ci, c) in categories.iter().enumerate() {
        for (pi, p) in c.places.iter().enumerate() {
            if !seen.insert(p.slug.as_str()) {
                continue;
            }
            let cats = listed.get(p.slug.as_str()).map_or("", String::as_str);
            let r = crate::place_search::match_destination(
                &query,
                &Text::new(&p.name),
                &Text::new(&p.region),
                &Text::new(cats),
                &Text::new(&p.description),
            );
            if r.found() {
                scores.insert(p.slug.as_str(), (r.full, r.score));
                found.push((ci, pi));
            }
        }
    }
    found
}

#[cfg(test)]
fn build(categories: &[Category], key: Key, filter: &str, visited: &HashSet<String>) -> Cache {
    build_with(categories, key, filter, visited, People::Any, None)
}

fn build_with(categories: &[Category], key: Key, filter: &str, visited: &HashSet<String>, people: People, near: Option<Near>) -> Cache {
    let on = key.ratings;
    let labels: Vec<String> = categories
        .iter()
        .map(|c| {
            if c.key == guide::HOT {
                aurora_i18n::tr!("destinations-hot").to_owned()
            } else {
                c.name.clone()
            }
        })
        .collect();
    let counts: Vec<usize> = categories
        .iter()
        .map(|c| c.places.iter().filter(|p| rating_ok(p.rating, on)).count())
        .collect();
    let total = categories
        .iter()
        .flat_map(|c| &c.places)
        .filter(|p| rating_ok(p.rating, on))
        .map(|p| p.slug.as_str())
        .collect::<HashSet<_>>()
        .len();
    let shown: Vec<usize> = (0..categories.len()).filter(|&i| !categories[i].places.is_empty()).collect();
    let needle = filter.trim().to_lowercase();
    let mut found: Vec<(usize, usize)> = Vec::new();
    // the search's (full, score) of each place found, by slug
    let mut scores: HashMap<&str, (bool, i32)> = HashMap::new();
    if needle.is_empty() {
        if let Some(c) = categories.get(key.category) {
            found.extend((0..c.places.len()).map(|i| (key.category, i)));
        }
    } else {
        // the search covers the whole guide, each place once, and forgives
        // typos, word starts and any order (MCD Next's dest::rank over
        // fuzzy::match: the name, the region, the categories listing the
        // place and, without typos, its text)
        found = search(categories, filter, &mut scores);
    }
    let place = |&(c, i): &(usize, usize)| &categories[c].places[i];
    found.retain(|f| rating_ok(place(f).rating, on));
    let is_visited = |p: &Place| visited.contains(&p.region.to_lowercase());
    if key.hide_visited {
        found.retain(|f| !is_visited(place(f)));
    }
    found.retain(|f| people.keeps(place(f).population));
    let relevance = |f: &(usize, usize)| scores.get(place(f).slug.as_str()).copied().unwrap_or((true, 0));
    let by_people = |a: &(usize, usize), b: &(usize, usize)| {
        place(b)
            .population
            .cmp(&place(a).population)
            .then_with(|| place(a).name.to_lowercase().cmp(&place(b).name.to_lowercase()))
    };
    match key.sort {
        Sort::Relevance => found.sort_by(|a, b| relevance(b).1.cmp(&relevance(a).1).then_with(|| by_people(a, b))),
        Sort::Population => found.sort_by(by_people),
        Sort::Name => found.sort_by_cached_key(|f| place(f).name.to_lowercase()),
        Sort::Newest => found.sort_by(|a, b| place(b).published.cmp(&place(a).published)),
        Sort::Distance => match &near {
            Some(near) => found.sort_by(|a, b| {
                distance_to(near, place(a))
                    .total_cmp(&distance_to(near, place(b)))
                    .then_with(|| by_people(a, b))
            }),
            None => found.sort_by(by_people),
        },
    }
    // a partial match never comes before a full one, whatever the order
    found.sort_by_key(|f| !relevance(f).0);
    let visited_label = aurora_i18n::tr!("destinations-visited");
    let items: Vec<Item> = found
        .iter()
        .map(|&(cat, idx)| {
            let p = &categories[cat].places[idx];
            let home = home_of(categories, cat, &p.slug);
            let visited = is_visited(p);
            let until = p
                .until
                .map(|(_, m, d)| aurora_i18n::tr!("destinations-until", date = crate::ui::land::day_month(None, m as usize, d as i64)));
            let third = match (&until, visited) {
                (Some(u), true) => Some(("calendar-event-filled", format!("{u} · {visited_label}"), true)),
                (Some(u), false) => Some(("calendar-event-filled", u.clone(), true)),
                (None, true) => Some(("history", visited_label.to_owned(), false)),
                (None, false) => None,
            };
            let rating = crate::ui::bars::maturity_name(p.rating);
            Item {
                cat,
                idx,
                home,
                visited,
                people: p.population.to_string(),
                until,
                third,
                location: format!("{} · {}, {}, {}", p.region, p.pos.x.round(), p.pos.y.round(), p.pos.z.round()),
                kind: format!("{} · {rating}", labels[home]),
            }
        })
        .collect();
    let category = if needle.is_empty() {
        labels.get(key.category).cloned().unwrap_or_default()
    } else {
        aurora_i18n::tr!("destinations-results").to_owned()
    };
    let count_line = aurora_i18n::tr!("destinations-count", category = category, count = items.len() as i64);
    Cache {
        key,
        filter: filter.to_owned(),
        extra: (people, None),
        labels,
        counts,
        total,
        shown,
        items,
        count_line,
    }
}

/// The places of `items` whose region is known (`squares`), as the world map
/// marks them.
fn list_marks(categories: &[Category], items: &[Item], squares: &HashMap<String, (u32, u32)>) -> Vec<crate::place_search::MapMark> {
    let place = |i: &Item| {
        let place = &categories[i.cat].places[i.idx];
        let &(gx, gy) = squares.get(&region_key(place))?;
        Some(crate::place_search::MapMark {
            name: place.name.clone(),
            x: gx as f64 * 256.0 + place.pos.x as f64,
            y: gy as f64 * 256.0 + place.pos.y as f64,
        })
    };
    items.iter().filter_map(place).collect()
}

/// Not under RLVa @tploc (or seated under @unsit): the guide's Teleport
/// buttons are greyed, and the app's teleport refuses it too.
fn may_teleport(ctx: &egui::Context) -> bool {
    crate::ui::place_search::gate(ctx).location
}

/// The guide's link of `place`, read as the web view reads it.
fn teleport(ctx: &egui::Context, place: &Place) {
    if !may_teleport(ctx) {
        return;
    }
    if let Some(link) = crate::slurl::place_link(&place.teleport_link()) {
        request(ctx, CtxAction::TeleportToPlace(link.location.target(), link.location.pos));
    }
}

/// "Legacy map" on a place.
fn show_on_map(ctx: &egui::Context, place: &Place) {
    request(ctx, CtxAction::ShowPlaceOnLegacyMap(place.region.clone(), place.pos));
}

fn about_land(ctx: &egui::Context, place: &Place) {
    request(ctx, CtxAction::ShowPlaceInfo(place.region.clone(), place.pos));
}

fn copy_slurl(ctx: &egui::Context, place: &Place) {
    ctx.copy_text(crate::slurl::make(&place.region, place.pos));
}

/// Whether a landmark made now would be of `place`: the agent is there.
fn here(env: &Env, place: &Place) -> bool {
    env.here.is_some_and(|r| r.eq_ignore_ascii_case(&place.region))
}

fn small_label(ui: &mut egui::Ui, text: &str, size: f32, color: Color32) {
    ui.label(RichText::new(text).size(size).color(color));
}

/// The ratings the account may enter, by index: the others are not offered
/// at all.
fn ratings_offered(access: AgentAccess) -> impl DoubleEndedIterator<Item = (usize, &'static str)> {
    let allowed = [true, access.can_access_mature(), access.can_access_adult()];
    let names = [
        aurora_i18n::tr!("common-general"),
        aurora_i18n::tr!("common-moderate"),
        aurora_i18n::tr!("common-adult"),
    ];
    names.into_iter().enumerate().filter(move |(i, _)| allowed[*i])
}

/// Which filters show their names: without its own a rating keeps its
/// letter and a button its icon, and their tooltips say it.
#[derive(Clone, Copy, Default)]
struct FilterNames {
    /// "Maturity", before the ratings.
    title: bool,
    ratings: bool,
    people: bool,
    sort: bool,
}

impl FilterNames {
    /// All of them, then fewer and fewer: what a narrow window or a larger
    /// text leaves room for. The narrow window's ratings have none.
    const FEWER: [FilterNames; 5] = {
        let all = FilterNames {
            title: true,
            ratings: true,
            people: true,
            sort: true,
        };
        let letters = FilterNames { ratings: false, ..all };
        let sorted = FilterNames { people: false, ..letters };
        let title = FilterNames { sort: false, ..sorted };
        [all, letters, sorted, title, FilterNames { title: false, ..title }]
    };
}

/// Two flat buttons beside each other, sharing `width`, or one under the
/// other where their names have no room there (a larger text, a language
/// with longer ones): which was clicked. `refused`: greyed, and why.
fn button_pair(ui: &mut egui::Ui, p: &Palette, width: f32, faces: [(&str, &str); 2], refused: Option<&str>) -> [bool; 2] {
    const GAP: f32 = 6.0;
    // a name may come nearer to the edges than `action_button_fit` has it
    const NEARER: f32 = 12.0;
    let half = ((width - GAP) / 2.0).floor();
    let beside = faces
        .iter()
        .all(|(icon, name)| widgets::action_button_fit(ui, icon, name) - NEARER <= half);
    let (direction, width) = if beside {
        (egui::Direction::LeftToRight, half)
    } else {
        (egui::Direction::TopDown, width)
    };
    let size = Vec2::new(width, 30.0);
    ui.with_layout(egui::Layout::from_main_dir_and_cross_align(direction, egui::Align::Min), |ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(GAP);
        faces.map(|(icon, name)| {
            widgets::action_button_if(ui, p, icon, name, ActionKind::Flat, size, refused.is_none())
                .on_disabled_hover_text(refused.unwrap_or_default())
                .clicked()
        })
    })
    .inner
}

/// A filter's button that opens a menu, with its name or its icon alone.
fn filter_button(ui: &mut egui::Ui, p: &Palette, icon: &str, name: &str, named: bool) -> egui::Response {
    let button = widgets::action_menu_button(ui, p, icon, if named { name } else { "" }, false, 28.0);
    if named { button } else { button.on_hover_text(name) }
}

impl AuroraState {
    /// Discover on a search (the location field's or Ctrl+J's "Search
    /// everything"): the guide's places for it, the best match and the
    /// other sources' places above them.
    pub fn discover(&mut self, text: &str) {
        self.filter = text.trim().to_owned();
        self.opened = None;
        self.selected = None;
        self.page = Page::Guide;
    }

    /// Discover's head for a search (MCD Next's PageResults): the region
    /// named like the text with its Teleport and the map, then the places
    /// visited lately, the landmarks and the regions the text finds; the
    /// guide's places follow as the window lists them.
    fn discover_block(&mut self, ui: &mut egui::Ui, p: &Palette, limits: crate::place_search::Limits) {
        use crate::place_search::{Source, Target};
        use crate::ui::place_search::{Pick, request};
        let text = self.filter.trim().to_owned();
        if text.is_empty() {
            return;
        }
        let ctx = ui.ctx().clone();
        let index = crate::place_search::index(&ctx);
        let key = (index.revision, text, limits);
        if self.discover.as_ref().is_none_or(|(made_for, _)| *made_for != key) {
            let found = index.search(&key.1, &limits);
            self.discover = Some((key, found));
        }
        let Some((_, results)) = &self.discover else { return };
        let width = ui.available_width();
        if let Some(top) = results
            .top
            .and_then(|i| results.hits.get(i))
            .and_then(|h| index.candidates.get(h.index))
        {
            const GAP: f32 = 6.0;
            const HEIGHT: f32 = 32.0;
            let name_font = FontId::new(16.0, crate::ui::fonts::semibold(ui.ctx()));
            let small_font = FontId::proportional(11.0);
            // its three lines, taller once the text is larger
            let lines = ui.fonts_mut(|f| f.row_height(&name_font) + 2.0 * f.row_height(&small_font));
            let (rect, _) = ui.allocate_exact_size(Vec2::new(width, (lines + 16.0).max(64.0)), Sense::hover());
            ui.painter()
                .rect_filled(rect, ui.visuals().window_corner_radius, p.raised.gamma_multiply(0.6));
            let row = rect.shrink2(Vec2::new(12.0, 8.0));
            let detail = crate::ui::place_search::detail(top);
            let text_width = |text: &str, font: FontId| ui.painter().layout_no_wrap(text.to_owned(), font, p.ink).size().x;
            let text = text_width(&top.name, name_font.clone()).max(text_width(&detail, small_font));
            // the buttons with the names that leave the place's own in full,
            // else with their icons alone
            let map = aurora_i18n::tr!("common-legacy-map");
            let teleport = aurora_i18n::tr!("common-teleport-3");
            let go = aurora_i18n::tr!("place-search-teleport-to", name = top.name.clone());
            let button_width = |icon: &str, label: &str| widgets::action_button_fit(ui, icon, label);
            let fits = |&(go, map): &(&str, &str)| {
                text + 2.0 * GAP + button_width("location-filled", go) + GAP + button_width("map", map) <= row.width()
            };
            let (go_label, map_label) = [(go.as_str(), map), (teleport, map), (teleport, "")]
                .into_iter()
                .find(fits)
                .unwrap_or(("", ""));
            let mut buttons = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(row)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            buttons.spacing_mut().item_spacing.x = GAP;
            let size = Vec2::new(widgets::action_button_fit(&buttons, "map", map_label), HEIGHT);
            let mut on_map = widgets::action_button(&mut buttons, p, "map", map_label, ActionKind::Flat, size);
            if map_label.is_empty() {
                on_map = on_map.on_hover_text(map);
            }
            if on_map.clicked() {
                let middle = glam::Vec3::new(128.0, 128.0, 0.0);
                request_ctx(&ctx, CtxAction::ShowPlaceOnLegacyMap(top.region.clone(), middle));
            }
            // greyed when RLVa refuses it (@tplm, @tploc), as Firestorm's
            // place windows grey their Teleport button
            let allowed = crate::ui::place_search::gate(&ctx).allows(&top.target);
            let size = Vec2::new(widgets::action_button_fit(&buttons, "location-filled", go_label), HEIGHT);
            let mut going = buttons
                .add_enabled_ui(allowed, |ui| {
                    widgets::action_button(ui, p, "location-filled", go_label, ActionKind::Primary, size)
                })
                .inner;
            if go_label != go {
                going = going.on_hover_text(&go);
            }
            if going.clicked() {
                request(&ctx, Pick::Go(top.target.clone()));
            }
            let end = buttons.min_rect().left() - 2.0 * GAP;
            let mut names = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_min_max(row.min, Pos2::new(end.max(row.left() + 20.0), row.bottom())))
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
            );
            names.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut line = |text: RichText| ui.add(egui::Label::new(text).truncate());
                line(
                    RichText::new(aurora_i18n::tr!("place-search-best-match"))
                        .size(11.0)
                        .color(p.violet_pale),
                );
                line(RichText::new(&top.name).font(name_font).color(p.ink));
                if !detail.is_empty() {
                    line(RichText::new(&detail).size(11.0).color(p.muted));
                }
            });
            ui.add_space(6.0);
        }
        let mut picked = None;
        // (a long name is cut in its row, which would run over the preview)
        crate::ui::menu::fixed_width(ui, width, |ui| {
            for source in [Source::Recent, Source::Saved, Source::Region] {
                let mut first = true;
                for (_, hit) in results.of(source, &index.candidates) {
                    let Some(c) = index.candidates.get(hit.index) else { continue };
                    if results.top.and_then(|i| results.hits.get(i)) == Some(hit) {
                        continue;
                    }
                    if first {
                        first = false;
                        crate::ui::menu::heading(ui, p, crate::ui::place_search::section_title(source));
                    }
                    let detail = crate::ui::place_search::detail(c);
                    let allowed = crate::ui::place_search::gate(&ctx).allows(&c.target);
                    let row = ui.add_enabled_ui(allowed, |ui| {
                        crate::ui::menu::suggestion_row(ui, p, crate::ui::place_search::source_icon(source), &c.name, &detail, false)
                    });
                    if row.inner.clicked() {
                        picked = Some(c.target.clone());
                    }
                }
            }
        });
        if let Some(target) = picked {
            if let Target::Guide { slug, .. } = &target {
                self.selected = Some(slug.clone());
            }
            request(&ctx, Pick::Go(target));
        }
        if self.discover.as_ref().is_some_and(|(_, r)| !r.hits.is_empty()) {
            ui.add_space(4.0);
            crate::ui::menu::heading(ui, p, aurora_i18n::tr!("place-search-destinations"));
        }
    }

    /// The guide's view on one place picked on the planet: searched by its
    /// name, so whichever category it is in, opened and previewed.
    fn details_of(&mut self, categories: &[Category], slug: String) {
        self.page = Page::Guide;
        if let Some(place) = categories.iter().flat_map(|c| c.places.iter()).find(|pl| pl.slug == slug) {
            self.filter = place.name.clone();
        }
        self.opened = Some(slug.clone());
        self.selected = Some(slug);
    }

    /// The body in its own window (the Legacy style's search, or a grid
    /// whose search is the Legacy one): a field of its own.
    pub fn standalone_body(&mut self, ui: &mut egui::Ui, p: &Palette, guide: &mut DestinationGuide, env: &Env) -> Option<Action> {
        self.embedded = false;
        self.body(ui, p, guide, env)
    }

    /// The body inside the Search window: its field's text is the search.
    /// What ends the search here (a category, "Planet (All)") empties the
    /// field, and "Details" on the planet writes the place's name in it.
    pub fn embedded(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        guide: &mut DestinationGuide,
        env: &Env,
        text: &mut String,
    ) -> Option<Action> {
        self.embedded = true;
        self.take_text(text);
        let action = self.body(ui, p, guide, env);
        if self.filter.trim() != text.trim() {
            text.clone_from(&self.filter);
        }
        action
    }

    /// The text of Search's field when it changed: the guide's view on it.
    fn take_text(&mut self, text: &str) {
        if self.filter.trim() == text.trim() {
            return;
        }
        self.filter = text.trim().to_owned();
        self.opened = None;
        self.selected = None;
        if !self.filter.is_empty() {
            self.page = Page::Guide;
        }
    }

    /// Discover's button beside Search's field: the planet, on what is typed
    /// there. The text first: a new one opens the guide's view (`take_text`),
    /// in place of the planet if it came after.
    pub fn planet_on(&mut self, text: &str) {
        self.take_text(text);
        self.show_planet();
    }

    /// The planet, with a search's results or else every place of the guide.
    pub fn show_planet(&mut self) {
        self.page = Page::Planet;
        self.planet_list = false;
    }

    /// "Planet (All)": every place of the guide, whatever was searched.
    fn show_all(&mut self) {
        self.filter.clear();
        self.show_planet();
        self.planet.zoom_out();
    }

    /// Whether the planet shows the places listed, rather than every one.
    fn planet_lists(&self, cache: &Cache) -> bool {
        self.planet_list || !cache.filter.trim().is_empty()
    }

    /// "Show on Earth": the planet, with the places listed.
    pub fn show_on_earth(&mut self) {
        self.page = Page::Planet;
        self.planet_list = true;
        self.planet.reveal();
    }

    /// The places the planet shows, each once: the list asked for with
    /// "Show on Earth" (or a search's results), else every place of the
    /// guide passing the toolbar's filters, the busiest first.
    fn planet_places<'a>(&self, categories: &'a [Category], cache: &Cache) -> Vec<&'a Place> {
        if self.planet_lists(cache) {
            return cache.items.iter().map(|i| &categories[i.cat].places[i.idx]).collect();
        }
        let key = cache.key;
        let visited = &self.visited.1;
        let mut seen = HashSet::new();
        let mut out: Vec<&Place> = categories
            .iter()
            .flat_map(|c| c.places.iter())
            .filter(|p| {
                rating_ok(p.rating, key.ratings)
                    && !(key.hide_visited && visited.contains(&p.region.to_lowercase()))
                    && self.people.keeps(p.population)
                    && seen.insert(p.slug.as_str())
            })
            .collect();
        out.sort_by(|a, b| b.population.cmp(&a.population).then_with(|| a.name.cmp(&b.name)));
        out
    }

    /// Over the places listed: their count, then the whole list on the world
    /// map or on the planet (one place has the same two buttons for itself).
    /// The buttons keep only their icons where their names do not fit.
    fn list_header(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        categories: &[Category],
        cache: &Cache,
        wide: bool,
        action: &mut Option<Action>,
    ) {
        const GAP: f32 = 6.0;
        const HEIGHT: f32 = 28.0;
        let (font, ink) = if wide {
            (FontId::new(14.0, crate::ui::fonts::semibold(ui.ctx())), p.ink)
        } else {
            (FontId::proportional(11.5), p.muted_dim)
        };
        let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), HEIGHT), Sense::hover());
        let mut end = row.right();
        if !cache.items.is_empty() {
            let map = ("map", aurora_i18n::tr!("common-legacy-map"));
            let earth = ("world-filled", aurora_i18n::tr!("destinations-show-on-earth"));
            let width = |(icon, label): (&str, &str)| widgets::action_button_fit(ui, icon, label);
            let count = ui.painter().layout_no_wrap(cache.count_line.clone(), font.clone(), ink).size().x;
            let named = count + 2.0 * GAP + width(map) + GAP + width(earth) <= row.width();
            let mut buttons = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(row)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
            );
            buttons.spacing_mut().item_spacing.x = GAP;
            let mut button = |(icon, label): (&str, &str), tip: &str| {
                let label = if named { label } else { "" };
                let size = Vec2::new(widgets::action_button_fit(&buttons, icon, label), HEIGHT);
                let button = widgets::action_button(&mut buttons, p, icon, label, ActionKind::Flat, size);
                let clicked = button.clicked();
                if button.hovered() {
                    button.on_hover_text(self.known_tip(tip, categories, cache));
                }
                clicked
            };
            // right to left: the planet's is the last one
            let on_earth = button(earth, aurora_i18n::tr!("destinations-show-on-earth-tip"));
            let on_map = button(map, aurora_i18n::tr!("destinations-legacy-map-tip"));
            end = buttons.min_rect().left() - 2.0 * GAP;
            if on_earth {
                self.show_on_earth();
            }
            if on_map {
                self.show_list_on_map(ui.ctx(), action);
            }
        }
        let at = Pos2::new(row.left(), row.center().y);
        widgets::paint_elided(ui, &cache.count_line, at, (end - row.left()).max(20.0), font, ink);
    }

    /// `tip`, and how many of the places listed it can show at once while
    /// some regions are still to be looked up.
    fn known_tip(&self, tip: &str, categories: &[Category], cache: &Cache) -> String {
        let known = cache
            .items
            .iter()
            .filter(|i| self.squares.by_name.contains_key(&region_key(&categories[i.cat].places[i.idx])))
            .count();
        let total = cache.items.len();
        if known == total {
            return tip.to_owned();
        }
        let count = aurora_i18n::tr!("planet-on-map", known = known as i64, total = total as i64);
        format!("{tip}\n{count}\n{}", aurora_i18n::tr!("planet-lookup-tip"))
    }

    /// On the planet with a list: back to its cards.
    fn back_to_list(&mut self, ui: &mut egui::Ui, p: &Palette, cache: &Cache) {
        if self.planet_lists(cache) && widgets::icon_button(ui, p, "arrow-left", aurora_i18n::tr!("common-back"), true) {
            self.page = Page::Guide;
        }
    }

    /// "Legacy map" over the list: the flat world map, with every place
    /// listed whose region is known (`look_up_places` marks them), the
    /// others as their regions are looked up.
    fn show_list_on_map(&mut self, ctx: &egui::Context, action: &mut Option<Action>) {
        crate::place_search::publish_map_marks(ctx, Default::default());
        crate::place_search::fit_map_marks(ctx);
        self.on_map = true;
        self.marks_stale = true;
        *action = Some(Action::LegacyMap);
    }

    /// AURORA_DEMO_PLACE_SEARCH=earth or map: a category, then its list on
    /// the planet or on the world map.
    fn show_demo_list(&mut self, ctx: &egui::Context, categories: &[Category], action: &mut Option<Action>) {
        let Some(place) = self.demo_list else { return };
        let Some(nature) = categories.iter().position(|c| c.key == "nature") else {
            return;
        };
        let Some(cache) = self.cache.take() else { return };
        if cache.key.category != nature {
            // listed from the next frame on
            self.select_category(categories, nature);
        } else {
            self.demo_list = None;
            match place {
                DemoList::Earth => self.show_on_earth(),
                DemoList::Map => self.show_list_on_map(ctx, action),
            }
        }
        self.cache = Some(cache);
    }

    /// The window's body, in a floater whose body reaches its edges.
    pub fn body(&mut self, ui: &mut egui::Ui, p: &Palette, guide: &mut DestinationGuide, env: &Env) -> Option<Action> {
        let wide = ui.max_rect().width() >= WIDE;
        self.prepare(guide, env, wide);
        let mut action = None;
        self.show_demo_list(ui.ctx(), &guide.categories, &mut action);
        let (mut list, foot) = widgets::above_footer(ui);
        if wide {
            self.wide(&mut list, p, guide, env, &mut action);
        } else {
            self.compact(&mut list, p, guide, env, &mut action);
        }
        foot.show(ui, |ui| self.footer(ui, p, guide));
        action
    }

    /// The lists, built again when what they show changed.
    fn prepare(&mut self, guide: &DestinationGuide, env: &Env, wide: bool) {
        let stamp = (env.history.len(), env.history.last().map_or(0, |h| h.date.to_bits()));
        if self.visited.0 != stamp {
            self.visited = (stamp, visited_regions(env.history));
        }
        let categories = &guide.categories;
        // the chosen category, else What's Hot Now, else the first with places
        let chosen = self
            .category
            .as_deref()
            .and_then(|k| categories.iter().position(|c| c.key == k && !c.places.is_empty()))
            .or_else(|| categories.iter().position(|c| !c.places.is_empty()))
            .unwrap_or(0);
        let key = Key {
            generation: guide.generation,
            category: chosen,
            ratings: effective(self.ratings, env.access),
            sort: self.sort,
            hide_visited: self.hide_visited && wide,
            visited: stamp,
            language: aurora_i18n::language(),
        };
        self.drawn = true;
        self.distance_ok = env.me.is_some();
        let near = env.me.map(|me| Near {
            squares: &self.squares.by_name,
            me,
        });
        // the nearest first: listed again when a region is learnt or the
        // agent is somewhere else, by a quarter of a region, not at each step
        let from = env
            .me
            .filter(|_| self.sort == Sort::Distance)
            .map(|(x, y)| (self.squares.revision, (x * 4.0) as i64, (y * 4.0) as i64));
        let extra = (self.people, from);
        let fresh = self
            .cache
            .as_ref()
            .is_some_and(|c| c.key == key && c.filter == self.filter && c.extra == extra);
        if !fresh {
            let mut cache = build_with(categories, key, &self.filter, &self.visited.1, self.people, near);
            cache.extra = extra;
            self.cache = Some(cache);
            self.marks_stale = true;
        }
        if self.demo_open
            && let Some(cache) = &self.cache
            && let Some(item) = cache.items.iter().find(|i| i.visited).or(cache.items.first())
        {
            self.demo_open = false;
            let slug = categories[item.cat].places[item.idx].slug.clone();
            self.opened = Some(slug.clone());
            self.selected = Some(slug);
        }
    }

    /// A category chosen in the rail or the chips: its places, whatever was
    /// searched or shown before.
    fn select_category(&mut self, categories: &[Category], index: usize) {
        if let Some(c) = categories.get(index) {
            self.category = Some(c.key.clone());
            self.opened = None;
            self.selected = None;
            self.filter.clear();
            self.page = Page::Guide;
        }
    }

    /// Nothing to list yet: loading, failed, or filtered out.
    fn placeholder(&self, ui: &mut egui::Ui, p: &Palette, guide: &DestinationGuide, empty: bool) -> bool {
        let text = if guide.categories.is_empty() {
            match guide.load {
                Load::Failed => aurora_i18n::tr!("destinations-failed"),
                _ => aurora_i18n::tr!("destinations-loading"),
            }
        } else if empty {
            aurora_i18n::tr!("destinations-empty")
        } else {
            return false;
        };
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            if guide.categories.is_empty() && guide.load != Load::Failed {
                ui.add(egui::Spinner::new().color(p.violet_light).size(18.0));
                ui.add_space(8.0);
            }
            ui.add(egui::Label::new(RichText::new(text).size(12.5).color(p.muted)).wrap());
        });
        true
    }

    fn footer(&mut self, ui: &mut egui::Ui, p: &Palette, guide: &mut DestinationGuide) {
        let minutes = guide.updated.map(|at| at.elapsed().as_secs() / 60);
        let language = aurora_i18n::language();
        if (self.footer.0, &self.footer.1, self.footer.2) != (minutes, &guide.load, language) || self.footer.3.is_empty() {
            let text = match minutes {
                Some(0) => aurora_i18n::tr!("destinations-updated-now").to_owned(),
                Some(m) => aurora_i18n::tr!("destinations-updated", minutes = m as i64),
                None if guide.load == Load::Failed => aurora_i18n::tr!("destinations-failed").to_owned(),
                None => aurora_i18n::tr!("destinations-loading").to_owned(),
            };
            self.footer = (minutes, guide.load.clone(), language, text);
        }
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), Sense::hover());
        ui.painter().hline(rect.x_range(), rect.top(), widgets::divider_stroke(p));
        let button = Rect::from_center_size(Pos2::new(rect.right() - 20.0, rect.center().y), Vec2::splat(24.0));
        widgets::paint_elided(
            ui,
            &self.footer.3,
            Pos2::new(rect.left() + 12.0, rect.center().y),
            (button.left() - 8.0 - rect.left() - 12.0).max(20.0),
            FontId::proportional(11.5),
            p.muted_dim,
        );
        let mut b = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(button)
                .layout(egui::Layout::centered_and_justified(egui::Direction::LeftToRight)),
        );
        if widgets::icon_button(&mut b, p, "refresh", aurora_i18n::tr!("destinations-refresh"), !guide.busy()) {
            guide.refresh(Instant::now());
        }
    }

    // ------------------------------------------------------------ compact

    fn compact(&mut self, ui: &mut egui::Ui, p: &Palette, guide: &mut DestinationGuide, env: &Env, action: &mut Option<Action>) {
        let Some(cache) = self.cache.take() else { return };
        let full = ui.max_rect();
        let mut ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(full.shrink2(Vec2::new(10.0, 10.0)))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        ui.set_clip_rect(full.intersect(ui.clip_rect()));
        let ui = &mut ui;
        let w = ui.available_width();
        if !self.embedded {
            ui.horizontal(|ui| widgets::clearable_search_box(ui, p, &mut self.filter, aurora_i18n::tr!("destinations-search"), w));
            ui.add_space(8.0);
        }
        // the categories, in chips
        let mut pick = None;
        // the same row as the folders of Places: the wheel moves it (#3872)
        let mut planet_chip = false;
        widgets::chip_row(ui, "destinations-chips", |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let mut chosen = None;
            let on_planet = self.page == Page::Planet && !self.planet_lists(&cache);
            let chip = widgets::filter_pill(ui, p, "world-filled", aurora_i18n::tr!("planet-all"), on_planet);
            if on_planet {
                chosen = Some((egui::Id::unique("planet"), chip.rect));
            }
            planet_chip = chip.clicked();
            for &ci in &cache.shown {
                let on = self.category_on(&cache, ci);
                let chip = widgets::filter_pill(ui, p, "", &cache.labels[ci], on);
                if on {
                    chosen = Some((egui::Id::unique(ci), chip.rect));
                }
                if chip.clicked() {
                    pick = Some(ci);
                }
            }
            chosen
        });
        ui.add_space(6.0);
        // maturity, crowd and order
        const GAP: f32 = 4.0;
        let names = self.names_for(ui, env.access, w - 2.0 - 5.0 * GAP, &FilterNames::FEWER[1..]);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            if names.title {
                small_label(ui, aurora_i18n::tr!("destinations-maturity"), 12.0, p.muted);
                ui.add_space(2.0);
            }
            for (i, name) in ratings_offered(env.access) {
                widgets::pills::rating_toggle(ui, p, &mut self.ratings[i], name, true, names.ratings);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.sort_button(ui, p, names.sort);
                self.people_button(ui, p, names.people);
            });
        });
        ui.add_space(4.0);
        if planet_chip {
            if self.page == Page::Planet && !self.planet_lists(&cache) {
                self.page = Page::Guide;
            } else {
                self.show_all();
            }
        }
        if self.page == Page::Planet {
            self.back_to_list(ui, p, &cache);
            let list = self.planet_places(&guide.categories, &cache);
            let heading = self.planet_lists(&cache).then_some(cache.count_line.as_str());
            self.planet.layers(ui, p, &list);
            ui.add_space(6.0);
            let side = ui.available_width();
            let (rect, _) = ui.allocate_exact_size(Vec2::new(side, side.min(ui.available_height() * 0.6)), Sense::hover());
            self.planet.globe(ui, p, &guide.categories, &list, rect, rect);
            ui.add_space(6.0);
            let mut details = None;
            crate::ui::scroll_area::ScrollArea::vertical()
                .id_salt("destinations-planet-side")
                .auto_shrink([false, false])
                .show(ui, |ui| details = self.planet.side(ui, p, &list, &mut guide.pictures, heading));
            if let Some(planet::PlanetAction::Details(slug)) = details {
                self.details_of(&guide.categories, slug);
            }
            if let Some(ci) = pick {
                self.select_category(&guide.categories, ci);
            }
            self.cache = Some(cache);
            return;
        }
        self.list_header(ui, p, &guide.categories, &cache, false, action);
        ui.add_space(4.0);
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("destinations-compact")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                self.discover_block(
                    ui,
                    p,
                    crate::place_search::Limits {
                        recent: 3,
                        saved: 2,
                        region: 3,
                        destination: 0,
                    },
                );
                if !self.placeholder(ui, p, guide, cache.items.is_empty()) {
                    self.rows(ui, p, guide, env, &cache, action);
                }
            });
        if let Some(ci) = pick {
            self.select_category(&guide.categories, ci);
        }
        self.cache = Some(cache);
    }

    /// The first of `choices` that fits in `room`, the filters' own widths
    /// added up.
    fn names_for(&self, ui: &egui::Ui, access: AgentAccess, room: f32, choices: &[FilterNames]) -> FilterNames {
        let button = |label: &str, named: bool| widgets::action_menu_button_width(ui, if named { label } else { "" });
        let title = aurora_i18n::tr!("destinations-maturity").to_owned();
        let title = ui
            .painter()
            .layout_no_wrap(title, FontId::proportional(12.0), Color32::PLACEHOLDER)
            .size()
            .x;
        let width = |names: &FilterNames| {
            let ratings = ratings_offered(access).map(|(_, name)| widgets::pills::rating_toggle_width(ui, name, names.ratings));
            button(self.sort.label(), names.sort)
                + button(self.people.label(), names.people)
                + ratings.sum::<f32>()
                + if names.title { title } else { 0.0 }
        };
        choices.iter().find(|names| width(names) <= room).copied().unwrap_or_default()
    }

    /// Any place, the busy ones (20 people or more), the quiet ones (5 at
    /// most).
    fn people_button(&mut self, ui: &mut egui::Ui, p: &Palette, named: bool) {
        let resp = filter_button(ui, p, "users", self.people.label(), named);
        menu::dropdown(&resp, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
            for v in [People::Any, People::Busy, People::Quiet] {
                if menu::check(ui, p, "users", v.label(), self.people == v, true) {
                    self.people = v;
                }
            }
        });
    }

    fn sort_button(&mut self, ui: &mut egui::Ui, p: &Palette, named: bool) {
        let resp = filter_button(ui, p, "arrows-sort", self.sort.label(), named);
        menu::dropdown(&resp, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
            for (by, icon) in [
                (Sort::Relevance, "search-filled"),
                (Sort::Population, "users"),
                (Sort::Name, "sort-ascending-2-filled"),
                (Sort::Newest, "calendar-filled"),
                (Sort::Distance, "route"),
            ] {
                // no position (RLVa @showloc, or not in world): no distance
                let enabled = by != Sort::Distance || self.distance_ok;
                if menu::check(ui, p, icon, by.label(), self.sort == by, enabled) {
                    self.sort = by;
                }
            }
        });
    }

    fn rows(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        guide: &mut DestinationGuide,
        env: &Env,
        cache: &Cache,
        action: &mut Option<Action>,
    ) {
        ui.spacing_mut().item_spacing.y = 2.0;
        let categories = &guide.categories;
        let pictures = &mut guide.pictures;
        let mut toggle = None;
        let mut earth = None;
        let allowed = may_teleport(ui.ctx());
        for item in &cache.items {
            let place = &categories[item.cat].places[item.idx];
            let opened = self.opened.as_deref() == Some(place.slug.as_str());
            // only the rows on screen ask for their picture
            let probe = Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), RowSize::DESTINATIONS.height));
            let tex = if ui.is_rect_visible(probe) {
                place.card.as_deref().and_then(|u| pictures.texture(u, guide::CARD_SIDE))
            } else {
                None
            };
            let row = Row {
                thumb: Thumb::Picture(tex.as_ref()),
                title: &place.name,
                subtitle: &cache.labels[item.home],
                rating: None,
                selected: opened,
            };
            let extras = Extras {
                over_picture: Some(("user-filled", &item.people)),
                badge: Some(crate::ui::bars::maturity_name(place.rating)),
                third: item
                    .third
                    .as_ref()
                    .map(|(icon, text, date)| (*icon, text.as_str(), if *date { p.violet_pale } else { p.muted_dim })),
            };
            let mut go = false;
            let resp = place_card::row_with(ui, p, RowSize::DESTINATIONS, &row, &extras, |ui| {
                go = widgets::action_button_if(ui, p, "location-filled", "", ActionKind::Flat, Vec2::splat(30.0), allowed)
                    .on_hover_text(aurora_i18n::tr!("common-teleport-3"))
                    .clicked();
            });
            if go || resp.double_clicked() {
                teleport(ui.ctx(), place);
            } else if resp.clicked() {
                toggle = Some(item);
            }
            if opened && details(ui, p, place, item, env, action) {
                earth = Some(place);
            }
        }
        if let Some(place) = earth {
            self.show_on_earth();
            self.planet.pick(place);
        }
        if let Some(item) = toggle {
            let slug = &categories[item.cat].places[item.idx].slug;
            self.opened = if self.opened.as_ref() == Some(slug) {
                None
            } else {
                Some(slug.clone())
            };
        }
    }

    // ---------------------------------------------------------------- wide

    fn wide(&mut self, ui: &mut egui::Ui, p: &Palette, guide: &mut DestinationGuide, env: &Env, action: &mut Option<Action>) {
        let Some(cache) = self.cache.take() else { return };
        let full = ui.max_rect();
        let stroke = widgets::divider_stroke(p);
        // the toolbar: search, maturity, visited, order
        let bar = Rect::from_min_size(full.min, Vec2::new(full.width(), TOOLBAR_H));
        ui.painter().hline(bar.x_range(), bar.bottom(), stroke);
        let inner = bar.shrink2(Vec2::new(14.0, 10.0));
        let hide = aurora_i18n::tr!("destinations-hide-visited");
        // the least room for the search, or on the planet for what it shows,
        // and the gaps
        const LEFT: f32 = 80.0;
        let rest = widgets::pills::filter_pill_width(ui, "history", hide) + LEFT + 2.0 * 8.0 + 10.0 + 14.0 + 3.0 * 4.0 + 2.0;
        let names = self.names_for(ui, env.access, inner.width() - rest, &FilterNames::FEWER);
        let mut right = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        right.spacing_mut().item_spacing.x = 8.0;
        self.sort_button(&mut right, p, names.sort);
        self.people_button(&mut right, p, names.people);
        if widgets::filter_pill(&mut right, p, "history", hide, self.hide_visited).clicked() {
            self.hide_visited = !self.hide_visited;
        }
        // the toggles, right to left: the last one first
        let mut row = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    inner.min,
                    Pos2::new(right.min_rect().left() - 10.0, inner.bottom()),
                ))
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
        );
        row.spacing_mut().item_spacing.x = 4.0;
        for (i, name) in ratings_offered(env.access).rev() {
            widgets::pills::rating_toggle(&mut row, p, &mut self.ratings[i], name, true, names.ratings);
        }
        if names.title {
            row.add_space(2.0);
            small_label(&mut row, aurora_i18n::tr!("destinations-maturity"), 12.0, p.muted);
        }
        let search_right = (row.min_rect().left() - 14.0).max(inner.left() + LEFT);
        let mut left = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(inner.min, Pos2::new(search_right, inner.bottom())))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let w = left.available_width();
        if !self.embedded {
            widgets::clearable_search_box(&mut left, p, &mut self.filter, aurora_i18n::tr!("destinations-search"), w);
        }

        let body = Rect::from_min_max(Pos2::new(full.left(), bar.bottom()), full.max);
        if self.page == Page::Planet {
            // no field of its own: what the planet shows, in its place
            let bar = self.embedded.then_some(left);
            self.wide_planet(ui, p, guide, &cache, body, bar);
            self.cache = Some(cache);
            return;
        }
        let rail = Rect::from_min_size(body.min, Vec2::new(RAIL_W, body.height()));
        let panel = Rect::from_min_max(Pos2::new(body.right() - PANEL_W, body.top()), body.max);
        let centre = Rect::from_min_max(Pos2::new(rail.right(), body.top()), Pos2::new(panel.left(), body.bottom()));
        ui.painter().rect_filled(rail, 0.0, p.field.gamma_multiply(0.55));
        ui.painter().vline(rail.right(), rail.y_range(), stroke);
        ui.painter().rect_filled(panel, 0.0, p.field.gamma_multiply(0.35));
        ui.painter().vline(panel.left(), panel.y_range(), stroke);

        // the rail: the planet with every place, then the categories
        let mut r = ui.new_child(egui::UiBuilder::new().max_rect(rail.shrink2(Vec2::new(8.0, 10.0))));
        r.set_clip_rect(rail);
        self.rail_rows(&mut r, p, guide, &cache);
        // the cards
        let selected = self
            .selected
            .as_deref()
            .and_then(|s| cache.items.iter().position(|i| guide.categories[i.cat].places[i.idx].slug == s))
            .or(if cache.items.is_empty() { None } else { Some(0) });
        let mut chosen = None;
        let mut c = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(centre.shrink2(Vec2::new(12.0, 10.0)))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        c.set_clip_rect(centre);
        self.list_header(&mut c, p, &guide.categories, &cache, true, action);
        c.add_space(8.0);
        // the places found and the guide's cards scroll together, as in the
        // narrow window: above a list of cards that scrolls alone, they left
        // it no room in a low window or with a larger text. The cards leave
        // the scroll bar its strip: the last one of each row ran under it
        let width = widgets::scrolled_width(&c);
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("destinations-cards")
            .auto_shrink([false, false])
            .show(&mut c, |ui| {
                self.discover_block(
                    ui,
                    p,
                    crate::place_search::Limits {
                        recent: 2,
                        saved: 2,
                        region: 3,
                        destination: 0,
                    },
                );
                if !self.placeholder(ui, p, guide, cache.items.is_empty()) {
                    chosen = cards(ui, p, guide, &cache, selected, width);
                }
            });

        // the preview
        let mut v = ui.new_child(egui::UiBuilder::new().max_rect(panel.shrink(14.0)));
        v.set_clip_rect(panel);
        let mut same = None;
        if let Some(i) = selected {
            crate::ui::scroll_area::ScrollArea::vertical()
                .id_salt("destinations-preview")
                .auto_shrink([false, false])
                .show(&mut v, |ui| same = self.preview(ui, p, guide, env, &cache, &cache.items[i], action));
        }
        if let Some(i) = chosen {
            let it = &cache.items[i];
            self.selected = Some(guide.categories[it.cat].places[it.idx].slug.clone());
        }
        if let Some(slug) = same {
            self.selected = Some(slug);
        }
        self.cache = Some(cache);
    }

    /// Whether category `ci` is the one listed (on the planet too, after
    /// "Show on Earth"): none is while a search is.
    fn category_on(&self, cache: &Cache, ci: usize) -> bool {
        ci == cache.key.category && self.filter.trim().is_empty() && (self.page == Page::Guide || self.planet_list)
    }

    /// The rail's rows, with their counts: every place of the guide on the
    /// planet, then the categories. Either leaves the search.
    fn rail_rows(&mut self, ui: &mut egui::Ui, p: &Palette, guide: &DestinationGuide, cache: &Cache) {
        let (mut pick, mut all) = (None, false);
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("destinations-rail")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                let label = aurora_i18n::tr!("planet-all");
                let on = self.page == Page::Planet && !self.planet_lists(cache);
                all = widgets::rail_row(ui, p, "world-filled", p.violet_light, label, Some(cache.total), on, 0).clicked();
                ui.add_space(8.0);
                for &ci in &cache.shown {
                    let hot = guide.categories[ci].key == guide::HOT;
                    let (icon, tint) = if hot {
                        ("sparkles-filled", p.amber)
                    } else {
                        ("map-pin-filled", p.muted)
                    };
                    let on = self.category_on(cache, ci);
                    if widgets::rail_row(ui, p, icon, tint, &cache.labels[ci], Some(cache.counts[ci]), on, 0).clicked() {
                        pick = Some(ci);
                    }
                }
            });
        if all {
            self.show_all();
        }
        if let Some(ci) = pick {
            self.select_category(&guide.categories, ci);
        }
    }

    /// The widened window on the planet: space over the whole body, the
    /// globe in the middle, the categories and the picked place on glass
    /// cards floating over it (the author's mockup, 2026-12-03). `bar`: the
    /// toolbar's room for what it shows.
    fn wide_planet(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        guide: &mut DestinationGuide,
        cache: &Cache,
        body: Rect,
        bar: Option<egui::Ui>,
    ) {
        const MARGIN: f32 = 14.0;
        let list = self.planet_places(&guide.categories, cache);
        let heading = self.planet_lists(cache).then_some(cache.count_line.as_str());
        if let Some(mut bar) = bar {
            let all = |count| aurora_i18n::tr!("destinations-count", category = aurora_i18n::tr!("planet-all"), count = count);
            let shown = heading.map_or_else(|| all(list.len() as i64), str::to_owned);
            // (cut before the filters at its right, once the text is larger)
            bar.add(egui::Label::new(RichText::new(shown).size(12.0).color(p.muted)).truncate());
        }
        let left = Rect::from_min_size(
            body.min + Vec2::splat(MARGIN),
            Vec2::new(RAIL_W + 16.0, body.height() - 2.0 * MARGIN),
        );
        let right = Rect::from_min_max(
            Pos2::new(body.right() - MARGIN - PANEL_W, body.top() + MARGIN),
            Pos2::new(body.right() - MARGIN, body.bottom() - MARGIN),
        );
        let globe_area = Rect::from_min_max(
            Pos2::new(left.right() + MARGIN, body.top() + 46.0),
            Pos2::new(right.left() - MARGIN, body.bottom() - 52.0),
        );
        // the sky and the planet, first: everything floats over them
        self.planet.globe(ui, p, &guide.categories, &list, body, globe_area);
        let light = self.planet.light();
        // the layers and the count, over the top of the globe
        let mut top = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(Rect::from_min_max(
                    Pos2::new(globe_area.left(), body.top() + MARGIN),
                    Pos2::new(globe_area.right(), body.top() + 44.0),
                ))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        let behind = top.painter().add(egui::Shape::Noop);
        self.back_to_list(&mut top, p, cache);
        self.planet.layers(&mut top, p, &list);
        let row = top.min_rect().expand2(Vec2::new(8.0, 3.0));
        top.painter().set(behind, planet::backing(ui.ctx(), p, row, light));
        // the cards
        planet::glass_card(ui, p, left, light);
        let mut r = ui.new_child(egui::UiBuilder::new().max_rect(left.shrink2(Vec2::new(8.0, 10.0))));
        r.set_clip_rect(left);
        planet::glass_card(ui, p, right, light);
        let mut v = ui.new_child(egui::UiBuilder::new().max_rect(right.shrink(14.0)));
        v.set_clip_rect(right);
        let mut details = None;
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("destinations-planet-side")
            .auto_shrink([false, false])
            .show(&mut v, |ui| details = self.planet.side(ui, p, &list, &mut guide.pictures, heading));
        if let Some(planet::PlanetAction::Details(slug)) = details {
            self.details_of(&guide.categories, slug);
        }
        self.rail_rows(&mut r, p, guide, cache);
    }

    /// The previewed place; the slug of a place of the same category clicked.
    #[allow(clippy::too_many_arguments)]
    fn preview(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        guide: &mut DestinationGuide,
        env: &Env,
        cache: &Cache,
        item: &Item,
        action: &mut Option<Action>,
    ) -> Option<String> {
        let categories = &guide.categories;
        let pictures = &mut guide.pictures;
        let place = &categories[item.cat].places[item.idx];
        let width = ui.available_width();
        // the large photo, the card's picture until it came
        let photo = place.photo.as_deref().and_then(|u| pictures.texture(u, guide::PHOTO_SIDE));
        let tex = photo.or_else(|| place.card.as_deref().and_then(|u| pictures.texture(u, guide::CARD_SIDE)));
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 190.0), Sense::hover());
        place_card::picture(ui, p, tex.as_ref(), rect, 40.0);
        let language = aurora_i18n::language();
        if (self.people_line.0, self.people_line.1) != (place.population, language) {
            let line = aurora_i18n::tr!("destinations-people", count = place.population as i64);
            self.people_line = (place.population, language, line);
        }
        place_card::picture_pill(
            ui,
            p,
            Pos2::new(rect.left() + 10.0, rect.bottom() - 10.0),
            "user-filled",
            &self.people_line.2,
            12.0,
        );
        ui.add_space(10.0);
        small_label(ui, &item.kind, 11.5, p.muted);
        ui.add(
            egui::Label::new(
                RichText::new(&place.name)
                    .font(FontId::new(19.0, crate::ui::fonts::semibold(ui.ctx())))
                    .color(p.ink),
            )
            .wrap(),
        );
        if let Some(until) = &item.until {
            small_label(ui, until, 12.0, p.violet_pale);
        }
        ui.add_space(4.0);
        if !place.description.is_empty() {
            ui.add(egui::Label::new(RichText::new(&place.description).size(12.5).color(p.ink.gamma_multiply(0.86))).wrap());
            ui.add_space(4.0);
        }
        small_label(ui, &item.location, 11.5, p.muted);
        ui.add_space(8.0);
        let allowed = may_teleport(ui.ctx());
        if widgets::action_button_if(
            ui,
            p,
            "location-filled",
            aurora_i18n::tr!("common-teleport-3"),
            ActionKind::Primary,
            Vec2::new(width, 36.0),
            allowed,
        )
        .clicked()
        {
            teleport(ui.ctx(), place);
        }
        ui.add_space(4.0);
        let faces = [
            ("map", aurora_i18n::tr!("common-legacy-map")),
            ("world-filled", aurora_i18n::tr!("destinations-show-on-earth")),
        ];
        let [map, earth] = button_pair(ui, p, width, faces, None);
        if map {
            show_on_map(ui.ctx(), place);
        }
        if earth {
            // the planet with the places listed, this one picked
            self.show_on_earth();
            self.planet.pick(place);
        }
        let faces = [
            ("bookmark-filled", aurora_i18n::tr!("ui-places-create-landmark")),
            ("star-filled", aurora_i18n::tr!("common-add-to-favorites")),
        ];
        let elsewhere = (!here(env, place)).then(|| aurora_i18n::tr!("destinations-here-only"));
        let [landmark, favorite] = button_pair(ui, p, width, faces, elsewhere);
        if landmark || favorite {
            *action = Some(Action::Landmark { favorite });
        }
        let link = aurora_i18n::tr!("common-copy-slurl");
        if widgets::action_button(ui, p, "link-filled", link, ActionKind::Flat, Vec2::new(width, 30.0)).clicked() {
            copy_slurl(ui.ctx(), place);
        }
        ui.add_space(4.0);
        if ui
            .add(egui::Link::new(
                RichText::new(aurora_i18n::tr!("common-about-land"))
                    .size(12.0)
                    .color(p.violet_light),
            ))
            .clicked()
        {
            about_land(ui.ctx(), place);
        }
        ui.add_space(6.0);
        widgets::divider(ui, p);
        ui.add_space(4.0);
        small_label(ui, aurora_i18n::tr!("destinations-same-category"), 11.5, p.muted);
        // the most visited others of its category, the ratings applied
        let on = cache.key.ratings;
        let mut picked = None;
        let mut shown = 0;
        for other in categories[item.home]
            .places
            .iter()
            .filter(|o| o.slug != place.slug && rating_ok(o.rating, on))
            .take(SAME_CATEGORY)
        {
            shown += 1;
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 34.0), Sense::click());
            if resp.hovered() {
                ui.painter()
                    .rect_filled(rect, ui.visuals().window_corner_radius, p.raised.gamma_multiply(0.6));
            }
            let thumb = Rect::from_min_size(Pos2::new(rect.left() + 4.0, rect.center().y - 14.0), Vec2::new(44.0, 28.0));
            let tex = if ui.is_rect_visible(rect) {
                other.card.as_deref().and_then(|u| pictures.texture(u, guide::CARD_SIDE))
            } else {
                None
            };
            place_card::picture(ui, p, tex.as_ref(), thumb, 14.0);
            let count = other.population.to_string();
            let count_w = ui
                .painter()
                .layout_no_wrap(count.clone(), FontId::proportional(11.0), p.muted_dim)
                .size()
                .x;
            widgets::paint_elided(
                ui,
                &count,
                Pos2::new(rect.right() - 6.0 - count_w, rect.center().y),
                count_w + 1.0,
                FontId::proportional(11.0),
                p.muted_dim,
            );
            let name_left = thumb.right() + 8.0;
            let cut = widgets::paint_elided(
                ui,
                &other.name,
                Pos2::new(name_left, rect.center().y),
                (rect.right() - 14.0 - count_w - name_left).max(20.0),
                FontId::proportional(12.0),
                p.ink,
            );
            let resp = if cut { resp.on_hover_text(&other.name) } else { resp };
            if resp.clicked() {
                picked = Some(other.slug.clone());
            }
        }
        if shown == 0 {
            small_label(ui, aurora_i18n::tr!("destinations-no-same"), 12.0, p.muted_dim);
        }
        picked
    }
}

/// The grid of cards, three a row, `width` wide, in a list that scrolls:
/// only the rows on screen are drawn. The index of a card clicked.
fn cards(
    ui: &mut egui::Ui,
    p: &Palette,
    guide: &mut DestinationGuide,
    cache: &Cache,
    selected: Option<usize>,
    width: f32,
) -> Option<usize> {
    const ROW_GAP: f32 = 12.0;
    let card_w = ((width - CARD_GAP * (COLUMNS - 1) as f32) / COLUMNS as f32).floor().max(60.0);
    let pic_h = (card_w * 10.0 / 16.0).round();
    let card_h = pic_h + 44.0 + 2.0 * (card_lines(ui).2 - CARD_LINES);
    let rows = cache.items.len().div_ceil(COLUMNS);
    let categories = &guide.categories;
    let pictures = &mut guide.pictures;
    let mut clicked = None;
    let step = card_h + ROW_GAP;
    let height = (rows as f32 * step - ROW_GAP).max(0.0);
    let (grid, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let seen = ui.clip_rect();
    let first = ((seen.top() - grid.top()) / step).floor().max(0.0) as usize;
    let last = ((seen.bottom() - grid.top()) / step).ceil().max(0.0) as usize;
    for n in first * COLUMNS..(last * COLUMNS).min(cache.items.len()) {
        let item = &cache.items[n];
        let place = &categories[item.cat].places[item.idx];
        let at = Vec2::new((n % COLUMNS) as f32 * (card_w + CARD_GAP), (n / COLUMNS) as f32 * step);
        let rect = Rect::from_min_size(grid.min + at, Vec2::new(card_w, card_h));
        let resp = ui.interact(rect, ui.scope_id().with(("card", n)), Sense::click());
        let tex = place.card.as_deref().and_then(|u| pictures.texture(u, guide::CARD_SIDE));
        card(
            ui,
            p,
            rect,
            &resp,
            place,
            item,
            &cache.labels[item.home],
            tex.as_ref(),
            selected == Some(n),
        );
        if resp.clicked() {
            clicked = Some(n);
        }
        if resp.double_clicked() {
            teleport(ui.ctx(), place);
        }
    }
    clicked
}

/// Between a card's two lines, at the usual text size.
const CARD_LINES: f32 = 18.0;

/// The fonts of a card's two lines and what is between them: more once a
/// large text makes them taller, the card grows with it.
fn card_lines(ui: &egui::Ui) -> (FontId, FontId, f32) {
    let name = FontId::new(13.0, crate::ui::fonts::semibold(ui.ctx()));
    let under = FontId::proportional(11.5);
    let gap = widgets::two_lines_gap(ui, &name, &under, CARD_LINES);
    (name, under, gap)
}

#[allow(clippy::too_many_arguments)]
fn card(
    ui: &egui::Ui,
    p: &Palette,
    rect: Rect,
    resp: &egui::Response,
    place: &Place,
    item: &Item,
    category: &str,
    tex: Option<&egui::TextureHandle>,
    selected: bool,
) {
    let pic = Rect::from_min_size(rect.min, Vec2::new(rect.width(), (rect.width() * 10.0 / 16.0).round()));
    place_card::picture(ui, p, tex, pic, 28.0);
    let radius = ui.visuals().window_corner_radius;
    if selected {
        ui.painter()
            .rect_stroke(pic, radius, egui::Stroke::new(2.0, p.violet), egui::StrokeKind::Inside);
    } else if resp.hovered() {
        ui.painter()
            .rect_stroke(pic, radius, egui::Stroke::new(1.5, p.violet_light), egui::StrokeKind::Inside);
    }
    let badge = Rect::from_min_size(pic.min + Vec2::splat(6.0), Vec2::splat(18.0));
    widgets::paint_maturity_badge(
        ui.painter(),
        p,
        crate::ui::bars::maturity_name(place.rating),
        badge,
        widgets::inner_radius(ui.visuals()),
    );
    place_card::picture_pill(
        ui,
        p,
        Pos2::new(pic.left() + 6.0, pic.bottom() - 6.0),
        "user-filled",
        &item.people,
        11.0,
    );
    if item.visited {
        let text = aurora_i18n::tr!("destinations-visited");
        let w = place_card::picture_pill_width(ui, "", text, 10.0);
        place_card::picture_pill(ui, p, Pos2::new(pic.right() - 6.0 - w, pic.bottom() - 6.0), "", text, 10.0);
    }
    let (name, under, gap) = card_lines(ui);
    let name_y = pic.bottom() + 14.0 + 0.5 * (gap - CARD_LINES);
    let cut = widgets::paint_elided(
        ui,
        &place.name,
        Pos2::new(rect.left() + 1.0, name_y),
        rect.width() - 2.0,
        name,
        p.ink,
    );
    let (sub, color) = match &item.until {
        Some(u) => (u.as_str(), p.violet_pale),
        None => (category, p.muted),
    };
    widgets::paint_elided(
        ui,
        sub,
        Pos2::new(rect.left() + 1.0, name_y + gap),
        rect.width() - 2.0,
        under,
        color,
    );
    if cut {
        resp.clone().on_hover_text(&place.name);
    }
}

/// A row opened in place: its description, where it is, and its actions.
/// The opened row of the narrow window; true when "Show on Earth" was asked.
fn details(ui: &mut egui::Ui, p: &Palette, place: &Place, item: &Item, env: &Env, action: &mut Option<Action>) -> bool {
    let ctx = ui.ctx().clone();
    let mut earth = false;
    egui::Frame::NONE
        .inner_margin(egui::Margin {
            left: 10,
            right: 10,
            top: 2,
            bottom: 10,
        })
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            if !place.description.is_empty() {
                ui.add(egui::Label::new(RichText::new(&place.description).size(12.0).color(p.ink.gamma_multiply(0.86))).wrap());
            }
            small_label(ui, &item.location, 11.5, p.muted);
            let here_ok = here(env, place);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let side = 30.0;
                let tp_w = (ui.available_width() - 5.0 * (side + 6.0)).max(90.0);
                if widgets::action_button_if(
                    ui,
                    p,
                    "location-filled",
                    aurora_i18n::tr!("common-teleport-3"),
                    ActionKind::Primary,
                    Vec2::new(tp_w, side),
                    may_teleport(&ctx),
                )
                .clicked()
                {
                    teleport(&ctx, place);
                }
                if widgets::action_button(ui, p, "map", "", ActionKind::Flat, Vec2::splat(side))
                    .on_hover_text(aurora_i18n::tr!("common-legacy-map"))
                    .clicked()
                {
                    show_on_map(&ctx, place);
                }
                if widgets::action_button(ui, p, "world-filled", "", ActionKind::Flat, Vec2::splat(side))
                    .on_hover_text(aurora_i18n::tr!("destinations-show-on-earth"))
                    .clicked()
                {
                    earth = true;
                }
                let lm = widgets::action_button_if(ui, p, "bookmark-filled", "", ActionKind::Flat, Vec2::splat(side), here_ok)
                    .on_hover_text(aurora_i18n::tr!("ui-places-create-landmark"))
                    .on_disabled_hover_text(aurora_i18n::tr!("destinations-here-only"));
                if lm.clicked() {
                    *action = Some(Action::Landmark { favorite: false });
                }
                let fav = widgets::action_button_if(ui, p, "star-filled", "", ActionKind::Flat, Vec2::splat(side), here_ok)
                    .on_hover_text(aurora_i18n::tr!("common-add-to-favorites"))
                    .on_disabled_hover_text(aurora_i18n::tr!("destinations-here-only"));
                if fav.clicked() {
                    *action = Some(Action::Landmark { favorite: true });
                }
                let more = widgets::action_button(ui, p, "dots-filled", "", ActionKind::Flat, Vec2::splat(side))
                    .on_hover_text(aurora_i18n::tr!("ui-places-more"));
                menu::dropdown(&more, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                    if menu::item(ui, p, "link-filled", aurora_i18n::tr!("common-copy-slurl")) {
                        copy_slurl(&ctx, place);
                    }
                    if menu::item(ui, p, "info-circle-filled", aurora_i18n::tr!("common-about-land")) {
                        about_land(&ctx, place);
                    }
                });
            });
        });
    earth
}

pub mod lookup;
pub mod planet;
#[cfg(test)]
mod tests;
