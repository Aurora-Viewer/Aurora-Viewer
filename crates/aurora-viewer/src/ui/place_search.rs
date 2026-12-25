// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Second Life viewer] newview/llfloaterworldmap.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/lllocationinputctrl.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llnavigationbar.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/rlvactions.cpp, newview/rlvactions.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc.
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed here
// under GPL-3.0-or-later.
// Ported from MCD Next (MCDUnreal/Source/MCDNext/MCDPlaceSuggest.cpp,
// MCDUnreal/Source/MCDNext/MCDDestinations.cpp: QuickResults, QuickBody;
// the user's own logic, no Unreal Engine code),
// Copyright (C) 2026 novamcdowell (McDowells), contributed by the author under
// GPL-3.0-or-later.
// See NOTICE.md.

//! The one place search's list, as the Aurora style's location field and
//! the quick place search (Ctrl+J) show it: Recently visited, Landmarks,
//! Regions and Destinations (with their picture), each best first, then
//! "Search everything for … in Discover". The arrows choose a row, Enter or
//! a click takes it (MCD Next's PlaceSuggest and QuickResults). The hits
//! are `place_search`'s, over the index the app publishes.
//!
//! Typing only searches what the viewer already holds: nothing goes to the
//! grid while the text changes, as in the Legacy Viewer's location field
//! (LLLocationInputCtrl::onTextEntry / onLocationPrearrange, local only).
//! The grid is asked by deliberate actions alone:
//! - Enter with no row chosen: a SLURL or coordinates go as typed; any other
//!   text is looked up once by name and teleported to, or opens Discover on
//!   it when no region has that name (LLNavigationBar::onLocationSelection,
//!   onRegionNameResponse and invokeSearch, SearchFromAddressBar on);
//! - the row "Find regions named …" of the location field and of Ctrl+J:
//!   one MapNameRequest for the text, as the world map's Search button
//!   (LLFloaterWorldMap::onLocationCommit); the regions it finds join the
//!   list.
//!
//! A row the agent may not teleport to under RLVa (@tplm for a landmark,
//! @tploc or @unsit for a place) is greyed and cannot be taken, as the
//! Legacy Viewer greys its place windows' Teleport button; the app's
//! teleport refuses it anyway (`World::rlva_allows_command`).
//!
//! The pictures are the Destination Guide's (`destination_guide.rs`), asked
//! through `picture`: the app hands them over from the guide each frame.

use crate::place_search::{self, Candidate, Index, Limits, Source, Target};
use crate::theme::Palette;
use crate::ui::{menu, place_card, widgets};
use egui::{FontId, Pos2, Rect, Sense, Vec2};
use std::collections::HashMap;
use std::sync::Arc;

/// What the list asks the app to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Pick {
    /// Go to a hit.
    Go(Target),
    /// Open Discover (the Destinations window) on this text.
    Discover(String),
    /// Teleport to the text as typed: a SLURL, Region/x/y/z, coordinates.
    Typed(String),
    /// Enter on a text that is no SLURL and no region the viewer knows: the
    /// region of that name is looked up once and teleported to, else
    /// Discover opens on the text (the Legacy Viewer's location bar).
    Lookup(String),
    /// "Find regions named …": one region lookup by name, the list stays.
    FindRegions(String),
}

/// Whether a target may be teleported to now (RLVa): published by the app
/// each frame, read by every list and window that offers a teleport.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gate {
    /// RlvActions::canTeleportToLocation (no @tploc, free to stand up).
    pub location: bool,
    /// A landmark's teleport (no @tplm, free to stand up).
    pub landmark: bool,
}

impl Default for Gate {
    fn default() -> Self {
        Gate {
            location: true,
            landmark: true,
        }
    }
}

impl Gate {
    pub fn allows(&self, target: &Target) -> bool {
        match target {
            Target::Landmark(_) => self.landmark,
            _ => self.location,
        }
    }

    /// Whether a pick may go ahead: a teleport the gate refuses is dropped
    /// (Enter's lookup then only opens Discover: nothing is asked of the
    /// grid for a teleport that cannot happen).
    pub fn filter(&self, pick: Pick) -> Option<Pick> {
        match pick {
            Pick::Go(t) => self.allows(&t).then_some(Pick::Go(t)),
            Pick::Typed(t) => self.location.then_some(Pick::Typed(t)),
            Pick::Lookup(t) if !self.location => Some(Pick::Discover(t)),
            other => Some(other),
        }
    }
}

fn gate_id() -> egui::Id {
    egui::Id::unique("aurora_place_search_gate")
}

pub fn publish_gate(ctx: &egui::Context, gate: Gate) {
    ctx.data_mut(|d| d.insert_temp(gate_id(), gate));
}

/// The gate as the world says it now (RLVa).
pub fn gate_of(world: &crate::world::World) -> Gate {
    Gate {
        location: world.rlva_can_teleport_location(),
        landmark: world.rlva_can_teleport_landmark(),
    }
}

pub fn gate(ctx: &egui::Context) -> Gate {
    ctx.data(|d| d.get_temp::<Gate>(gate_id())).unwrap_or_default()
}

