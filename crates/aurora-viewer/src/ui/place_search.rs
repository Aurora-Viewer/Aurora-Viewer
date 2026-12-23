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

use crate::place_search::{self, Candidate, Index, Limits, Results, Source, Target};
use crate::theme::Palette;
use crate::ui::{menu, place_card, widgets};
use egui::{FontId, Pos2, Rect, Sense, Vec2};
use std::collections::HashMap;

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
    /// `results.hits[i]`.
    Hit(usize),
    /// One region lookup for the text (the location field and Ctrl+J).
    FindRegions,
    Discover,
}

/// What a list remembers between frames: its results, built again only
/// when the text or the index change, and the row the arrows chose.
#[derive(Clone, Default)]
pub struct Picker {
    key: Option<(String, u64)>,
    results: Results,
    rows: Vec<RowKind>,
    /// Chosen with the arrows (None: no row, Enter decides by the text).
    chosen: Option<usize>,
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
        if self.key.as_ref().is_none_or(|k| k.0 != key.0) {
            self.chosen = None;
        }
        self.results = index.search(&key.0, limits);
        self.rows = (0..self.results.hits.len()).map(RowKind::Hit).collect();
        if !key.0.is_empty() && !place_search::is_direct_location(&key.0) {
            if self.find_regions && self.results.top.is_none() && place_search::could_be_region(&key.0) {
                self.rows.push(RowKind::FindRegions);
            }
            self.rows.push(RowKind::Discover);
        }
        if self.chosen.is_some_and(|c| c >= self.rows.len()) {
            self.chosen = None;
        }
        self.key = Some(key);
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn results(&self) -> &Results {
        &self.results
    }

    /// The arrows move the choice, Enter takes it (or decides by the text),
    /// Escape clears the choice first. Read before the field takes the
    /// keys; the field keeps the keyboard.
    pub fn keys(&mut self, ui: &egui::Ui, field: egui::Id, index: &Index, text: &str) -> Option<Pick> {
        let none = egui::Modifiers::NONE;
        let n = self.rows.len();
        let (down, up, enter) = ui.input_mut(|i| {
            (
                n > 0 && i.consume_key(none, egui::Key::ArrowDown),
                n > 0 && i.consume_key(none, egui::Key::ArrowUp),
                i.consume_key(none, egui::Key::Enter),
            )
        });
        self.moved = down || up;
        if down {
            self.chosen = Some(self.chosen.map_or(0, |c| (c + 1) % n));
        }
        if up {
            self.chosen = Some(self.chosen.map_or(n - 1, |c| (c + n - 1) % n));
        }
        if self.moved || enter {
            ui.ctx().memory_mut(|m| {
                m.request_focus(field);
                m.move_focus(egui::FocusDirection::None);
            });
        }
        if !enter {
            return None;
        }
        let gate = gate(ui.ctx());
        if let Some(row) = self.chosen.and_then(|c| self.rows.get(c)) {
            return gate.filter(self.pick(index, *row, text));
        }
        enter_pick(index, &self.results, text).and_then(|p| gate.filter(p))
    }

    fn pick(&self, index: &Index, row: RowKind, text: &str) -> Pick {
        match row {
            RowKind::Hit(i) => match self.results.hits.get(i).and_then(|h| index.candidates.get(h.index)) {
                Some(c) => Pick::Go(c.target.clone()),
                None => Pick::Discover(text.trim().to_owned()),
            },
            RowKind::FindRegions => Pick::FindRegions(text.trim().to_owned()),
            RowKind::Discover => Pick::Discover(text.trim().to_owned()),
        }
    }

    /// The sections and their rows in a scrolling list; the row clicked.
    pub fn show(&mut self, ui: &mut egui::Ui, p: &Palette, index: &Index, text: &str, max_height: f32) -> Option<Pick> {
        let mut picked = None;
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("place_search_rows")
            .max_height(max_height)
            .auto_shrink([false, true])
            .show(ui, |ui| picked = self.rows(ui, p, index, text));
        picked
    }