/// One row of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowKind {
    /// `hits[i]`.
    Hit(usize),
    /// One region lookup for the text (the location field and Ctrl+J).
    FindRegions,
    Discover,
}

/// What a list remembers between frames: its rows, made again only when the
/// text or the index change, and the one the arrows chose.
#[derive(Clone, Default)]
pub struct Picker {
    key: Option<(String, u64)>,
    /// The hits shown, by section, best first in each.
    hits: Arc<[Candidate]>,
    /// The region the viewer knows by exactly the text.
    named: Option<Target>,
    rows: Vec<RowKind>,
    /// Chosen with the arrows (None: no row, Enter decides by the text).
    chosen: Option<usize>,
    /// The hit chosen when the index last changed, and the revision that
    /// still has its place.
    still_there: Option<(usize, u64)>,
    /// The arrows moved the choice this frame (the row scrolls into view).
    moved: bool,
    /// The list offers "Find regions named …" (the location field, Ctrl+J;
    /// not the Search window's "All", whose text may name people or groups).
    find_regions: bool,
}

impl Picker {
    pub fn load(ctx: &egui::Context, id: egui::Id) -> Picker {
        ctx.data(|d| d.get_temp::<Picker>(id)).unwrap_or_default()
    }

    /// A list that offers "Find regions named …".
    pub fn with_region_lookup(mut self) -> Picker {
        self.find_regions = true;
        self
    }

    pub fn store(self, ctx: &egui::Context, id: egui::Id) {
        ctx.data_mut(|d| d.insert_temp(id, self));
    }

    /// The hits for `text`.
    pub fn refresh(&mut self, index: &Index, text: &str, limits: &Limits) {
        let key = (text.trim().to_owned(), index.revision);
        if self.key.as_ref() == Some(&key) {
            return;
        }
        let same_text = self.key.as_ref().is_some_and(|k| k.0 == key.0);
        let mut chosen = self.chosen.and_then(|c| self.rows.get(c).copied()).filter(|_| same_text);
        if let Some(RowKind::Hit(i)) = chosen {
            // a place chosen stays under the arrows: the list keeps its rows,
            // or a region found meanwhile would put another one there for
            // Enter
            let there = |c: &Candidate| self.hits.get(i).is_some_and(|hit| hit.target == c.target);
            if self.still_there == Some((i, key.1)) || index.candidates.iter().any(there) {
                self.still_there = Some((i, key.1));
                return;
            }
            // gone (its region is down, its landmark deleted): no row chosen,
            // rather than the one that takes its row
            chosen = None;
        }
        let results = index.search(&key.0, limits);
        let candidate = |i: usize| results.hits.get(i).and_then(|h| index.candidates.get(h.index));
        self.hits = (0..results.hits.len()).filter_map(candidate).cloned().collect();
        self.named = results
            .top
            .and_then(candidate)
            .filter(|c| c.source == Source::Region)
            .map(|c| c.target.clone());
        self.rows = (0..self.hits.len()).map(RowKind::Hit).collect();
        if !key.0.is_empty() && !place_search::is_direct_location(&key.0) {
            if self.find_regions && results.top.is_none() && place_search::could_be_region(&key.0) {
                self.rows.push(RowKind::FindRegions);
            }
            self.rows.push(RowKind::Discover);
        }
        self.chosen = chosen.and_then(|row| self.rows.iter().position(|r| *r == row));
        self.key = Some(key);
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// A list opened again starts with no row chosen.
    pub fn drop_choice(&mut self) {
        self.chosen = None;
    }

    /// The arrows move the choice. Read before the field, which would take
    /// them, and only while the list is shown: nobody chooses a row they do
    /// not see. The field keeps the keyboard.
    pub fn arrows(&mut self, ui: &egui::Ui, field: egui::Id) {
        let n = self.rows.len();
        if n == 0 {
            return;
        }
        let none = egui::Modifiers::NONE;
        let (down, up) = ui.input_mut(|i| {
            (
                i.count_and_consume_key(none, egui::Key::ArrowDown),
                i.count_and_consume_key(none, egui::Key::ArrowUp),
            )
        });
        for _ in 0..down {
            self.chosen = Some(self.chosen.map_or(0, |c| (c + 1) % n));
        }
        for _ in 0..up {
            self.chosen = Some(self.chosen.map_or(n - 1, |c| (c + n - 1) % n));
        }
        self.moved = down + up > 0;
        if self.moved {
            ui.ctx().memory_mut(|m| {
                m.request_focus(field);
                m.move_focus(egui::FocusDirection::None);
            });
        }
    }

    /// What Enter takes. Read after the field, which then has all that was
    /// typed before it: the row chosen; else (MCD Next's location field and
    /// Ctrl+J) the region the viewer knows by exactly that name, a SLURL or
    /// coordinates as typed, and any other text is looked up by name, as
    /// Firestorm's location bar does (`Pick::Lookup`). None for no text and
    /// for what RLVa refuses.
    pub fn enter(&self, ctx: &egui::Context, text: &str) -> Option<Pick> {
        let t = text.trim();
        let pick = if let Some(row) = self.chosen.and_then(|c| self.rows.get(c)) {
            self.pick(*row, t)
        } else if t.is_empty() {
            return None;
        } else if let Some(region) = &self.named {
            Pick::Go(region.clone())
        } else if place_search::is_direct_location(t) {
            Pick::Typed(t.to_owned())
        } else {
            Pick::Lookup(t.to_owned())
        };
        gate(ctx).filter(pick)
    }

    fn pick(&self, row: RowKind, text: &str) -> Pick {
        let text = text.trim().to_owned();
        match row {
            RowKind::Hit(i) => self.hits.get(i).map_or(Pick::Discover(text), |c| Pick::Go(c.target.clone())),
            RowKind::FindRegions => Pick::FindRegions(text),
            RowKind::Discover => Pick::Discover(text),
        }
    }

    /// The sections and their rows in a scrolling list; the row clicked.
    pub fn show(&mut self, ui: &mut egui::Ui, p: &Palette, text: &str, max_height: f32) -> Option<Pick> {
        let mut picked = None;
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("place_search_rows")
            .max_height(max_height)
            .auto_shrink([false, true])
            .show(ui, |ui| picked = self.rows(ui, p, text));
        picked
    }

    /// The sections and their rows, in the ui as it is (a list that
    /// scrolls of its own: the Search window's "All"), as wide as it: a
    /// longer row is cut, and neither widens the window nor runs over what
    /// stands beside the list.
    pub fn rows(&mut self, ui: &mut egui::Ui, p: &Palette, text: &str) -> Option<Pick> {
        let width = ui.available_width();
        menu::fixed_width(ui, width, |ui| self.rows_inside(ui, p, text))
    }

    fn rows_inside(&mut self, ui: &mut egui::Ui, p: &Palette, text: &str) -> Option<Pick> {
        let mut picked = None;
        let moved = std::mem::take(&mut self.moved);
        let gate = gate(ui.ctx());
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut section = None;
        for (r, row) in self.rows.iter().enumerate() {
            let chosen = self.chosen == Some(r);
            let resp = match *row {
                RowKind::Hit(i) => {
                    let Some(c) = self.hits.get(i) else { continue };
                    if section != Some(c.source) {
                        section = Some(c.source);
                        menu::heading(ui, p, section_title(c.source));
                    }
                    let allowed = gate.allows(&c.target);
                    ui.add_enabled_ui(allowed, |ui| hit_row(ui, p, c, chosen)).inner
                }
                RowKind::FindRegions => {
                    menu::heading(ui, p, aurora_i18n::tr!("place-search-actions"));
                    let label = aurora_i18n::tr!("place-search-find-regions", text = text.trim().to_owned());
                    menu::hinted_row(
                        ui,
                        p,
                        "world-search",
                        &label,
                        aurora_i18n::tr!("place-search-find-regions-detail"),
                        chosen,
                    )
                }
                RowKind::Discover => {
                    if !self.rows.contains(&RowKind::FindRegions) {
                        menu::heading(ui, p, aurora_i18n::tr!("place-search-actions"));
                    }
                    let label = aurora_i18n::tr!("place-search-discover", text = text.trim().to_owned());
                    menu::hinted_row(
                        ui,
                        p,
                        "search-filled",
                        &label,
                        aurora_i18n::tr!("place-search-discover-detail"),
                        chosen,
                    )
                }
            };
            if chosen && moved {
                resp.scroll_to_me(None);
            }
            if resp.clicked() {
                picked = gate.filter(self.pick(*row, text));
            }
        }
        picked
    }
}

/// The places the Search window's "All" shows above the directories: the
/// best match and the places visited lately, the landmarks, the regions
/// and the guide's destinations the text finds (the one place search).
pub fn all_sections(ui: &mut egui::Ui, p: &Palette, text: &str) -> Option<Pick> {
    let ctx = ui.ctx().clone();
    if text.trim().is_empty() {
        return None;
    }
    mark_active(&ctx);
    let index = place_search::index(&ctx);
    let id = egui::Id::unique("search_all_places");
    let mut picker = Picker::load(&ctx, id);
    let limits = Limits {
        recent: 2,
        saved: 2,
        region: 3,
        destination: 4,
    };
    // local only: the text of "All" may name people or groups, and is never
    // sent as a region name
    picker.refresh(&index, text, &limits);
    let pick = if picker.is_empty() { None } else { picker.rows(ui, p, text) };
    picker.store(&ctx, id);
    pick
}

pub fn section_title(s: Source) -> &'static str {
    match s {
        Source::Recent => aurora_i18n::tr!("place-search-recent"),
        Source::Saved => aurora_i18n::tr!("place-search-landmarks"),
        Source::Region => aurora_i18n::tr!("place-search-regions"),
        Source::Destination => aurora_i18n::tr!("place-search-destinations"),
    }
}

pub fn source_icon(s: Source) -> &'static str {
    match s {
        Source::Recent => "history",
        Source::Saved => "map-pin-filled",
        Source::Region => "map",
        Source::Destination => "sparkles-filled",
    }
}

/// The second line of a hit: its region, rating and people.
pub fn detail(c: &Candidate) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !c.region.is_empty() && !c.region.eq_ignore_ascii_case(&c.name) {
        parts.push(c.region.clone());
    }
    if let Some(r) = c.rating {
        parts.push(crate::ui::bars::maturity_name(r).to_owned());
    }
    if let Some(n) = c.population
        && n > 0
    {
        parts.push(aurora_i18n::tr!("place-search-people", count = n as i64));
    }
    parts.join(" · ")
}