    /// The sections and their rows, in the ui as it is (a list that
    /// scrolls of its own: the Search window's "All").
    pub fn rows(&mut self, ui: &mut egui::Ui, p: &Palette, index: &Index, text: &str) -> Option<Pick> {
        let mut picked = None;
        let moved = std::mem::take(&mut self.moved);
        let gate = gate(ui.ctx());
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut section = None;
        for (r, row) in self.rows.iter().enumerate() {
            let chosen = self.chosen == Some(r);
            let resp = match *row {
                RowKind::Hit(i) => {
                    let hit = self.results.hits[i];
                    let Some(c) = index.candidates.get(hit.index) else { continue };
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
                    menu::suggestion_row(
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
                    menu::suggestion_row(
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
                picked = gate.filter(self.pick(index, *row, text));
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
    let pick = if picker.is_empty() {
        None
    } else {
        picker.rows(ui, p, &index, text)
    };
    picker.store(&ctx, id);
    pick
}

/// Enter with no row chosen (MCD Next's location field and Ctrl+J): a SLURL
/// or coordinates go as typed; the region the viewer knows by exactly that
/// name is gone to; any other text is looked up by name, as the Legacy
/// Viewer's location bar does (`Pick::Lookup`).
pub fn enter_pick(index: &Index, results: &Results, text: &str) -> Option<Pick> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    if place_search::is_direct_location(t) {
        return Some(Pick::Typed(t.to_owned()));
    }
    if let Some(top) = results.top.and_then(|i| results.hits.get(i))
        && let Some(c) = index.candidates.get(top.index)
        && c.source == Source::Region
    {
        return Some(Pick::Go(c.target.clone()));
    }
    Some(Pick::Lookup(t.to_owned()))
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
const THUMB: Vec2 = Vec2::new(52.0, 32.0);

/// A hit's row: a picture for a destination, an icon for the others.
fn hit_row(ui: &mut egui::Ui, p: &Palette, c: &Candidate, chosen: bool) -> egui::Response {
    if c.source != Source::Destination {
        return menu::suggestion_row(ui, p, source_icon(c.source), &c.name, &detail(c), chosen);
    }
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), PICTURE_ROW_H), Sense::click());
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
    let cut = widgets::paint_elided(
        ui,
        &c.name,
        Pos2::new(left, rect.center().y - 8.0),
        room,
        FontId::proportional(12.5),
        p.ink,
    );
    widgets::paint_elided(
        ui,
        &detail(c),
        Pos2::new(left, rect.center().y + 8.0),
        room,
        FontId::proportional(11.0),
        p.muted,
    );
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
    match pick {
        Pick::Go(Target::History(item)) => BarAction::TeleportSavedPlace(item),
        Pick::Go(Target::Session { region, handle, position }) => BarAction::TeleportPlace { region, handle, position },
        Pick::Go(Target::Landmark(asset)) => BarAction::TeleportLandmark(asset),
        Pick::Go(Target::Region(name)) => BarAction::TeleportTo(name),
        // the guide's teleport link, as its page and Discover give it
        Pick::Go(Target::Guide { region, pos, .. }) => BarAction::TeleportTo(crate::slurl::make(&region, pos)),
        Pick::Discover(text) => BarAction::Discover(text),
        Pick::Typed(text) => BarAction::TeleportTo(text),
        Pick::Lookup(text) => BarAction::LookUpPlace(text),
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
        picker.refresh(&index, &self.text, &limits);
        let mut picked = None;
        let resp = widgets::Modal::new(id).show(ctx, |ui| {
            ui.set_width(QUICK_WIDTH);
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
                && let Some(pick) = picker.keys(ui, f, &index, &self.text)
            {
                picked = Some(pick);
            }
            let field = ui
                .horizontal(|ui| {
                    widgets::pills::icon_field(
                        ui,
                        p,
                        "search-filled",
                        &mut self.text,
                        aurora_i18n::tr!("place-search-quick-hint"),
                        QUICK_WIDTH,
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
            if !picker.is_empty()
                && let Some(pick) = picker.show(ui, p, &index, &self.text, 420.0)
            {
                picked = Some(pick);
            } else if picker.is_empty() {
                ui.label(
                    egui::RichText::new(aurora_i18n::tr!("place-search-quick-empty"))
                        .size(12.0)
                        .color(p.muted),
                );
            }
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(aurora_i18n::tr!("place-search-quick-keys"))
                    .size(11.0)
                    .color(p.muted_dim),
            );
            field
        });
        let close = resp.should_close();
        let field = resp.inner;
        if picked.is_none() && field.lost_focus() && ui_enter(ctx) {
            picked = enter_pick(&index, picker.results(), &self.text).and_then(|p| gate(ctx).filter(p));
        }
        picker.store(ctx, picker_id);
        // "Find regions named …" keeps the list open for the answers
        if matches!(picked, Some(Pick::FindRegions(_))) {
            return picked;
        }
        if picked.is_some() || close {
            self.close();
        }
        picked
    }
}

fn ui_enter(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.key_pressed(egui::Key::Enter))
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
        assert_eq!(field.pick(&index, RowKind::FindRegions, "lant"), Pick::FindRegions("lant".into()));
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
        let results = index.search("harbourmoor", &Limits::default());
        assert_eq!(
            enter_pick(&index, &results, "harbourmoor"),
            Some(Pick::Go(Target::Region("Harbourmoor".into())))
        );
        let results = index.search("harbormor", &Limits::default());
        assert_eq!(enter_pick(&index, &results, "harbormor"), Some(Pick::Lookup("harbormor".into())));
        let results = index.search("Ahern/128/128/20", &Limits::default());
        assert_eq!(
            enter_pick(&index, &results, "Ahern/128/128/20"),
            Some(Pick::Typed("Ahern/128/128/20".into()))
        );
        assert_eq!(enter_pick(&index, &results, "  "), None);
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
        assert!(matches!(bar_action(Pick::Lookup("a".into())), BarAction::LookUpPlace(_)));
        assert!(matches!(bar_action(Pick::FindRegions("a".into())), BarAction::FindRegions(_)));
    }
}