const PICTURE_ROW_H: f32 = 40.0;
/// From the middle of its first line to the middle of its second one.
const LINE_GAP: f32 = 16.0;
const THUMB: Vec2 = Vec2::new(52.0, 32.0);

/// A hit's row: a picture for a destination, an icon for the others.
fn hit_row(ui: &mut egui::Ui, p: &Palette, c: &Candidate, chosen: bool) -> egui::Response {
    if c.source != Source::Destination {
        return menu::suggestion_row(ui, p, source_icon(c.source), &c.name, &detail(c), chosen);
    }
    let (name, under) = (FontId::proportional(12.5), FontId::proportional(11.0));
    // a larger text spreads the lines, and the row grows by the difference
    let gap = widgets::two_lines_gap(ui, &name, &under, LINE_GAP);
    let height = PICTURE_ROW_H + gap - LINE_GAP;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let radius = ui.visuals().window_corner_radius;
    if chosen || resp.hovered() {
        ui.painter()
            .rect_filled(rect, radius, p.raised.gamma_multiply(if chosen { 0.9 } else { 0.6 }));
    }
    let thumb = Rect::from_min_size(Pos2::new(rect.left() + 6.0, rect.center().y - THUMB.y / 2.0), THUMB);
    let tex = c.picture.as_deref().and_then(|u| picture(ui.ctx(), u));
    place_card::picture(ui, p, tex.as_ref(), thumb, 14.0);
    let left = thumb.right() + 10.0;
    let room = (rect.right() - 8.0 - left).max(20.0);
    let cut = widgets::paint_elided(ui, &c.name, Pos2::new(left, rect.center().y - gap / 2.0), room, name, p.ink);
    widgets::paint_elided(ui, &detail(c), Pos2::new(left, rect.center().y + gap / 2.0), room, under, p.muted);
    if cut { resp.on_hover_text(&c.name) } else { resp }
}

// ------------------------------------------------------------ pictures

#[derive(Clone, Default)]
struct Pictures {
    ready: HashMap<String, egui::TextureHandle>,
    wanted: Vec<String>,
}

fn pictures_id() -> egui::Id {
    egui::Id::unique("aurora_place_search_pictures")
}

/// A destination's card picture for a row on screen; the first ask has the
/// app fetch it from the guide (`serve_pictures`).
pub fn picture(ctx: &egui::Context, url: &str) -> Option<egui::TextureHandle> {
    ctx.data_mut(|d| {
        let pics = d.get_temp_mut_or_default::<Pictures>(pictures_id());
        if let Some(t) = pics.ready.get(url) {
            return Some(t.clone());
        }
        if !pics.wanted.iter().any(|u| u == url) {
            pics.wanted.push(url.to_owned());
        }
        None
    })
}

/// The pictures asked since the last frame, from the guide.
pub fn serve_pictures(ctx: &egui::Context, guide: &mut crate::destination_guide::DestinationGuide) {
    let wanted = ctx.data_mut(|d| std::mem::take(&mut d.get_temp_mut_or_default::<Pictures>(pictures_id()).wanted));
    if wanted.is_empty() {
        return;
    }
    let mut ready = Vec::new();
    let mut waiting = Vec::new();
    for url in wanted {
        match guide.pictures.texture(&url, crate::destination_guide::CARD_SIDE) {
            Some(t) => ready.push((url, t)),
            None => waiting.push(url),
        }
    }
    ctx.data_mut(|d| {
        let pics = d.get_temp_mut_or_default::<Pictures>(pictures_id());
        // a few hundred small pictures at most; the guide keeps the textures
        if pics.ready.len() > 200 {
            pics.ready.clear();
        }
        pics.ready.extend(ready);
        pics.wanted.extend(waiting);
    });
}

/// Lets the pictures go (the guide let them go too).
pub fn drop_pictures(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove_temp::<Pictures>(pictures_id()));
}

// ---------------------------------------------------------------- usage

fn active_id() -> egui::Id {
    egui::Id::unique("aurora_place_search_active")
}

/// A search list is on screen this frame: the guide is wanted.
pub fn mark_active(ctx: &egui::Context) {
    // the frame number first: the context is locked inside `data_mut`
    let frame = ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT);
    ctx.data_mut(|d| d.insert_temp(active_id(), frame));
}

/// A search list was on screen last frame or this one.
pub fn active(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<u64>(active_id()))
        .is_some_and(|f| ctx.cumulative_frame_nr_for(egui::ViewportId::ROOT).saturating_sub(f) <= 1)
}

/// What the bar or the app does for a pick.
pub fn bar_action(pick: Pick) -> crate::ui::bars::BarAction {
    use crate::ui::bars::BarAction;
    // a link of this grid, which is read back as the place it names whatever
    // the name looks like ("Club 24/7") and whatever RLVa hides (`make`)
    let link = |region: &str, pos| crate::slurl::make_on(None, region, pos);
    match pick {
        Pick::Go(Target::History(item)) => BarAction::TeleportSavedPlace(item),
        Pick::Go(Target::Session {
            region,
            handle,
            position,
            grid,
        }) => BarAction::TeleportPlace {
            region,
            handle,
            position,
            grid,
        },
        Pick::Go(Target::Landmark(asset)) => BarAction::TeleportLandmark(asset),
        Pick::Go(Target::Region(name)) => BarAction::TeleportTo(link(&name, glam::Vec3::new(128.0, 128.0, 0.0))),
        // the guide's teleport link, as its page and Discover give it
        Pick::Go(Target::Guide { region, pos, .. }) => BarAction::TeleportTo(link(&region, pos)),
        Pick::Discover(text) => BarAction::Discover(text),
        Pick::Typed(text) | Pick::Lookup(text) => BarAction::LookUpPlace(text),
        Pick::FindRegions(text) => BarAction::FindRegions(text),
    }
}

// ------------------------------------------------------- picks from windows

fn requests_id() -> egui::Id {
    egui::Id::unique("aurora_place_search_requests")
}

/// A place picked in a window (Discover): the app acts on it as on the
/// location field's (`bar_action`).
pub fn request(ctx: &egui::Context, pick: Pick) {
    ctx.data_mut(|d| d.insert_temp(requests_id(), Some(pick)));
}

pub fn take_request(ctx: &egui::Context) -> Option<Pick> {
    ctx.data_mut(|d| d.remove_temp::<Option<Pick>>(requests_id())).flatten()
}

// ------------------------------------------------------ quick place search

/// The quick place search (World › Quick Place Search, Ctrl+J): a field over
/// the world and the same list as the location field. Port of MCD Next's
/// `quick_place` (MCDDestinations.cpp QuickBody / QuickResults).
#[derive(Default)]
pub struct QuickPlace {
    pub open: bool,
    text: String,
    /// The field takes the keyboard on the first frame.
    focus: bool,
}

const QUICK_WIDTH: f32 = 560.0;
/// The room kept around the window on a small screen, its frame included.
const QUICK_EDGE: f32 = 64.0;
/// Its title, field and keys, before they were first drawn.
const QUICK_REST: f32 = 130.0;

impl QuickPlace {
    pub fn toggle(&mut self) {
        if self.open {
            self.close();
        } else {
            self.open_with(String::new());
        }
    }

    pub fn open_with(&mut self, text: String) {
        self.open = true;
        self.text = text;
        self.focus = true;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.text.clear();
    }

    /// The modal, while open; what was picked.
    pub fn show(&mut self, ctx: &egui::Context, p: &Palette) -> Option<Pick> {
        if !self.open {
            return None;
        }
        mark_active(ctx);
        let index = place_search::index(ctx);
        let limits = Limits {
            recent: 4,
            saved: 3,
            region: 4,
            destination: 5,
        };
        let id = egui::Id::unique("quick_place_search");
        let picker_id = id.with("picker");
        let field_id = id.with("field");
        let mut picker = Picker::load(ctx, picker_id).with_region_lookup();
        if self.focus {
            picker.drop_choice();
        }
        picker.refresh(&index, &self.text, &limits);
        let mut picked = None;
        // no larger than the screen: its title and its keys stay on it
        let screen = ctx.content_rect().size();
        let width = QUICK_WIDTH.min(screen.x - QUICK_EDGE);
        let rest_key = id.with("rest");
        let rest = ctx.data(|d| d.get_temp::<f32>(rest_key)).unwrap_or(QUICK_REST);
        let list_height = (screen.y - QUICK_EDGE - rest).clamp(120.0, 420.0);
        let resp = widgets::Modal::new(id).show(ctx, |ui| {
            ui.set_width(width);
            ui.horizontal(|ui| {
                widgets::glyph(ui, "search-filled", p.ink, 18.0);
                ui.label(
                    egui::RichText::new(aurora_i18n::tr!("place-search-quick-title"))
                        .font(FontId::new(16.0, crate::ui::fonts::semibold(ui.ctx())))
                        .color(p.ink),
                );
            });
            ui.add_space(8.0);
            let last_field = ui.ctx().data(|d| d.get_temp::<egui::Id>(field_id));
            if let Some(f) = last_field
                && ui.memory(|m| m.has_focus(f))
            {
                picker.arrows(ui, f);
            }
            let field = ui
                .horizontal(|ui| {
                    widgets::pills::icon_field(
                        ui,
                        p,
                        "search-filled",
                        &mut self.text,
                        aurora_i18n::tr!("place-search-quick-hint"),
                        width,
                    )
                })
                .inner;
            // the field's own id, which the keys follow next frame
            ui.ctx().data_mut(|d| d.insert_temp(field_id, field.id));
            if self.focus {
                field.request_focus();
                self.focus = !field.has_focus();
            }
            picker.refresh(&index, &self.text, &limits);
            ui.add_space(6.0);
            let list_top = ui.cursor().top();
            if !picker.is_empty()
                && let Some(pick) = picker.show(ui, p, &self.text, list_height)
            {
                picked = Some(pick);
            } else if picker.is_empty() {
                ui.label(
                    egui::RichText::new(aurora_i18n::tr!("place-search-quick-empty"))
                        .size(12.0)
                        .color(p.muted),
                );
            }
            let list = ui.cursor().top() - list_top;
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(aurora_i18n::tr!("place-search-quick-keys"))
                    .size(11.0)
                    .color(p.muted_dim),
            );
            let rest = ui.min_rect().height() - list;
            ui.ctx().data_mut(|d| d.insert_temp(rest_key, rest));
            field
        });
        let close = resp.should_close();
        let field = resp.inner;
        let enter = field.lost_focus() && ctx.input(|i| i.key_pressed(egui::Key::Enter));
        if picked.is_none() && enter {
            picked = picker.enter(ctx, &self.text);
        }
        picker.store(ctx, picker_id);
        // "Find regions named …" keeps the list open for the answers; a row
        // refused (RLVa), and Enter with nothing typed, keep it too
        let asks = matches!(picked, Some(Pick::FindRegions(_)));
        if asks || (enter && picked.is_none()) {
            field.request_focus();
        }
        if asks {
            return picked;
        }
        if picked.is_some() || close {
            self.close();
        }
        picked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::place_search::Candidate;

    fn index() -> Index {
        let region = |name: &str| Candidate::new(Source::Region, name, name, Target::Region(name.to_owned()));
        let landmark = Candidate::new(Source::Saved, "My hideout", "", Target::Landmark(uuid::Uuid::from_u128(7)));
        Index::new(vec![region("Lantern Isle"), region("Harbourmoor"), landmark], 1)
    }

    #[test]
    fn typing_never_asks_the_grid_and_only_a_lookup_list_offers_find_regions() {
        let index = index();
        let limits = Limits::default();
        // the location field and Ctrl+J: "Find regions named …" for a text
        // no known region has exactly
        let mut field = Picker::default().with_region_lookup();
        field.refresh(&index, "lant", &limits);
        assert!(field.rows.contains(&RowKind::FindRegions));
        assert_eq!(field.pick(RowKind::FindRegions, "lant"), Pick::FindRegions("lant".into()));
        // an exact region needs no lookup
        field.refresh(&index, "Lantern Isle", &limits);
        assert!(!field.rows.contains(&RowKind::FindRegions));
        // a SLURL or coordinates: neither lookup nor Discover
        field.refresh(&index, "Ahern/128/128/20", &limits);
        assert!(field.rows.is_empty());
        // Search's "All" (people, groups…): never a region lookup
        let mut all = Picker::default();
        all.refresh(&index, "john smith", &limits);
        assert!(!all.rows.contains(&RowKind::FindRegions));
        assert_eq!(all.rows.last(), Some(&RowKind::Discover));
    }

    #[test]
    fn enter_teleports_to_a_known_region_else_looks_the_name_up() {
        let index = index();
        let ctx = egui::Context::default();
        let enter = |text: &str| {
            let mut list = Picker::default();
            list.refresh(&index, text, &Limits::default());
            list.enter(&ctx, text)
        };
        assert_eq!(enter("harbourmoor"), Some(Pick::Go(Target::Region("Harbourmoor".into()))));
        assert_eq!(enter("harbormor"), Some(Pick::Lookup("harbormor".into())));
        assert_eq!(enter("Ahern/128/128/20"), Some(Pick::Typed("Ahern/128/128/20".into())));
        assert_eq!(enter("  "), None);
    }

    /// Regions arrive in the index while the arrows are on a row: Enter goes
    /// to the place they chose, not to the one that took its row.
    #[test]
    fn the_place_chosen_stays_chosen_while_the_index_grows() {
        let ctx = egui::Context::default();
        let region = |name: &str| Candidate::new(Source::Region, name, name, Target::Region(name.to_owned()));
        let before = Index::new(vec![region("Harbour Point"), region("Harbour Quay")], 1);
        let after = Index::new(vec![region("Harbour"), region("Harbour Point"), region("Harbour Quay")], 2);
        let limits = Limits::default();
        let go = |name: &str| Some(Pick::Go(Target::Region(name.to_owned())));
        let mut list = Picker::default().with_region_lookup();
        list.refresh(&before, "harbour", &limits);
        list.chosen = Some(1);
        assert_eq!(list.enter(&ctx, "harbour"), go("Harbour Quay"));
        list.refresh(&after, "harbour", &limits);
        assert_eq!(list.enter(&ctx, "harbour"), go("Harbour Quay"));
        // the place itself is gone: its row goes, and the choice does not
        // pass to the one that takes it
        let without = Index::new(vec![region("Harbour Bay"), region("Harbour Point"), region("Harbour Rock")], 3);
        list.refresh(&without, "harbour", &limits);
        assert_eq!((list.chosen, list.hits.len()), (None, 3));
        assert_eq!(list.enter(&ctx, "harbour"), Some(Pick::Lookup("harbour".into())));
        list.chosen = Some(1);
        // no row chosen: the new regions join at once
        list.drop_choice();
        list.refresh(&after, "harbour", &limits);
        assert_eq!(list.hits.len(), 3);
        assert_eq!(list.enter(&ctx, "harbour"), go("Harbour"));
        // "Search everything …" chosen: found again below the new rows
        list.refresh(&before, "harb", &limits);
        list.chosen = list.rows.iter().position(|r| *r == RowKind::Discover);
        list.refresh(&after, "harb", &limits);
        assert_eq!(list.enter(&ctx, "harb"), Some(Pick::Discover("harb".into())));
        // another text: another list, no row chosen
        list.refresh(&after, "harbour", &limits);
        assert_eq!(list.chosen, None);
    }

    /// A larger text size: a destination's two lines stay apart, inside
    /// their row.
    #[test]
    fn a_destinations_row_grows_with_the_text() {
        fn texts(shape: &egui::Shape, out: &mut Vec<Rect>) {
            match shape {
                egui::Shape::Text(t) => out.push(t.visual_bounding_rect()),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| texts(s, out)),
                _ => {}
            }
        }
        let mut hit = Candidate::new(
            Source::Destination,
            "Lantern Isle",
            "Harbourmoor",
            Target::Region("Harbourmoor".into()),
        );
        hit.population = Some(12);
        for size in [1.0, 2.0] {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, size);
            crate::ui::fonts::apply(&ctx, crate::ui::fonts::DEFAULT);
            let mut row = Rect::NOTHING;
            let mut frame = || {
                let out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    row = hit_row(ui, &theme.palette(), &hit, false).rect;
                });
                crate::ui::login::test_output(out)
            };
            frame();
            let mut lines = Vec::new();
            frame().shapes.iter().for_each(|s| texts(&s.shape, &mut lines));
            let [name, under] = lines[..] else { panic!("{lines:?}") };
            assert!(
                name.bottom() <= under.top() && row.contains_rect(name) && row.contains_rect(under),
                "{size}: {row} {name} {under}"
            );
            assert_eq!(row.height() == PICTURE_ROW_H, size == 1.0, "{size}: {row}");
        }
    }

    /// The list is as wide as its room: a long name, a long detail or a
    /// larger text is cut in its row (Search's "All" has the details beside
    /// it, the quick place search its field above).
    #[test]
    fn the_rows_keep_to_the_width_of_their_list() {
        const ROOM: Rect = Rect::from_min_max(Pos2::ZERO, Pos2::new(320.0, 700.0));
        let long = "Lantern House of the Long Road by the Northern Harbour";
        let saved = Candidate::new(Source::Saved, long, long, Target::Landmark(uuid::Uuid::from_u128(7)));
        let index = Index::new(vec![saved], 1);
        for size in [1.0, 1.6] {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, size);
            crate::ui::fonts::apply(&ctx, crate::ui::fonts::DEFAULT);
            let mut picker = Picker::default().with_region_lookup();
            picker.refresh(&index, "lantern", &Limits::default());
            assert_eq!(picker.rows.len(), 3, "the landmark and the two searches");
            let mut used = Rect::NOTHING;
            for _ in 0..2 {
                let out = ctx.run_ui(egui::RawInput::default(), |ui| {
                    let mut list = ui.new_child(egui::UiBuilder::new().max_rect(ROOM));
                    picker.rows(&mut list, &theme.palette(), "lantern");
                    used = list.min_rect();
                });
                crate::ui::login::test_output(out);
            }
            assert!(used.width() <= ROOM.width() + 0.5, "{size}: {used:?}");
        }
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// Ctrl+J by the keyboard: the list opens with no row chosen, and Enter
    /// takes what was typed up to it, in the same frame too (a slow frame
    /// holds several keys).
    #[test]
    fn the_quick_place_search_by_the_keyboard() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        place_search::publish(&ctx, Arc::new(index()));
        let mut time = 0.0;
        let mut frame = |quick: &mut QuickPlace, events: Vec<egui::Event>| {
            time += 0.1;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1000.0, 700.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut picked = None;
            crate::ui::login::test_output(ctx.run_ui(input, |ui| picked = quick.show(ui.ctx(), &p)));
            picked
        };
        let mut quick = QuickPlace::default();
        let hideout = Some(Pick::Go(Target::Landmark(uuid::Uuid::from_u128(7))));
        // the landmark, listed before anything is typed, by the arrows
        quick.open_with(String::new());
        for _ in 0..4 {
            assert_eq!(frame(&mut quick, vec![]), None);
        }
        frame(&mut quick, vec![key(egui::Key::ArrowDown)]);
        // closed and opened again: no row is chosen, Enter goes nowhere and
        // the field keeps the keyboard
        quick.close();
        frame(&mut quick, vec![]);
        quick.open_with(String::new());
        for _ in 0..4 {
            frame(&mut quick, vec![]);
        }
        assert_eq!(frame(&mut quick, vec![key(egui::Key::Enter)]), None);
        assert!(quick.open);
        frame(&mut quick, vec![key(egui::Key::ArrowDown)]);
        assert_eq!(frame(&mut quick, vec![key(egui::Key::Enter)]), hideout);
        assert!(!quick.open);
        // typed and entered within one frame
        quick.open_with(String::new());
        for _ in 0..4 {
            frame(&mut quick, vec![]);
        }
        let typed = vec![egui::Event::Text("harbourmoor".into()), key(egui::Key::Enter)];
        assert_eq!(frame(&mut quick, typed), Some(Pick::Go(Target::Region("Harbourmoor".into()))));
    }

    /// In a small window (800 × 560 at an interface scale of 1.5) the whole
    /// of it stays on the screen, however many places are found.
    #[test]
    fn the_quick_place_search_fits_a_small_screen() {
        let p = crate::theme::Theme::default().palette();
        for screen in [Vec2::new(533.0, 373.0), Vec2::new(800.0, 560.0), Vec2::new(1600.0, 900.0)] {
            let ctx = egui::Context::default();
            let found = (0..20).map(|n| {
                let name = format!("Lantern {n}");
                let source = [Source::Region, Source::Destination, Source::Recent][n % 3];
                Candidate::new(source, &name, &name, Target::Region(name.clone()))
            });
            place_search::publish(&ctx, Arc::new(Index::new(found.collect(), 1)));
            let mut quick = QuickPlace::default();
            quick.open_with("lantern".to_owned());
            let mut drawn = Rect::NOTHING;
            for n in 0..5 {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, screen)),
                    time: Some(f64::from(n) * 0.1),
                    ..Default::default()
                };
                crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                    quick.show(ui.ctx(), &p);
                }));
                let area = egui::Id::unique("quick_place_search");
                drawn = ctx.memory(|m| m.area_rect(area)).expect("the window");
            }
            assert!(
                Rect::from_min_size(Pos2::ZERO, screen).contains_rect(drawn),
                "{drawn:?} on {screen:?}"
            );
            assert!(drawn.height() > 220.0, "with its list: {drawn:?} on {screen:?}");
        }
    }

    #[test]
    fn the_gate_refuses_what_rlva_refuses() {
        let landmark = Pick::Go(Target::Landmark(uuid::Uuid::from_u128(7)));
        let region = Pick::Go(Target::Region("Ahern".into()));
        let typed = Pick::Typed("Ahern/1/2/3".into());
        let open = Gate::default();
        for pick in [landmark.clone(), region.clone(), typed.clone(), Pick::Lookup("x".into())] {
            assert_eq!(open.filter(pick.clone()), Some(pick));
        }
        // @tplm: no landmark; places still go
        let tplm = Gate {
            location: true,
            landmark: false,
        };
        assert_eq!(tplm.filter(landmark.clone()), None);
        assert_eq!(tplm.filter(region.clone()), Some(region.clone()));
        // @tploc: no place, no typed location; a lookup only searches
        let tploc = Gate {
            location: false,
            landmark: true,
        };
        assert_eq!(tploc.filter(region), None);
        assert_eq!(tploc.filter(typed), None);
        assert_eq!(tploc.filter(landmark.clone()), Some(landmark));
        assert_eq!(tploc.filter(Pick::Lookup("ahern".into())), Some(Pick::Discover("ahern".into())));
        // searching is never refused
        assert_eq!(tploc.filter(Pick::Discover("a".into())), Some(Pick::Discover("a".into())));
        assert_eq!(tploc.filter(Pick::FindRegions("a".into())), Some(Pick::FindRegions("a".into())));
    }

    #[test]
    fn every_pick_goes_through_the_bar_s_teleports() {
        use crate::ui::bars::BarAction;
        assert!(matches!(
            bar_action(Pick::Go(Target::Landmark(uuid::Uuid::nil()))),
            BarAction::TeleportLandmark(_)
        ));
        for pick in [Pick::Lookup("a".into()), Pick::Typed("Ahern/1/2/3".into())] {
            assert!(matches!(bar_action(pick), BarAction::LookUpPlace(_)));
        }
        assert!(matches!(bar_action(Pick::FindRegions("a".into())), BarAction::FindRegions(_)));
        // a place of the session keeps the grid it is on
        let session = Target::Session {
            region: "Plaza".into(),
            handle: 7,
            position: glam::Vec3::ZERO,
            grid: Some("grid.example:8002".into()),
        };
        assert!(matches!(
            bar_action(Pick::Go(session)),
            BarAction::TeleportPlace { grid: Some(grid), .. } if grid == "grid.example:8002"
        ));
    }

    /// A region's or a guide's place is gone to by its name, whatever the
    /// name looks like and whatever RLVa @showloc hides on the screen.
    #[test]
    fn a_place_is_gone_to_by_its_very_name() {
        use crate::ui::bars::BarAction;
        let read = |pick: Pick| match bar_action(pick) {
            BarAction::TeleportTo(text) => crate::slurl::parse(&text).unwrap(),
            _ => panic!("no teleport by name"),
        };
        crate::slurl::set_hidden_regions(Some(("(Hidden region)".into(), vec!["Ahern".into()])));
        for name in ["Ahern", "Club 24/7", "Grid 1 2 3", "Shop (2)", "Rue de l'Été", "50% Off"] {
            let l = read(Pick::Go(Target::Region(name.into())));
            assert_eq!((l.region.as_str(), l.pos), (name, glam::Vec3::new(128.0, 128.0, 0.0)));
            assert_eq!(l.grid, None);
        }
        let l = read(Pick::Go(Target::Guide {
            region: "Ahern".into(),
            pos: glam::Vec3::new(10.0, 20.0, 30.0),
            slug: "ahern".into(),
        }));
        assert_eq!((l.region.as_str(), l.pos), ("Ahern", glam::Vec3::new(10.0, 20.0, 30.0)));
        crate::slurl::set_hidden_regions(None);
    }
}
