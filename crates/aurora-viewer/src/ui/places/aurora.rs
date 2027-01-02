// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llpanellandmarkinfo.cpp, newview/llpanellandmarkinfo.h,
//   newview/llpanelplaceprofile.cpp, newview/llpanelplaceprofile.h,
//   newview/llpanelplaces.cpp, newview/llpanelplaces.h,
//   newview/llteleporthistorystorage.cpp, newview/llteleporthistorystorage.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, place buttons under RLVa)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Aurora's "Places" (Preferences › Aurora › Places), the mockup chosen by
//! the human on 2026-10-19 (variant A, "list and preview"). Narrow, as it
//! opens: a search, the Favorites / Landmarks / History tabs, the landmark
//! folders in chips and rows that open in place. Widened: a rail of sources
//! and landmark folders, the list, and the preview of the selected place.
//!
//! Same data and rules as the Legacy Viewer's tabs (`places.rs`, LLPanelPlaces,
//! LLLandmarksPanel, LLTeleportHistoryPanel, LLPanelPlaceProfile,
//! LLPanelLandmarkInfo, indra/newview, originally LGPL 2.1): the Favorites and
//! Landmarks folders, the saved teleport history, the parcel of a place asked
//! with RemoteParcelRequest / ParcelInfoRequest for the one previewed (and,
//! for its snapshot only, each row on screen without a thumbnail,
//! `world/place_snapshots.rs`), the TeleportFromLandmark / TeleportToHistoryEntry confirmations, the
//! favourites bar's order. What Aurora adds is drawn from those: a landmark
//! and its copy in Favorites are one place with a star (the star copies the
//! landmark into Favorites as "add_to_favbar" does, and takes the copy away),
//! its last visit comes from the history, and the notes and the folder of a
//! landmark are edited where they are shown.

use super::model::{self, Catalog, Key, Place, PlacesSort};
use super::{Confirm, PlacesAction, PlacesUi, history_offset, history_sections, now_secs, slurl_at, system_folder};
use crate::theme::Palette;
use crate::ui::place_card::{self, RowSize, Thumb};
use crate::ui::place_details::{self, Ctx};
use crate::ui::widgets::rail_row;
use crate::ui::{menu, widgets};
use crate::world::World;
use crate::world::inventory::Inventory;
use crate::world::inventory::actions;
use crate::world::landmarks::{Landmarks, Resolved};
use crate::world::place_details::{Place as PlaceProfile, Source as Profile, Stage};
use crate::world::place_snapshots::Spot;
use crate::world::tphistory::{self, HistoryItem};
use crate::world::worldmap::WorldMap;
use aurora_i18n::UiUpper;
use aurora_llsd::llsd_map;
use aurora_net::inventory::operations::{CopyItem, Mutation, Operation};
use egui::{Color32, FontId, Pos2, Rect, Sense, Vec2};
use glam::DVec3;
use std::collections::HashSet;
use std::sync::Arc;
use uuid::Uuid;

/// From this width the window shows the rail and the preview.
pub const WIDE: f32 = 760.0;
const RAIL_W: f32 = 210.0;
const RAIL_HANDLE: f32 = 8.0;
const MIN_LIST_W: f32 = 220.0;
const PREVIEW_W: f32 = 316.0;
const TOOLBAR_H: f32 = 52.0;
const FOOTER_H: f32 = 38.0;
/// What `widgets::action_menu_button` adds to `action_button_fit` for its
/// chevron (13 px of chevron, 5 of gap), in both toolbars.
const SORT_CHEVRON: f32 = 18.0;
/// The last visit's column of a wide row.
const VISIT_W: f32 = 112.0;
/// FT_TRASH.
const FOLDER_TRASH: i32 = 14;
/// DB_INV_ITEM_DESC_STR_LEN - 1: the longest notes a landmark keeps.
const NOTE_MAX: usize = 127;

/// Inventory generation, landmark assets version, history length and last
/// date, regions known to the map.
type CatalogKey = (u64, u64, usize, u64, usize);

/// What the list shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Source {
    /// Every landmark, then the places only the history knows (narrow:
    /// the Landmarks tab, landmarks only).
    #[default]
    All,
    Favorites,
    History,
    /// One folder of the Landmarks tree (narrow: its chip).
    Folder(Uuid),
}

/// Aurora's state of the window.
#[derive(Default)]
pub struct AuroraState {
    pub source: Source,
    selected: Option<Key>,
    /// Wait for a possible double click before changing the narrow details.
    pub(super) pending_click: Option<(Key, f64)>,
    /// The place profile asked for the preview (OpenProfile sent).
    previewed: Option<Profile>,
    /// A profile was opened from outside the lists (`PlacesUi::show_profile`).
    pub(super) opened: bool,
    /// The notes being typed, for that place.
    note: Option<(Key, String)>,
    /// The new name being typed.
    rename: Option<(Key, String)>,
    /// "New folder": the name typed.
    new_folder: Option<String>,
    /// A folder of the rail being renamed.
    rename_folder: Option<(Uuid, String)>,
    /// The places, and what they were built from.
    catalog: Option<(CatalogKey, Arc<Catalog>)>,
    /// AURORA_DEMO_PLACES=…:open: the first place selected (a narrow row
    /// opened) once the list has one.
    pub demo_open: bool,
    /// Landmark folders of the rail whose children are hidden (#3001).
    collapsed_folders: HashSet<Uuid>,
}

impl AuroraState {
    pub(super) fn history_reordered(&mut self) {
        // History rows use indices, so a merge or removal can move a row
        // to another visit (#798).
        self.catalog = None;
        if matches!(self.selected, Some(Key::Visit(_))) {
            self.selected = None;
        }
        if matches!(self.pending_click, Some((Key::Visit(_), _))) {
            self.pending_click = None;
        }
        if matches!(self.note, Some((Key::Visit(_), _))) {
            self.note = None;
        }
        if matches!(self.rename, Some((Key::Visit(_), _))) {
            self.rename = None;
        }
    }

    /// `PlacesUi::open_tab` in Aurora's terms.
    pub fn open_tab(&mut self, tab: usize) {
        self.source = match tab {
            super::TAB_FAVORITES => Source::Favorites,
            super::TAB_HISTORY => Source::History,
            _ => Source::All,
        };
        self.selected = None;
        self.pending_click = None;
    }

    fn row_clicked(&mut self, key: Key, response: &egui::Response, wide: bool) -> bool {
        if response.double_clicked() {
            self.pending_click = None;
            return false;
        }
        if wide {
            self.pending_click = None;
            return response.clicked();
        }
        let now = response.ctx.input(|i| i.time);
        if response.clicked() {
            let delay = response.ctx.options(|o| o.input_options.max_double_click_delay);
            self.pending_click = Some((key, now + delay));
        }
        if let Some((pending, deadline)) = self.pending_click
            && pending == key
        {
            if response.drag_started() || response.secondary_clicked() || response.clicked_elsewhere() {
                self.pending_click = None;
            } else if now >= deadline {
                self.pending_click = None;
                return true;
            } else {
                response
                    .ctx
                    .request_repaint_after(std::time::Duration::from_secs_f64(deadline - now));
            }
        }
        false
    }
}

/// What the app gives the window besides the world.
pub struct Env<'a> {
    pub sort: PlacesSort,
    /// The Favorites folder's items in the bar's order (`world/favorites.rs`).
    pub favorites: &'a [Uuid],
    /// Whether the inventory lets this folder be deleted.
    pub can_delete: &'a dyn Fn(Uuid) -> bool,
}

/// Width of the landmark folder pane. Keep the user's choice in the window
/// layout. A temporarily smaller window only limits the displayed width.
fn folder_rail_width(ui: &mut egui::Ui, p: &Palette, body: Rect) -> f32 {
    let id = egui::Id::unique("places_folder_rail_width");
    let max = (body.width() - PREVIEW_W - RAIL_HANDLE - MIN_LIST_W).max(140.0);
    let saved = ui.data_mut(|data| data.get_persisted::<f32>(id)).unwrap_or(RAIL_W);
    let mut width = saved.clamp(140.0, max);
    let handle = Rect::from_min_size(body.min + Vec2::new(width, 0.0), Vec2::new(RAIL_HANDLE, body.height()));
    let response = ui
        .interact(handle, id, Sense::click_and_drag())
        .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
        .on_hover_text(aurora_i18n::tr!("inventory-resize-sidebar"));
    if response.double_clicked() {
        ui.data_mut(|data| data.remove::<f32>(id));
        width = RAIL_W.clamp(140.0, max);
    } else if response.dragged() && response.drag_delta().x != 0.0 {
        width = (width + response.drag_delta().x).clamp(140.0, max);
        ui.data_mut(|data| data.insert_persisted(id, width));
    }
    let stroke = if response.hovered() || response.dragged() {
        widgets::border_stroke(p, egui::Stroke::new(1.0, p.violet_light))
    } else {
        widgets::divider_stroke(p)
    };
    ui.painter().vline(body.left() + width + RAIL_HANDLE * 0.5, body.y_range(), stroke);
    width
}

/// The profile the preview asks for a place.
fn profile_of(place: &Place, inv: &Inventory, history: &[HistoryItem]) -> Option<Profile> {
    if let Some(item) = place.item {
        let original = crate::world::landmarks::inventory_item(inv, item)?;
        return Some(Profile::Landmark {
            item: original.id,
            asset: original.asset_id,
        });
    }
    let entry = history.get(place.history?)?;
    Some(Profile::History {
        title: entry.title.clone(),
        global: entry.global,
    })
}

/// Where the parcel snapshot of a row without a thumbnail comes from: its
/// landmark's point (shared with the favourites bar), or the spot a history
/// entry arrived at; with the region id, nil when unknown.
fn snapshot_spot(place: &Place, landmarks: &Landmarks) -> Option<(Spot, DVec3, Uuid)> {
    match place.asset {
        Some(asset) => match landmarks.peek(asset) {
            Resolved::Ready { global, region_id, .. } => Some((Spot::Landmark(asset), global, region_id)),
            _ => None,
        },
        None => place.global.map(|g| (Spot::at(g), g, Uuid::nil())),
    }
}

/// A one-line text cut with "…" at `width`.
fn line(ui: &egui::Ui, s: &str, size: f32, color: Color32, strong: bool, width: f32) -> Arc<egui::Galley> {
    let family = if strong {
        crate::ui::fonts::semibold(ui.ctx())
    } else {
        egui::FontFamily::Proportional
    };
    let mut job = egui::text::LayoutJob::single_section(s.to_owned(), egui::TextFormat::simple(FontId::new(size, family), color));
    job.wrap = egui::text::TextWrapping {
        max_width: width.max(1.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    ui.painter().layout_job(job)
}

fn paint_icon(painter: &egui::Painter, name: &str, rect: Rect, tint: Color32) {
    if let Some(t) = crate::ui::icons::global(name) {
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        painter.image(t.id(), rect, uv, tint);
    }
}

/// A small caps section title ("LANDMARK FOLDERS").
fn section(ui: &egui::Ui, p: &Palette, text: &str, at: Pos2) {
    let g = line(ui, &text.ui_upper(), 11.0, p.muted, true, 400.0);
    ui.painter().galley(at, g, p.muted);
}

/// The texture of a place's picture (its item's thumbnail, else the snapshot
/// of its parcel once the preview read it), asked for while not loaded;
/// `place_card::picture` draws the mountain without one.
fn texture<'x>(c: &mut Ctx<'x>, tex: Uuid) -> Option<&'x egui::TextureHandle> {
    if tex.is_nil() {
        return None;
    }
    c.wanted_images.insert(tex);
    let images = c.images;
    images.get(&tex)
}

/// The G / M / A badge of a region, when known.
fn badge(ui: &egui::Ui, p: &Palette, rating: Option<u8>, rect: Rect) {
    if let Some(r) = rating {
        widgets::paint_maturity_badge(
            ui.painter(),
            p,
            crate::ui::bars::maturity_name(r),
            rect,
            widgets::inner_radius(ui.visuals()),
        );
    }
}

/// "Region (x, y, z)".
fn region_line(place: &Place, map: &WorldMap) -> String {
    let region = if place.region.is_empty() {
        place_details::loading().to_owned()
    } else {
        place.region.clone()
    };
    match place.region_pos(map) {
        Some(pos) => format!("{region} ({}, {}, {})", pos.x.round(), pos.y.round(), pos.z.round()),
        None => region,
    }
}

/// The item and its copy in Favorites, once each.
/// "Delete landmark" asks for every copy.
fn items_of(place: &Place) -> Vec<Uuid> {
    let mut v: Vec<Uuid> = place.item.into_iter().chain(place.favorite).collect();
    v.dedup();
    v
}

/// Patch every copy of a landmark the same way (its notes, its name).
fn patch_all(inv: &Inventory, place: &Place, body: aurora_llsd::Llsd) -> Option<Mutation> {
    let mut change = Mutation::default();
    for id in items_of(place) {
        let parent = inv.items.get(&id)?.parent;
        change.operations.push(Operation::Patch {
            id,
            folder: false,
            body: body.clone(),
        });
        change.refresh.push(parent);
    }
    change.refresh.dedup();
    (!change.operations.is_empty()).then_some(change)
}

fn no_protection() -> HashSet<Uuid> {
    HashSet::new()
}

/// The star: copy the landmark into Favorites (a no-copy one is moved
/// there), or take its favourite away: the copy goes to the Trash, a
/// landmark that only lives in Favorites goes back to Landmarks.
pub fn toggle_favorite(inv: &Inventory, place: &Place) -> Option<Mutation> {
    let none = no_protection();
    match place.favorite {
        None => {
            let favorites = system_folder(inv, model::FOLDER_FAVORITES)?;
            let item = place.item?;
            let it = inv.items.get(&item)?;
            if actions::held(inv, it) & actions::COPY != 0 {
                Some(Mutation {
                    copies: vec![CopyItem {
                        item,
                        owner: it.owner,
                        parent: favorites,
                        name: String::new(),
                    }],
                    refresh: vec![favorites],
                    ..Default::default()
                })
            } else {
                actions::move_selection(inv, &[item], favorites, &none, &none).ok()
            }
        }
        Some(fav) if place.item.is_some_and(|i| i != fav) => {
            let trash = system_folder(inv, FOLDER_TRASH)?;
            actions::move_selection(inv, &[fav], trash, &none, &none).ok()
        }
        Some(fav) => {
            let landmarks = system_folder(inv, model::FOLDER_LANDMARKS)?;
            actions::move_selection(inv, &[fav], landmarks, &none, &none).ok()
        }
    }
}

/// "Your landmark" › folder: the landmark moves there; a favourite with no
/// other copy is copied there and stays a favourite (moved when no-copy).
pub fn move_to_folder(inv: &Inventory, place: &Place, folder: Uuid) -> Option<Mutation> {
    let none = no_protection();
    if let Some(item) = place.item.filter(|i| Some(*i) != place.favorite) {
        return actions::move_selection(inv, &[item], folder, &none, &none).ok();
    }
    let fav = place.favorite?;
    let it = inv.items.get(&fav)?;
    if actions::held(inv, it) & actions::COPY != 0 {
        Some(Mutation {
            copies: vec![CopyItem {
                item: fav,
                owner: it.owner,
                parent: folder,
                name: String::new(),
            }],
            refresh: vec![folder],
            ..Default::default()
        })
    } else {
        actions::move_selection(inv, &[fav], folder, &none, &none).ok()
    }
}

/// The landmark profile to show instead of the lists: place links and parcels
/// stay in the preview, and a line's own profile never counts.
fn opened_landmark(opened: bool, panel: Option<&PlaceProfile>) -> Option<&PlaceProfile> {
    panel.filter(|place| opened && matches!(place.source, Profile::Landmark { .. }))
}

/// The lines of the list: a place, or a section title of the history.
/// A frame's list is short-lived: its places stay inline.
#[allow(clippy::large_enum_variant)]
enum Line {
    Section {
        section: usize,
        title: &'static str,
        count: usize,
        open: bool,
    },
    Place(Key, Place),
}

/// What a row answered: the row's own response, and its star's click.
struct RowOut {
    resp: egui::Response,
    star: bool,
}

impl PlacesUi {
    /// The body of Aurora's window.
    pub(super) fn aurora_body(&mut self, ui: &mut egui::Ui, c: &mut Ctx, env: &Env, actions: &mut Vec<PlacesAction>) {
        if let Some(place) = opened_landmark(self.aurora.opened, c.world.place_details.panel.as_ref()).cloned() {
            self.opened_profile(ui, c, &place, actions);
            return;
        }
        self.aurora.opened = false;
        let world = c.world;
        let history = &world.tp_storage.items;
        // rebuilt only when the inventory, a landmark asset, the history or
        // the map's regions change: a long history against many landmarks
        // is not matched again every frame
        let key = (
            world.inventory.generation,
            world.landmarks.version,
            history.len(),
            history.last().map_or(0, |h| h.date.to_bits()),
            world.map.sims.len(),
        );
        let cat = match &self.aurora.catalog {
            Some((k, cat)) if *k == key => Arc::clone(cat),
            _ => {
                let cat = Arc::new(model::catalog(&world.inventory, &world.landmarks, &world.map, history, true));
                self.aurora.catalog = Some((key, Arc::clone(&cat)));
                cat
            }
        };
        let cat = &*cat;
        self.want_landmarks.extend(cat.wanted_assets.iter().copied());
        self.want_cells.extend(cat.wanted_cells.iter().copied());
        // both folders are read whole, as the Legacy Viewer has them after
        // its background fetch
        for kind in [model::FOLDER_LANDMARKS, model::FOLDER_FAVORITES] {
            if let Some(root) = system_folder(&world.inventory, kind) {
                self.want_fetch(&world.inventory, root, true, 0);
            }
        }
        // a profile opened from elsewhere (a place or parcel link): the
        // preview shows it
        let link = world
            .place_details
            .panel
            .as_ref()
            .filter(|p| matches!(p.source, Profile::Link { .. } | Profile::Parcel(_)))
            .map(|p| p.source.clone());
        if let Some(l) = &link
            && self.aurora.previewed.as_ref() != Some(l)
        {
            self.aurora.pending_click = None;
            self.aurora.selected = None;
            self.aurora.previewed = Some(l.clone());
        }
        // a selection whose place went away (deleted, moved out)
        if let Some(k) = self.aurora.selected
            && cat.place(k, history).is_none()
        {
            self.aurora.selected = None;
        }
        // a folder of the rail that went away (in the Trash it still exists)
        if let Source::Folder(f) = self.aurora.source
            && !system_folder(&world.inventory, model::FOLDER_LANDMARKS).is_some_and(|root| actions::under(&world.inventory, f, root))
        {
            self.aurora.source = Source::All;
        }
        let lines = self.lines(cat, history, env);
        let wide = ui.max_rect().width() >= WIDE;
        // (a landmark: the history's places come before the folders are read)
        if self.aurora.demo_open
            && let Some(Line::Place(k, place)) = lines.iter().find(|l| match l {
                Line::Place(Key::Landmark(_), _) => true,
                Line::Place(Key::Visit(_), _) => self.aurora.source == Source::History,
                Line::Section { .. } => false,
            })
        {
            self.aurora.demo_open = false;
            self.select(*k, place, &world.inventory, history, actions);
        }
        if wide && self.aurora.selected.is_none() && link.is_none() {
            // the preview always shows something: the first place
            if let Some(Line::Place(k, place)) = lines.iter().find(|l| matches!(l, Line::Place(..))) {
                self.select(*k, place, &world.inventory, history, actions);
            }
        }
        if wide {
            self.wide(ui, c, env, cat, &lines, link.is_some(), actions);
        } else {
            self.narrow(ui, c, env, cat, &lines, link.is_some(), actions);
        }
        self.folder_dialogs(ui.ctx(), c.p, &world.inventory, actions);
    }

    /// A landmark's profile opened from elsewhere, with the Legacy tabs' way
    /// back. The lists may not hold that landmark: they only read the
    /// Landmarks and Favorites folders.
    fn opened_profile(&mut self, ui: &mut egui::Ui, c: &mut Ctx, place: &PlaceProfile, actions: &mut Vec<PlacesAction>) {
        let mut inner = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(ui.max_rect().shrink2(Vec2::new(12.0, 10.0)))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        let asked = actions.len();
        self.profile_view(&mut inner, c, place, true, actions);
        // back to the list: the preview has lost its profile, so it asks
        // again for the line it shows
        if actions[asked..].iter().any(|a| matches!(a, PlacesAction::CloseProfile)) {
            self.aurora.opened = false;
            self.aurora.selected = None;
            self.aurora.previewed = None;
        }
    }

    /// Select a line and ask for its profile.
    fn select(&mut self, key: Key, place: &Place, inv: &Inventory, history: &[HistoryItem], actions: &mut Vec<PlacesAction>) {
        self.aurora.pending_click = None;
        self.aurora.selected = Some(key);
        if self.aurora.note.as_ref().is_some_and(|(k, _)| *k != key) {
            self.aurora.note = None;
        }
        if self.aurora.rename.as_ref().is_some_and(|(k, _)| *k != key) {
            self.aurora.rename = None;
        }
        let profile = profile_of(place, inv, history);
        if profile != self.aurora.previewed {
            match &profile {
                Some(s) => actions.push(PlacesAction::OpenProfile(s.clone())),
                None => actions.push(PlacesAction::CloseProfile),
            }
            self.aurora.previewed = profile;
        }
    }

    /// The lines of the source shown, filtered and in order.
    fn lines(&self, cat: &Catalog, history: &[HistoryItem], env: &Env) -> Vec<Line> {
        let filter = self.filter.trim();
        let landmark = |p: &Place| Line::Place(Key::Landmark(p.asset.unwrap_or_default()), p.clone());
        match self.aurora.source {
            Source::Favorites => model::favorites(cat, env.favorites)
                .into_iter()
                .filter(|p| p.matches(filter))
                .map(|p| landmark(&p))
                .collect(),
            Source::History => {
                let mut out = Vec::new();
                let now = now_secs();
                for (section, indices) in history_sections(history, "", now, history_offset(self.history_zone, now)) {
                    let mut matched = Vec::new();
                    for i in indices {
                        let Some(place) = cat.place(Key::Visit(i), history) else { continue };
                        if !place.matches(filter) && !tphistory::history_matches(&history[i].title, filter) {
                            continue;
                        }
                        matched.push((i, place));
                    }
                    if matched.is_empty() {
                        continue;
                    }
                    let open = !filter.is_empty() || !self.collapsed.contains(&section);
                    out.push(Line::Section {
                        section,
                        title: tphistory::history_sections()[section],
                        count: matched.len(),
                        open,
                    });
                    if open {
                        out.extend(matched.into_iter().map(|(i, place)| Line::Place(Key::Visit(i), place)));
                    }
                }
                out
            }
            Source::All | Source::Folder(_) => {
                let folder = match self.aurora.source {
                    Source::Folder(f) => Some(f),
                    _ => None,
                };
                let mut places: Vec<Place> = cat
                    .landmarks
                    .iter()
                    .filter(|p| folder.is_none_or(|f| p.folder == Some(f)) && p.matches(filter))
                    .cloned()
                    .collect();
                model::sort(&mut places, env.sort);
                let mut out: Vec<Line> = places.iter().map(landmark).collect();
                if folder.is_none() {
                    out.extend(
                        cat.visits
                            .iter()
                            .filter(|(_, p)| p.matches(filter))
                            .map(|(i, p)| Line::Place(Key::Visit(*i), p.clone())),
                    );
                }
                out
            }
        }
    }

    // ---------------------------------------------------------------- wide

    #[allow(clippy::too_many_arguments)]
    fn wide(
        &mut self,
        ui: &mut egui::Ui,
        c: &mut Ctx,
        env: &Env,
        cat: &Catalog,
        lines: &[Line],
        link: bool,
        actions: &mut Vec<PlacesAction>,
    ) {
        let p = c.p;
        let full = ui.max_rect();
        ui.allocate_rect(full, Sense::hover());
        let stroke = widgets::divider_stroke(p);
        // the toolbar: search and order
        let bar = Rect::from_min_size(full.min, Vec2::new(full.width(), TOOLBAR_H));
        ui.painter().hline(bar.x_range(), bar.bottom(), stroke);
        let mut tb = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bar.shrink2(Vec2::new(14.0, 10.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
        tb.spacing_mut().item_spacing.x = 10.0;
        let history = self.aurora.source == Source::History;
        let (icon, label) = if history {
            ("settings-filled", aurora_i18n::tr!("ui-places-show-options"))
        } else {
            ("arrows-sort", self.sort_label(env.sort))
        };
        let sort_w = widgets::action_button_fit(&tb, icon, label) + SORT_CHEVRON;
        let w = (tb.available_width() - sort_w - 10.0).max(80.0);
        widgets::clearable_search_box(&mut tb, p, &mut self.filter, aurora_i18n::tr!("ui-places-search"), w);
        if history {
            let response = widgets::action_menu_button(&mut tb, p, icon, label, false, 28.0);
            self.history_menu(&response, p, c.world, actions);
        } else {
            self.sort_button(&mut tb, p, env.sort, actions);
        }

        let body = Rect::from_min_max(Pos2::new(full.left(), bar.bottom()), full.max);
        let rail_width = folder_rail_width(ui, p, body);
        let rail = Rect::from_min_size(body.min, Vec2::new(rail_width, body.height()));
        let preview = Rect::from_min_max(Pos2::new(body.right() - PREVIEW_W, body.top()), body.max);
        let list = Rect::from_min_max(
            Pos2::new(rail.right() + RAIL_HANDLE, body.top()),
            Pos2::new(preview.left(), body.bottom()),
        );
        ui.painter().rect_filled(rail, 0.0, p.field.gamma_multiply(0.55));
        ui.painter().rect_filled(preview, 0.0, p.field.gamma_multiply(0.35));
        ui.painter().vline(preview.left(), preview.y_range(), stroke);

        let mut r = ui.new_child(egui::UiBuilder::new().max_rect(rail.shrink2(Vec2::new(8.0, 10.0))));
        r.set_clip_rect(rail);
        // The rail used to paint every folder without a scroll area, so a
        // tall tree clipped with no way to reach the bottom, and no way to
        // collapse nested folders (#3001).
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("places-rail")
            .auto_shrink([false, false])
            .show(&mut r, |ui| self.rail(ui, p, c.world, cat, env, actions));

        let mut l = ui.new_child(egui::UiBuilder::new().max_rect(list));
        l.set_clip_rect(list);
        self.wide_list(&mut l, c, lines, actions);

        let mut v = ui.new_child(egui::UiBuilder::new().max_rect(preview.shrink(14.0)));
        v.set_clip_rect(preview);
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt("places-preview")
            .auto_shrink([false, false])
            .show(&mut v, |ui| self.preview(ui, c, cat, link, actions));
    }

    fn sort_label(&self, sort: PlacesSort) -> &'static str {
        match self.aurora.source {
            Source::Favorites => aurora_i18n::tr!("ui-places-sort-bar"),
            Source::History => aurora_i18n::tr!("ui-places-sort-newest"),
            _ => match sort {
                PlacesSort::Visit => aurora_i18n::tr!("ui-places-sort-visit"),
                PlacesSort::Name => aurora_i18n::tr!("ui-places-sort-name"),
                PlacesSort::Created => aurora_i18n::tr!("ui-places-sort-created"),
            },
        }
    }

    /// Expand / Collapse all for History sections, following Aurora's Legacy
    /// Places (`places.rs::history_gear_menu`, `self.collapsed`).
    fn history_fold_menu(&mut self, ui: &mut egui::Ui, p: &Palette, world: &World) {
        let now = now_secs();
        let present: Vec<usize> = history_sections(&world.tp_storage.items, "", now, history_offset(self.history_zone, now))
            .into_iter()
            .map(|(s, _)| s)
            .collect();
        let filtering = !self.filter.trim().is_empty();
        let any_closed = !filtering && present.iter().any(|s| self.collapsed.contains(s));
        let any_open = !filtering && present.iter().any(|s| !self.collapsed.contains(s));
        if menu::item_if(
            ui,
            p,
            "square-rounded-chevrons-down-filled",
            aurora_i18n::tr!("ui-places-expand-all-folders"),
            any_closed,
        ) {
            self.collapsed.clear();
        }
        if menu::item_if(
            ui,
            p,
            "square-rounded-chevrons-up-filled",
            aurora_i18n::tr!("ui-places-collapse-all-folders"),
            any_open,
        ) {
            self.collapsed.extend(0..tphistory::history_sections().len());
            self.aurora.selected = None;
            self.selected = None;
        }
    }

    fn history_options(&mut self, ui: &mut egui::Ui, p: &Palette, world: &World, actions: &mut Vec<PlacesAction>) {
        self.history_fold_menu(ui, p, world);
        menu::separator(ui, p);
        super::history_zone_menu(ui, p, self.history_zone, actions);
        super::legacy_history_menu(ui, p, world, self.demo_import_menu, actions);
        menu::separator(ui, p);
        if menu::item_if(
            ui,
            p,
            "trash-filled",
            aurora_i18n::tr!("ui-places-clear-teleport-history"),
            !world.tp_storage.items.is_empty(),
        ) {
            self.confirm = Some(Confirm::Clear);
        }
    }

    fn history_menu(&mut self, response: &egui::Response, p: &Palette, world: &World, actions: &mut Vec<PlacesAction>) {
        if self.demo_import_menu {
            menu::dropdown_held(response, p, true, None, |ui| self.history_options(ui, p, world, actions));
        } else {
            menu::dropdown(response, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                self.history_options(ui, p, world, actions);
            });
        }
    }

    fn sort_button(&mut self, ui: &mut egui::Ui, p: &Palette, sort: PlacesSort, actions: &mut Vec<PlacesAction>) {
        let resp = widgets::action_menu_button(ui, p, "arrows-sort", self.sort_label(sort), false, 28.0);
        self.sort_menu(&resp, p, sort, actions);
    }

    /// The narrow layout's order button (#4976), `height` tall: the icon
    /// and its chevron, the order shown in its tooltip, the same menu as
    /// `sort_button`. The Legacy Viewer's Places panel has its sorting in
    /// the toolbar at every width.
    fn sort_icon_button(&mut self, ui: &mut egui::Ui, p: &Palette, sort: PlacesSort, height: f32, actions: &mut Vec<PlacesAction>) {
        let resp = widgets::action_menu_button(ui, p, "arrows-sort", "", false, height).on_hover_text(self.sort_label(sort));
        self.sort_menu(&resp, p, sort, actions);
    }

    fn sort_menu(&mut self, resp: &egui::Response, p: &Palette, sort: PlacesSort, actions: &mut Vec<PlacesAction>) {
        menu::dropdown(resp, p, egui::PopupCloseBehavior::CloseOnClick, |ui| match self.aurora.source {
            Source::Favorites => {
                menu::check(ui, p, "star-filled", aurora_i18n::tr!("ui-places-sort-bar"), true, false);
            }
            _ => {
                for (by, icon, label) in [
                    (PlacesSort::Visit, "clock-filled", aurora_i18n::tr!("ui-places-sort-visit")),
                    (PlacesSort::Name, "sort-ascending-2-filled", aurora_i18n::tr!("ui-places-sort-name")),
                    (PlacesSort::Created, "calendar-filled", aurora_i18n::tr!("ui-places-sort-created")),
                ] {
                    if menu::check(ui, p, icon, label, sort == by, true) && sort != by {
                        actions.push(PlacesAction::Sort(by));
                    }
                }
            }
        });
    }

    /// The rail: the three sources, then the landmark folders.
    fn rail(&mut self, ui: &mut egui::Ui, p: &Palette, world: &World, cat: &Catalog, env: &Env, asked: &mut Vec<PlacesAction>) {
        ui.spacing_mut().item_spacing.y = 1.0;
        let favorites = cat.landmarks.iter().filter(|place| place.favorite.is_some()).count();
        let sources = [
            (
                Source::All,
                "map-pin-filled",
                p.muted,
                aurora_i18n::tr!("ui-places-all"),
                cat.landmarks.len() + cat.visits.len(),
            ),
            (
                Source::Favorites,
                "star-filled",
                p.amber,
                aurora_i18n::tr!("common-favorites"),
                favorites,
            ),
            (
                Source::History,
                "history",
                p.muted,
                aurora_i18n::tr!("ui-places-history"),
                world.tp_storage.items.len(),
            ),
        ];
        for (source, icon, tint, label, n) in sources {
            if rail_row(ui, p, icon, tint, label, Some(n), self.aurora.source == source, 0).clicked() {
                self.set_source(source);
            }
        }
        ui.add_space(14.0);
        let at = ui.cursor().min + Vec2::new(10.0, 0.0);
        section(ui, p, aurora_i18n::tr!("ui-places-folders"), at);
        ui.add_space(22.0);
        let folders = model::folders(&world.inventory);
        let has_children: HashSet<Uuid> = folders.windows(2).filter(|w| w[1].depth > w[0].depth).map(|w| w[0].id).collect();
        let mut skip_deeper_than = None::<usize>;
        for f in &folders {
            if let Some(depth) = skip_deeper_than {
                if f.depth > depth {
                    continue;
                }
                skip_deeper_than = None;
            }
            let n = cat.landmarks.iter().filter(|pl| pl.folder == Some(f.id)).count();
            let branch = has_children.contains(&f.id);
            let collapsed = branch && self.aurora.collapsed_folders.contains(&f.id);
            let id = ui.make_persistent_id(("places-folder", f.id));
            let (resp, caret) = widgets::rail_tree_row(
                ui,
                id,
                p,
                "folder-filled",
                p.muted,
                &f.name,
                Some(n),
                self.aurora.source == Source::Folder(f.id),
                f.depth,
                // every folder keeps the caret's room, so that siblings
                // line up whether they have sub-folders or not (#4769)
                if branch {
                    widgets::RailCaret::Branch { open: !collapsed }
                } else {
                    widgets::RailCaret::Leaf
                },
            );
            if caret.is_some_and(|c| c.clicked()) {
                if collapsed {
                    self.aurora.collapsed_folders.remove(&f.id);
                } else {
                    self.aurora.collapsed_folders.insert(f.id);
                }
            } else if resp.clicked() {
                self.set_source(Source::Folder(f.id));
            }
            if collapsed {
                skip_deeper_than = Some(f.depth);
            }
            menu::context_menu(&resp, p, |ui| {
                let inv = &world.inventory;
                if menu::item_if(
                    ui,
                    p,
                    "pencil-filled",
                    aurora_i18n::tr!("common-rename"),
                    actions::renameable(inv, f.id),
                ) {
                    self.aurora.rename_folder = Some((f.id, f.name.clone()));
                }
                if menu::item_if(ui, p, "trash-filled", aurora_i18n::tr!("common-delete"), (env.can_delete)(f.id)) {
                    asked.push(PlacesAction::Delete(vec![f.id]));
                }
            });
        }
        if rail_row(
            ui,
            p,
            "plus",
            p.violet_light,
            aurora_i18n::tr!("ui-places-new-folder"),
            None,
            false,
            0,
        )
        .clicked()
        {
            self.aurora.new_folder = Some(String::new());
        }
    }

    fn set_source(&mut self, source: Source) {
        if self.aurora.source != source {
            self.aurora.pending_click = None;
            self.aurora.source = source;
            self.aurora.selected = None;
        }
    }

    /// The list of the wide window: title, rows, then "Here".
    fn wide_list(&mut self, ui: &mut egui::Ui, c: &mut Ctx, lines: &[Line], actions: &mut Vec<PlacesAction>) {
        let p = c.p;
        let world = c.world;
        let full = ui.max_rect();
        let (title, hint) = match self.aurora.source {
            Source::All => (aurora_i18n::tr!("ui-places-all").to_owned(), aurora_i18n::tr!("ui-places-all-hint")),
            Source::Favorites => (
                aurora_i18n::tr!("common-favorites").to_owned(),
                aurora_i18n::tr!("ui-places-favorites-hint"),
            ),
            Source::History => (
                aurora_i18n::tr!("ui-places-history").to_owned(),
                aurora_i18n::tr!("ui-places-history-hint"),
            ),
            Source::Folder(f) => (actions::name(&world.inventory, f), aurora_i18n::tr!("ui-places-folder-hint")),
        };
        let head = Rect::from_min_size(full.min + Vec2::new(16.0, 12.0), Vec2::new(full.width() - 32.0, 20.0));
        let t = line(ui, &title, 14.0, p.ink, true, head.width());
        let tw = t.size().x;
        widgets::paint_row_text(ui.painter(), t, head.left(), head.center().y, p.ink);
        let h = line(ui, hint, 12.0, p.muted, false, (head.width() - tw - 10.0).max(10.0));
        widgets::paint_row_text(ui.painter(), h, head.left() + tw + 10.0, head.center().y, p.muted);

        let footer = Rect::from_min_max(Pos2::new(full.left(), full.bottom() - FOOTER_H), full.max);
        let rows = Rect::from_min_max(
            Pos2::new(full.left() + 8.0, head.bottom() + 6.0),
            Pos2::new(full.right() - 8.0, footer.top()),
        );
        let mut list = ui.new_child(egui::UiBuilder::new().max_rect(rows));
        list.set_clip_rect(rows);
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt(("places-aurora-list", self.aurora.source == Source::History))
            .auto_shrink([false, false])
            .show(&mut list, |ui| self.rows(ui, c, lines, true, actions));
        self.here_bar(ui, p, world, footer, true, actions);
    }

    /// Place rows share scene cargo; only Favorites reserve a reorder grip.
    fn rows(&mut self, ui: &mut egui::Ui, c: &mut Ctx, lines: &[Line], wide: bool, actions: &mut Vec<PlacesAction>) {
        let p = c.p;
        let world = c.world;
        let history = &world.tp_storage.items;
        ui.spacing_mut().item_spacing.y = 1.0;
        if self
            .aurora
            .pending_click
            .is_some_and(|(key, _)| !lines.iter().any(|l| matches!(l, Line::Place(k, _) if *k == key)))
        {
            self.aurora.pending_click = None;
        }
        if lines.is_empty() {
            self.empty(ui, p, world);
            return;
        }
        let reorder = self.aurora.source == Source::Favorites && self.filter.trim().is_empty();
        let popup_open = egui::Popup::is_any_open(ui.ctx());
        let mut rects: Vec<(Rect, Uuid)> = Vec::new();
        for l in lines {
            let (key, place) = match l {
                Line::Section {
                    section,
                    title,
                    count,
                    open,
                } => {
                    // Follows Aurora's Legacy Places (`places.rs::history_list`, `self.collapsed`).
                    ui.add_space(10.0);
                    let filter_empty = self.filter.trim().is_empty();
                    let count_text = count.to_string();
                    let resp = widgets::collapsing_header(
                        ui,
                        p,
                        ui.make_persistent_id(("places-history-section", *section)),
                        title.ui_upper(),
                        Some(&count_text),
                        *open,
                        filter_empty,
                    );
                    if resp.clicked() && filter_empty {
                        if *open {
                            self.collapsed.insert(*section);
                        } else {
                            self.collapsed.remove(section);
                        }
                    }
                    if ui.is_rect_visible(resp.rect) || (popup_open && resp.context_menu_opened()) {
                        menu::context_menu(&resp, p, |ui| self.history_fold_menu(ui, p, world));
                    }
                    continue;
                }
                Line::Place(k, place) => (*k, place),
            };
            let selected = self.aurora.selected == Some(key);
            let size = if wide { RowSize::PLACES_WIDE } else { RowSize::PLACES_NARROW };
            let row_size = Vec2::new(ui.available_width(), size.height);
            let in_view = ui.is_rect_visible(Rect::from_min_size(ui.next_widget_position(), row_size));
            let spot = if in_view && place.thumbnail.is_nil() {
                snapshot_spot(place, &world.landmarks)
            } else {
                None
            };
            let snapshot = match spot {
                Some((s, ..)) => world.place_snapshots.snapshot(s, &world.profiles.parcels).unwrap_or_default(),
                None => place.thumbnail,
            };
            let out = if in_view {
                place_row(
                    ui,
                    p,
                    c,
                    place,
                    selected,
                    snapshot,
                    self.aurora.source == Source::Favorites,
                    wide,
                    self.history_zone,
                )
            } else {
                // Keep the row's response and layout for selection, context
                // menus, and favorite reorder ranks without preparing its card.
                let (_, resp) = ui.allocate_exact_size(row_size, Sense::click_and_drag());
                RowOut { resp, star: false }
            };
            widgets::reveal_search_selection(ui, &out.resp, selected);
            let visible = ui.is_rect_visible(out.resp.rect);
            let target = match key {
                Key::Visit(_) => place.global.map(super::drag::Target::History),
                Key::Landmark(_) => place.item.map(super::drag::Target::Landmark),
            };
            if let Some(target) = target {
                super::drag::source(&out.resp, || super::drag::PlaceDrag {
                    target,
                    favorite: target.item().and(place.favorite),
                    name: place.name.clone(),
                    thumbnail: texture(c, snapshot).map(egui::TextureHandle::id),
                });
            }
            // every row on screen asks for its picture, not only the one
            // previewed (#798)
            if visible && let Some(s) = spot {
                self.want_snapshots.push(s);
            }
            if let Some(fav) = place.favorite.filter(|_| reorder) {
                rects.push((out.resp.rect, fav));
            }
            if self.aurora.row_clicked(key, &out.resp, wide) {
                if !wide && selected {
                    // a second click folds the row back
                    self.aurora.selected = None;
                } else {
                    self.select(key, place, &world.inventory, history, actions);
                }
            }
            if out.resp.double_clicked() && Self::teleport_allowed(world, key, place) {
                self.teleport(key, place, &world.inventory, history);
            }
            if out.star
                && let Some(change) = toggle_favorite(&world.inventory, place)
            {
                if place.favorite.is_none() {
                    actions.push(PlacesAction::ExpectFavorite);
                }
                actions.push(PlacesAction::Edit(change));
            }
            // A menu stays under the pointer when its row scrolls out of view.
            // The row still owns its reorder rank and its expanded narrow details.
            if visible || (popup_open && out.resp.context_menu_opened()) {
                menu::context_menu(&out.resp, p, |ui| {
                    self.select(key, place, &world.inventory, history, actions);
                    self.place_menu(ui, p, world, key, place, actions);
                });
            }
            if !wide && self.aurora.selected == Some(key) {
                self.narrow_details(ui, c, place, actions);
            }
        }
        // a favourite dropped between two others (LLFavoritesBarCtrl's drop)
        if let Some(dragged) = egui::DragAndDrop::payload::<super::drag::PlaceDrag>(ui.ctx()).and_then(|cargo| cargo.favorite)
            && reorder
        {
            let pointer = ui
                .input(|i| i.pointer.interact_pos())
                .filter(|pos| ui.rect_contains_pointer(ui.clip_rect()) && ui.min_rect().contains(*pos));
            let released = ui.input(|i| i.pointer.any_released());
            if let Some(pos) = pointer {
                let rank = rects.iter().take_while(|(r, _)| pos.y > r.center().y).count();
                let y = match rects.get(rank) {
                    Some((r, _)) => r.top(),
                    None => rects.last().map_or(ui.cursor().top(), |(r, _)| r.bottom() + 1.0),
                };
                ui.painter().hline(ui.max_rect().x_range(), y, egui::Stroke::new(2.0, p.violet));
                if released {
                    actions.push(PlacesAction::MoveFavorite(dragged, rank));
                    egui::DragAndDrop::clear_payload(ui.ctx());
                }
            }
        }
    }

    fn empty(&self, ui: &mut egui::Ui, p: &Palette, world: &World) {
        let filter = self.filter.trim();
        let loading = [model::FOLDER_LANDMARKS, model::FOLDER_FAVORITES].into_iter().any(|k| {
            system_folder(&world.inventory, k)
                .and_then(|f| world.inventory.folders.get(&f))
                .is_none_or(|f| f.state != crate::world::inventory::FetchState::Fetched)
        });
        let text = if !filter.is_empty() {
            aurora_i18n::tr!("ui-places-no-match", text = filter.to_string()).to_owned()
        } else if loading && self.aurora.source != Source::History {
            place_details::loading().to_owned()
        } else {
            match self.aurora.source {
                Source::Favorites => aurora_i18n::tr!("ui-places-no-favorites").to_owned(),
                Source::History => aurora_i18n::tr!("ui-places-teleport-history-is-empty-try-search").to_owned(),
                _ => aurora_i18n::tr!("ui-places-no-landmarks").to_owned(),
            }
        };
        ui.add_space(36.0);
        ui.vertical_centered(|ui| {
            ui.add(egui::Label::new(egui::RichText::new(text).size(12.5).color(p.muted)).wrap());
        });
    }

    /// RLVa leaves this place's Teleport allowed: a visit or a place link by
    /// its position (LLPanelPlaces, LLTeleportHistoryPanel:
    /// canTeleportToLocation), a landmark under @tplm (LLLandmarksPanel).
    fn teleport_allowed(world: &World, key: Key, place: &Place) -> bool {
        if matches!(key, Key::Landmark(_)) && place.item.is_some() {
            world.rlva_landmark_button_enabled()
        } else {
            world.rlva_can_teleport_location()
        }
    }

    /// TeleportFromLandmark for a landmark, TeleportToHistoryEntry for a
    /// place of the history. A line of the history goes back to where that
    /// visit arrived, even when it shows the landmark it was a visit of
    /// (LLTeleportHistoryStorage::goToItem, #759).
    fn teleport(&mut self, key: Key, place: &Place, inv: &Inventory, history: &[HistoryItem]) {
        let visit = match key {
            Key::Visit(i) => history.get(i),
            Key::Landmark(_) => None,
        };
        if let Some(entry) = visit {
            self.confirm = Some(Confirm::History {
                global: entry.global,
                title: entry.title.clone(),
            });
        } else if let Some(item) = place.item.and_then(|i| crate::world::landmarks::inventory_item(inv, i)) {
            self.confirm = Some(Confirm::Landmark {
                asset: item.asset_id,
                name: item.name.clone(),
                from_search: false,
            });
        }
    }

    /// The menu of a place (its row's right click, the "…" of the preview).
    fn place_menu(&mut self, ui: &mut egui::Ui, p: &Palette, world: &World, key: Key, place: &Place, actions: &mut Vec<PlacesAction>) {
        let inv = &world.inventory;
        let history = &world.tp_storage.items;
        if menu::item_if(
            ui,
            p,
            "location-filled",
            aurora_i18n::tr!("common-teleport-3"),
            Self::teleport_allowed(world, key, place),
        ) {
            self.teleport(key, place, inv, history);
        }
        // LLLandmarksPanel / LLTeleportHistoryPanel::isActionEnabled
        // ("show_on_map"): not under @showworldmap
        let mappable = place.global.is_some() && crate::ui::context::can_show_on_map(world);
        if menu::item_if(ui, p, "map", aurora_i18n::tr!("common-show-on-map"), mappable)
            && let Some(g) = place.global
        {
            actions.push(PlacesAction::ShowOnMap(g));
        }
        let title = place.history.and_then(|i| history.get(i)).map_or("", |h| h.title.as_str());
        let slurl = place.global.and_then(|g| slurl_at(world, g, title));
        if menu::item_if(ui, p, "link-filled", aurora_i18n::tr!("common-copy-slurl"), slurl.is_some())
            && let Some(s) = slurl
        {
            ui.ctx().copy_text(s);
        }
        if let Some(profile) = profile_of(place, inv, history)
            && menu::item(ui, p, "info-circle-filled", aurora_i18n::tr!("common-place-profile"))
        {
            actions.push(PlacesAction::OpenWindow(profile));
        }
        if place.is_landmark() {
            menu::separator(ui, p);
            let label = if place.favorite.is_some() {
                aurora_i18n::tr!("ui-places-remove-favorite")
            } else {
                aurora_i18n::tr!("ui-places-add-favorite")
            };
            if menu::item(ui, p, "star-filled", label)
                && let Some(change) = toggle_favorite(inv, place)
            {
                if place.favorite.is_none() {
                    actions.push(PlacesAction::ExpectFavorite);
                }
                actions.push(PlacesAction::Edit(change));
            }
            let renameable = place.item.is_some_and(|i| actions::renameable(inv, i));
            if menu::item_if(ui, p, "pencil-filled", aurora_i18n::tr!("common-rename"), renameable) {
                self.aurora.rename = Some((key, place.name.clone()));
            }
            menu::separator(ui, p);
            // (once it is deleted, its selection goes with it)
            if menu::item(ui, p, "trash-filled", aurora_i18n::tr!("ui-places-delete-landmark")) {
                actions.push(PlacesAction::Delete(items_of(place)));
            }
        }
        if let Key::Visit(i) = key {
            if !place.is_landmark() {
                menu::separator(ui, p);
            }
            if menu::item(ui, p, "trash-filled", aurora_i18n::tr!("ui-places-remove-from-history")) {
                actions.push(PlacesAction::RemoveHistory(i));
                self.aurora.selected = None;
                self.aurora.history_reordered();
            }
        }
    }

    /// "Here: Parcel, Region (x, y, z)" and "Create a landmark here".
    fn here_bar(&mut self, ui: &mut egui::Ui, p: &Palette, world: &World, rect: Rect, wide: bool, actions: &mut Vec<PlacesAction>) {
        ui.painter().hline(rect.x_range(), rect.top(), widgets::divider_stroke(p));
        let label = if wide {
            aurora_i18n::tr!("ui-places-create-here")
        } else {
            aurora_i18n::tr!("ui-places-create-here-short")
        };
        let bw = widgets::action_button_fit(ui, "plus", label);
        let button = Rect::from_min_size(Pos2::new(rect.right() - 12.0 - bw, rect.center().y - 13.0), Vec2::new(bw, 26.0));
        let mut b = ui.new_child(egui::UiBuilder::new().max_rect(button));
        let resp = b.add_enabled_ui(world.parcel.is_some(), |ui| {
            widgets::action_button(ui, p, "plus", label, widgets::ActionKind::Flat, Vec2::new(bw, 26.0))
        });
        if resp.inner.clicked() {
            let dest = match self.aurora.source {
                Source::Folder(f) => Some(f),
                _ => None,
            };
            actions.push(PlacesAction::CreateLandmark(dest));
        }
        // the parcel we stand on
        let mut x = rect.left() + if wide { 16.0 } else { 12.0 };
        let cy = rect.center().y;
        paint_icon(
            ui.painter(),
            "map-pin-filled",
            Rect::from_center_size(Pos2::new(x + 7.0, cy), Vec2::splat(14.0)),
            p.teal,
        );
        x += 22.0;
        let room = (button.left() - 10.0 - x).max(10.0);
        let here = aurora_i18n::tr!("ui-places-here");
        let mut job = egui::text::LayoutJob::default();
        let fmt = |color: Color32| egui::TextFormat::simple(FontId::proportional(12.0), color);
        job.append(&format!("{here} "), 0.0, fmt(p.muted));
        let parcel = if world.parcel_name.is_empty() {
            world.rlva_region_label()
        } else {
            world.rlva_parcel_label()
        };
        job.append(&parcel, 0.0, fmt(p.ink));
        let pos = world.agent.position;
        let rest = if world.rlva.has("showloc") {
            String::new()
        } else if wide {
            format!(
                ", {} ({}, {}, {})",
                world.region_name(),
                pos.x.round(),
                pos.y.round(),
                pos.z.round()
            )
        } else {
            format!(", {}", world.region_name())
        };
        job.append(&rest, 0.0, fmt(p.muted));
        job.wrap = egui::text::TextWrapping {
            max_width: room,
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        };
        let g = ui.painter().layout_job(job);
        widgets::paint_row_text(ui.painter(), g, x, cy, p.ink);
    }

    /// The preview of the wide window: the selected place, or a place link
    /// opened from elsewhere.
    fn preview(&mut self, ui: &mut egui::Ui, c: &mut Ctx, cat: &Catalog, link: bool, actions: &mut Vec<PlacesAction>) {
        let p = c.p;
        let world = c.world;
        let history = &world.tp_storage.items;
        let width = ui.available_width();
        let place = self.aurora.selected.and_then(|k| cat.place(k, history));
        let panel = world
            .place_details
            .panel
            .as_ref()
            .filter(|pl| self.aurora.previewed.as_ref() == Some(&pl.source));
        let parcel = panel.and_then(|pl| pl.parcel()).and_then(|id| world.profiles.parcels.get(&id));
        let failed = panel.and_then(|pl| match pl.stage {
            Stage::Failed(e) => Some(e),
            _ => None,
        });
        let (key, place) = match (self.aurora.selected, place) {
            (Some(k), Some(pl)) => (k, pl),
            _ if link => {
                // a place link: what the parcel says
                let Some(pl) = panel else { return };
                let place = Place {
                    name: parcel.map_or_else(|| place_details::loading().to_owned(), |d| d.name.clone()),
                    region: parcel.map(|d| d.sim_name.clone()).unwrap_or_default(),
                    global: pl.global,
                    rating: parcel.map(|d| match d.flags & 0x3 {
                        0 => 13,
                        1 => 21,
                        _ => 42,
                    }),
                    ..Default::default()
                };
                (Key::Visit(usize::MAX), place)
            }
            _ => {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.label(egui::RichText::new(aurora_i18n::tr!("ui-places-choose")).size(12.5).color(p.muted));
                });
                return;
            }
        };
        // the picture
        let tex = if !place.thumbnail.is_nil() {
            place.thumbnail
        } else {
            parcel.map(|d| d.snapshot).unwrap_or_default()
        };
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 158.0), Sense::hover());
        place_card::picture(ui, p, texture(c, tex), rect, 40.0);
        ui.add_space(12.0);
        // name (or its edit) and region
        self.title(ui, p, world, key, &place, width, actions);
        ui.add_space(5.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 7.0;
            if let Some(r) = place.rating {
                widgets::maturity_badge_of(ui, p, r, 16.0);
            }
            ui.label(egui::RichText::new(region_line(&place, &c.world.map)).size(12.5).color(p.muted));
        });
        ui.add_space(12.0);
        // Teleport, Map, Copy SLurl, more
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let small = 28.0;
            let map_w = widgets::action_button_fit(ui, "map", aurora_i18n::tr!("common-map"));
            let tp_w = (width - map_w - small * 2.0 - 18.0).max(90.0);
            if widgets::action_button_if(
                ui,
                p,
                "location-filled",
                aurora_i18n::tr!("common-teleport-3"),
                widgets::ActionKind::Primary,
                Vec2::new(tp_w, small),
                Self::teleport_allowed(world, key, &place),
            )
            .clicked()
            {
                if link {
                    if let Some(g) = place.global {
                        actions.push(PlacesAction::Teleport(g));
                    }
                } else {
                    self.teleport(key, &place, &world.inventory, history);
                }
            }
            if ui
                .add_enabled_ui(place.global.is_some() && crate::ui::context::can_show_on_map(world), |ui| {
                    widgets::action_button(
                        ui,
                        p,
                        "map",
                        aurora_i18n::tr!("common-map"),
                        widgets::ActionKind::Flat,
                        Vec2::new(map_w, small),
                    )
                })
                .inner
                .clicked()
                && let Some(g) = place.global
            {
                actions.push(PlacesAction::ShowOnMap(g));
            }
            let title = place.history.and_then(|i| history.get(i)).map_or("", |h| h.title.as_str());
            let slurl = place.global.and_then(|g| slurl_at(world, g, title));
            let copy = ui
                .add_enabled_ui(slurl.is_some(), |ui| {
                    widgets::action_button(ui, p, "link-filled", "", widgets::ActionKind::Flat, Vec2::splat(small))
                })
                .inner
                .on_hover_text(aurora_i18n::tr!("common-copy-slurl"));
            if copy.clicked()
                && let Some(s) = slurl
            {
                ui.ctx().copy_text(s);
            }
            if !link {
                let more = widgets::action_button(ui, p, "dots-filled", "", widgets::ActionKind::Flat, Vec2::splat(small))
                    .on_hover_text(aurora_i18n::tr!("ui-places-more"));
                menu::dropdown(&more, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                    self.place_menu(ui, p, world, key, &place, actions);
                });
            }
        });
        ui.add_space(12.0);
        // the parcel's description
        let desc = match (parcel, failed) {
            (Some(d), _) if !d.desc.trim().is_empty() => Some(d.desc.clone()),
            (Some(_), _) => None,
            (None, Some(e)) => Some(place_details::error_text(e, place.is_landmark()).to_owned()),
            (None, None) if panel.is_some() => Some(place_details::loading().to_owned()),
            _ => None,
        };
        if let Some(text) = desc {
            ui.add(egui::Label::new(egui::RichText::new(text).size(12.5).color(p.ink.gamma_multiply(0.86))).wrap());
            ui.add_space(10.0);
        }
        widgets::divider(ui, p);
        ui.add_space(4.0);
        let none = || place_details::loading().to_owned();
        kv(
            ui,
            p,
            aurora_i18n::tr!("ui-places-traffic"),
            &parcel.map_or_else(none, |d| format!("{}", d.dwell as i32)),
        );
        kv(
            ui,
            p,
            aurora_i18n::tr!("ui-places-area"),
            &parcel.map_or_else(none, |d| {
                aurora_i18n::tr!("ui-places-area-value", area = d.actual_area.to_string()).to_owned()
            }),
        );
        if !link {
            let visit = place.last_visit.map_or_else(
                || aurora_i18n::tr!("ui-places-never-visited").to_owned(),
                |d| {
                    let now = now_secs();
                    model::visit_label(d, now, history_offset(self.history_zone, now))
                },
            );
            kv(ui, p, aurora_i18n::tr!("ui-places-last-visit"), &visit);
            ui.add_space(6.0);
            if place.is_landmark() {
                widgets::divider(ui, p);
                ui.add_space(8.0);
                self.landmark_section(ui, p, world, key, &place, width, actions);
            } else {
                widgets::divider(ui, p);
                ui.add_space(10.0);
                self.visit_section(ui, p, world, &place, actions);
            }
        }
    }

    /// The name of the preview, or its edit after "Rename".
    #[allow(clippy::too_many_arguments)]
    fn title(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        world: &World,
        key: Key,
        place: &Place,
        width: f32,
        actions: &mut Vec<PlacesAction>,
    ) {
        match self.aurora.rename.as_mut().filter(|(k, _)| *k == key) {
            Some((_, name)) => {
                let r = ui.add(egui::TextEdit::singleline(name).char_limit(63).desired_width(width));
                // the field takes the keyboard when it appears, and a click
                // elsewhere then ends the edit
                let fresh = egui::Id::unique(("places-rename", key));
                if ui.data_mut(|d| d.get_temp::<bool>(fresh).is_none()) {
                    ui.data_mut(|d| d.insert_temp(fresh, true));
                    r.request_focus();
                }
                let (enter, escape) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
                if escape {
                    self.aurora.rename = None;
                } else if enter || r.lost_focus() {
                    if let Ok(name) = actions::clean_name(name)
                        && name != place.name
                        && let Some(change) = patch_all(&world.inventory, place, llsd_map! { "name" => name })
                    {
                        actions.push(PlacesAction::Edit(change));
                    }
                    self.aurora.rename = None;
                }
                if self.aurora.rename.is_none() {
                    ui.data_mut(|d| d.remove::<bool>(fresh));
                }
            }
            None => {
                let g = line(ui, &place.name, 15.0, p.ink, true, width);
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, g.size().y), Sense::click());
                ui.painter().galley(rect.min, g, p.ink);
                let renameable = place.item.is_some_and(|i| actions::renameable(&world.inventory, i));
                if renameable && resp.double_clicked() {
                    self.aurora.rename = Some((key, place.name.clone()));
                }
            }
        }
    }

    /// "Your landmark": its folder, its notes and its date.
    #[allow(clippy::too_many_arguments)]
    fn landmark_section(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        world: &World,
        key: Key,
        place: &Place,
        width: f32,
        actions: &mut Vec<PlacesAction>,
    ) {
        let inv = &world.inventory;
        ui.horizontal(|ui| {
            let at = ui.cursor().min + Vec2::new(0.0, 6.0);
            section(ui, p, aurora_i18n::tr!("ui-places-your-landmark"), at);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let folder_name = match place.folder {
                    Some(f) => actions::name(inv, f),
                    None => aurora_i18n::tr!("landmark-create-favorites-bar").to_owned(),
                };
                let resp = widgets::action_menu_button(ui, p, "folder-filled", &folder_name, false, 24.0);
                menu::dropdown(&resp, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                    let mut targets: Vec<(Uuid, String)> = Vec::new();
                    if let Some(root) = system_folder(inv, model::FOLDER_LANDMARKS) {
                        targets.push((root, actions::name(inv, root)));
                    }
                    targets.extend(
                        model::folders(inv)
                            .into_iter()
                            .map(|f| (f.id, format!("{}{}", "   ".repeat(f.depth + 1), f.name))),
                    );
                    for (id, name) in targets {
                        let here = place.folder == Some(id);
                        if menu::check(ui, p, "folder-filled", &name, here, true)
                            && !here
                            && let Some(change) = move_to_folder(inv, place, id)
                        {
                            actions.push(PlacesAction::Edit(change));
                        }
                    }
                });
            });
        });
        ui.add_space(8.0);
        ui.label(egui::RichText::new(aurora_i18n::tr!("ui-places-note")).size(12.0).color(p.muted));
        ui.add_space(2.0);
        if self.aurora.note.as_ref().is_none_or(|(k, _)| *k != key) {
            self.aurora.note = Some((key, place.note.clone()));
        }
        let editable = place.item.is_some_and(|i| actions::renameable(inv, i));
        if let Some((_, text)) = self.aurora.note.as_mut() {
            let r = crate::ui::widgets::text_field(ui, editable, text, |b, _| {
                egui::TextEdit::multiline(b)
                    .hint_text(aurora_i18n::tr!("ui-places-note-hint"))
                    .char_limit(NOTE_MAX)
                    .desired_rows(2)
                    .desired_width(width)
            });
            // the notes are saved when the field is left
            if r.lost_focus()
                && text.trim() != place.note.trim()
                && let Some(change) = patch_all(inv, place, llsd_map! { "desc" => text.trim().to_owned() })
            {
                actions.push(PlacesAction::Edit(change));
            }
        }
        ui.add_space(6.0);
        ui.label(egui::RichText::new(model::created_label(place.created)).size(11.5).color(p.muted));
    }

    /// A place of the history without a landmark: its landmark can only be
    /// made there (createLandmarkHere).
    fn visit_section(&mut self, ui: &mut egui::Ui, p: &Palette, world: &World, place: &Place, actions: &mut Vec<PlacesAction>) {
        let there = place.global.is_some_and(|g| {
            world
                .parcel
                .as_ref()
                .zip(world.main_origin())
                .is_some_and(|(parcel, origin)| crate::world::landmarks::in_parcel(&parcel.bitmap, origin, g))
        });
        let label = aurora_i18n::tr!("ui-places-create-landmark");
        let w = widgets::action_button_fit(ui, "plus", label);
        let button = |ui: &mut egui::Ui| {
            ui.add_enabled_ui(there, |ui| {
                widgets::action_button(ui, p, "plus", label, widgets::ActionKind::Flat, Vec2::new(w, 26.0))
            })
            .inner
            .on_disabled_hover_text(aurora_i18n::tr!("ui-places-create-only-there"))
            .clicked()
        };
        let text = egui::RichText::new(aurora_i18n::tr!("ui-places-visited-no-landmark"))
            .size(12.5)
            .color(p.muted);
        let text_w = egui::WidgetText::from(text.clone())
            .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body)
            .size()
            .x;
        // side by side when both fit, else the button under the text (the
        // narrow preview column of the wide window)
        let clicked = if text_w + ui.spacing().item_spacing.x + w <= ui.available_width() {
            ui.horizontal(|ui| {
                ui.label(text);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), button).inner
            })
            .inner
        } else {
            ui.label(text);
            ui.add_space(4.0);
            button(ui)
        };
        if clicked {
            actions.push(PlacesAction::CreateLandmark(None));
        }
    }

    // -------------------------------------------------------------- narrow

    #[allow(clippy::too_many_arguments)]
    fn narrow(
        &mut self,
        ui: &mut egui::Ui,
        c: &mut Ctx,
        env: &Env,
        cat: &Catalog,
        lines: &[Line],
        link: bool,
        actions: &mut Vec<PlacesAction>,
    ) {
        let p = c.p;
        let world = c.world;
        let full = ui.max_rect();
        ui.allocate_rect(full, Sense::hover());
        let footer = Rect::from_min_max(Pos2::new(full.left(), full.bottom() - FOOTER_H), full.max);
        let top = Rect::from_min_max(full.min, Pos2::new(full.right(), footer.top()));
        // "Here" first, on the window's own Ui: the list's is cut above it
        self.here_bar(ui, p, world, footer, false, actions);
        let mut ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(top.shrink2(Vec2::new(12.0, 10.0)))
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        ui.set_clip_rect(top);
        let ui = &mut ui;
        if link {
            // a place link opened from elsewhere, with a way back
            ui.horizontal(|ui| {
                if widgets::icon_button(ui, p, "caret-left-filled", aurora_i18n::tr!("common-back"), true) {
                    actions.push(PlacesAction::CloseProfile);
                    self.aurora.previewed = None;
                }
                ui.label(
                    egui::RichText::new(aurora_i18n::tr!("common-place-profile"))
                        .size(14.0)
                        .strong()
                        .color(p.ink),
                );
            });
            ui.add_space(8.0);
            crate::ui::scroll_area::ScrollArea::vertical()
                .id_salt("places-link")
                .auto_shrink([false, false])
                .show(ui, |ui| self.preview(ui, c, cat, true, actions));
            return;
        }
        // Leave room beside the search field for a control as tall as the field (#4976).
        ui.horizontal(|ui| {
            let history = self.aurora.source == Source::History;
            let icon = if history { "settings-filled" } else { "arrows-sort" };
            let controls = widgets::action_button_fit(ui, icon, "") + SORT_CHEVRON + ui.spacing().item_spacing.x;
            let w = (ui.available_width() - controls).max(80.0);
            let field = widgets::clearable_search_box(ui, p, &mut self.filter, aurora_i18n::tr!("ui-places-search-short"), w);
            let height = field.rect.height();
            if history {
                let response =
                    widgets::action_menu_button(ui, p, icon, "", false, height).on_hover_text(aurora_i18n::tr!("ui-places-show-options"));
                self.history_menu(&response, p, world, actions);
            } else {
                self.sort_icon_button(ui, p, env.sort, height, actions);
            }
        });
        ui.add_space(8.0);
        // the three tabs
        let favorites = cat.landmarks.iter().filter(|place| place.favorite.is_some()).count();
        let tabs = [
            (Source::Favorites, aurora_i18n::tr!("common-favorites"), favorites),
            (Source::All, aurora_i18n::tr!("common-landmarks"), cat.landmarks.len()),
            (Source::History, aurora_i18n::tr!("ui-places-history"), world.tp_storage.items.len()),
        ];
        let current = match self.aurora.source {
            Source::Folder(_) => Source::All,
            s => s,
        };
        let mut chosen = tabs.iter().position(|t| t.0 == current).unwrap_or(0);
        let labels: Vec<(&str, usize)> = tabs.iter().map(|(_, label, count)| (&**label, *count)).collect();
        if widgets::count_tabs(ui, p, "places-tab", &mut chosen, &labels) {
            self.set_source(tabs[chosen].0);
        }
        ui.add_space(8.0);
        // the folders of the Landmarks tab, in chips
        if current == Source::All {
            // the wheel moves the row, and the chosen folder comes into view (#3872)
            widgets::chip_row(ui, "places-chips", |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let mut chosen = None;
                let all = self.aurora.source == Source::All;
                let chip = widgets::pills::filter_pill(ui, p, "", aurora_i18n::tr!("ui-places-chip-all"), all);
                if all {
                    chosen = Some((egui::Id::unique("all"), chip.rect));
                }
                if chip.clicked() {
                    self.set_source(Source::All);
                }
                for f in model::folders(&world.inventory) {
                    let on = self.aurora.source == Source::Folder(f.id);
                    let chip = widgets::pills::filter_pill(ui, p, "", &f.name, on);
                    if on {
                        chosen = Some((egui::Id::unique(f.id), chip.rect));
                    }
                    if chip.clicked() {
                        self.set_source(Source::Folder(f.id));
                    }
                }
                chosen
            });
            ui.add_space(8.0);
        }
        // the narrow list keeps the landmarks of the Landmarks tab only
        let shown: Vec<Line> = lines
            .iter()
            .filter(|l| !matches!(l, Line::Place(Key::Visit(_), _)) || self.aurora.source == Source::History)
            .map(|l| match l {
                Line::Section {
                    section,
                    title,
                    count,
                    open,
                } => Line::Section {
                    section: *section,
                    title,
                    count: *count,
                    open: *open,
                },
                Line::Place(k, pl) => Line::Place(*k, pl.clone()),
            })
            .collect();
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt(("places-narrow", self.aurora.source == Source::History))
            .auto_shrink([false, false])
            .show(ui, |ui| self.rows(ui, c, &shown, false, actions));
    }

    /// A row opened in place: the description, the notes and the actions.
    fn narrow_details(&mut self, ui: &mut egui::Ui, c: &mut Ctx, place: &Place, actions: &mut Vec<PlacesAction>) {
        let p = c.p;
        let world = c.world;
        let history = &world.tp_storage.items;
        let panel = world
            .place_details
            .panel
            .as_ref()
            .filter(|pl| self.aurora.previewed.as_ref() == Some(&pl.source));
        let parcel = panel.and_then(|pl| pl.parcel()).and_then(|id| world.profiles.parcels.get(&id));
        let failed = panel.and_then(|pl| match pl.stage {
            Stage::Failed(e) => Some(e),
            _ => None,
        });
        let key = self.aurora.selected.unwrap_or(Key::Visit(usize::MAX));
        let tp = aurora_i18n::tr!("common-teleport-3");
        let map = aurora_i18n::tr!("common-map");
        let tw = widgets::action_button_fit(ui, "location-filled", tp);
        let mw = widgets::action_button_fit(ui, "map", map);
        // Keep the LLPanelPlaces actions reachable in Aurora's inline details:
        // large text can need the thumbnail's indentation as well as another row.
        let indent = (ui.available_width() - 10.0 - tw.max(mw)).clamp(0.0, 68.0);
        let left = ui.max_rect().left() + indent;
        let width = (ui.max_rect().right() - 10.0 - left).max(60.0);
        let (tw, mw) = (tw.min(width), mw.min(width));
        let rect = Rect::from_min_size(Pos2::new(left, ui.cursor().top() + 2.0), Vec2::new(width, 400.0));
        let mut d = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        d.spacing_mut().item_spacing.y = 8.0;
        let text = match (parcel, failed) {
            (Some(d), _) if !d.desc.trim().is_empty() => d.desc.clone(),
            (Some(_), _) => String::new(),
            (None, Some(e)) => place_details::error_text(e, place.is_landmark()).to_owned(),
            (None, None) => place_details::loading().to_owned(),
        };
        if !text.is_empty() {
            d.add(egui::Label::new(egui::RichText::new(text).size(12.0).color(p.ink.gamma_multiply(0.86))).wrap());
        }
        if !place.note.trim().is_empty() {
            d.label(
                egui::RichText::new(aurora_i18n::tr!("ui-places-note-line", note = place.note.trim().to_string()))
                    .size(12.0)
                    .color(p.muted),
            );
        }
        d.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if widgets::action_button_if(
                ui,
                p,
                "location-filled",
                tp,
                widgets::ActionKind::Primary,
                Vec2::new(tw, 26.0),
                Self::teleport_allowed(world, key, place),
            )
            .clicked()
            {
                self.teleport(key, place, &world.inventory, history);
            }
            if widgets::action_button_if(
                ui,
                p,
                "map",
                map,
                widgets::ActionKind::Flat,
                Vec2::new(mw, 26.0),
                place.global.is_some() && crate::ui::context::can_show_on_map(world),
            )
            .clicked()
                && let Some(g) = place.global
            {
                actions.push(PlacesAction::ShowOnMap(g));
            }
            let more = widgets::action_button(ui, p, "dots-filled", "", widgets::ActionKind::Flat, Vec2::splat(26.0))
                .on_hover_text(aurora_i18n::tr!("ui-places-more"));
            menu::dropdown(&more, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
                self.place_menu(ui, p, world, key, place, actions);
            });
        });
        // the rename asked from the menu, under the actions
        if self.aurora.rename.as_ref().is_some_and(|(k, _)| *k == key) {
            self.title(&mut d, p, world, key, place, width, actions);
        }
        let used = d.min_rect().height() + 12.0;
        ui.add_space(used);
    }

    /// "New folder" and "Rename" of a folder of the rail.
    fn folder_dialogs(&mut self, ctx: &egui::Context, p: &Palette, inv: &Inventory, actions: &mut Vec<PlacesAction>) {
        if let Some(name) = self.aurora.new_folder.as_mut() {
            match name_dialog(ctx, p, "places_new_folder", aurora_i18n::tr!("ui-places-new-folder-prompt"), name) {
                Some(true) => {
                    if let Some(root) = system_folder(inv, model::FOLDER_LANDMARKS)
                        && let Ok(change) = actions::create_folder(root, name)
                    {
                        actions.push(PlacesAction::Edit(change));
                    }
                    self.aurora.new_folder = None;
                }
                Some(false) => self.aurora.new_folder = None,
                None => {}
            }
        }
        if let Some((id, name)) = self.aurora.rename_folder.as_mut() {
            match name_dialog(ctx, p, "places_rename_folder", aurora_i18n::tr!("common-rename"), name) {
                Some(true) => {
                    if let Ok(clean) = actions::clean_name(name)
                        && let Ok(change) = actions::patch(inv, *id, llsd_map! { "name" => clean })
                    {
                        actions.push(PlacesAction::Edit(change));
                    }
                    self.aurora.rename_folder = None;
                }
                Some(false) => self.aurora.rename_folder = None,
                None => {}
            }
        }
    }
}

/// A modal asking for a name: Some(true) on OK / Enter, Some(false) on
/// Cancel / Escape.
pub(super) fn name_dialog(ctx: &egui::Context, p: &Palette, id: &str, prompt: &str, name: &mut String) -> Option<bool> {
    name_dialog_with_acceptance(ctx, p, id, prompt, name, true)
}

/// The shared name dialog, allowing edits while a caller disables acceptance.
pub(super) fn name_dialog_with_acceptance(
    ctx: &egui::Context,
    p: &Palette,
    id: &str,
    prompt: &str,
    name: &mut String,
    ready: bool,
) -> Option<bool> {
    let mut done = None;
    let modal = widgets::Modal::new(egui::Id::unique(id)).show(ctx, |ui| {
        ui.set_width(320.0);
        crate::ui::widgets::dialog_text(ui, egui::RichText::new(prompt).size(12.5).color(p.ink));
        ui.add_space(6.0);
        widgets::restricted_text_field(ui, true, name, widgets::TextPolicy::PrintableNoPipe, |buffer, _| {
            egui::TextEdit::singleline(buffer)
                .id(egui::Id::unique((id, "name")))
                .char_limit(63)
                .desired_width(f32::INFINITY)
        });
        ui.add_space(10.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                done = Some(false);
            }
            let ok = ui.add_enabled_ui(ready && !name.trim().is_empty(), |ui| {
                widgets::primary_button_sized(ui, p, aurora_i18n::tr!("common-ok"), Vec2::new(80.0, 24.0))
            });
            if ok.inner.clicked() {
                done = Some(true);
            }
        });
        if !ready {
            widgets::dialog_text(
                ui,
                egui::RichText::new(aurora_i18n::tr!("ui-inventory-wait-for-the-current-change-to-finish"))
                    .size(12.5)
                    .color(p.muted),
            );
        }
    });
    if done.is_none() && (modal.should_close() || ctx.input(|i| i.key_pressed(egui::Key::Escape))) {
        done = Some(false);
    }
    done
}

/// A label and its value, on one line.
fn kv(ui: &mut egui::Ui, p: &Palette, label: &str, value: &str) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).size(12.5).color(p.muted));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(egui::RichText::new(value).size(12.5).color(p.ink));
        });
    });
}

/// The favourite star at a row's right end: true when clicked.
fn star(ui: &mut egui::Ui, p: &Palette, place: &Place) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let fav = place.favorite.is_some();
    let hot = resp.hovered();
    if hot {
        ui.painter()
            .rect_filled(rect, ui.visuals().widgets.inactive.corner_radius, p.raised);
    }
    let (icon, tint) = if fav {
        ("star-filled", p.amber)
    } else {
        ("star", if hot { p.ink } else { p.muted_dim })
    };
    paint_icon(ui.painter(), icon, Rect::from_center_size(rect.center(), Vec2::splat(16.0)), tint);
    let tip = if fav {
        aurora_i18n::tr!("ui-places-remove-favorite")
    } else {
        aurora_i18n::tr!("ui-places-add-favorite")
    };
    resp.on_hover_text(tip).clicked()
}

/// The G / M / A badge as a widget of a row's right end (room kept while the
/// rating is not known, so the badges stay in one column).
fn badge_slot(ui: &mut egui::Ui, p: &Palette, rating: Option<u8>) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    badge(ui, p, rating, rect);
}

/// A row of the list on the shared place card: picture, name and second
/// line, then from the right the mockup's star, (wide) last visit, badge.
#[allow(clippy::too_many_arguments)]
fn place_row(
    ui: &mut egui::Ui,
    p: &Palette,
    c: &mut Ctx,
    place: &Place,
    selected: bool,
    picture_id: Uuid,
    grip: bool,
    wide: bool,
    zone: crate::settings::HistoryZone,
) -> RowOut {
    let now = now_secs();
    let offset = history_offset(zone, now);
    let subtitle = if wide {
        let region = region_line(place, &c.world.map);
        if place.is_landmark() {
            region
        } else {
            format!("{region} · {}", aurora_i18n::tr!("ui-places-no-landmark"))
        }
    } else {
        let region = if place.region.is_empty() {
            place_details::loading().to_owned()
        } else {
            place.region.clone()
        };
        match place.last_visit {
            Some(d) => format!("{region} · {}", model::visit_label(d, now, offset)),
            None => region,
        }
    };
    let card = place_card::Row {
        thumb: Thumb::Picture(texture(c, picture_id)),
        title: &place.name,
        subtitle: &subtitle,
        // drawn in `trailing`, between the names and the star
        rating: None,
        selected,
    };
    let size = if wide { RowSize::PLACES_WIDE } else { RowSize::PLACES_NARROW };
    let mut starred = false;
    let trailing = |ui: &mut egui::Ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        if place.is_landmark() {
            starred = star(ui, p, place);
            ui.add_space(4.0);
        } else if wide {
            // the wide list keeps the column of the stars
            ui.add_space(28.0 + 4.0);
        }
        if wide {
            ui.allocate_ui_with_layout(
                Vec2::new(VISIT_W, size.height),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if let Some(d) = place.last_visit {
                        ui.add(
                            egui::Label::new(egui::RichText::new(model::visit_label(d, now, offset)).size(12.0).color(p.muted)).truncate(),
                        );
                    }
                },
            );
            ui.add_space(12.0);
        }
        badge_slot(ui, p, place.rating);
    };
    let resp = if grip {
        place_card::draggable_row(ui, p, size, &card, trailing)
    } else {
        place_card::row(ui, p, size, &card, trailing).interact(egui::Sense::click_and_drag())
    };
    RowOut { resp, star: starred }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::inventory::FetchState;
    use aurora_net::inventory::{FolderContents, InvFolder, InvItem};

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    #[test]
    fn places_name_dialog_rejects_unsupported_input_without_discarding_the_name() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let id = "places_restricted_name_test";
        let mut name = String::new();
        let frame = |name: &mut String, events: Vec<egui::Event>| {
            let mut done = None;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0))),
                    events,
                    ..Default::default()
                },
                |_| done = name_dialog(&ctx, &p, id, "Name", name),
            );
            output.textures_delta.clear();
            done
        };
        assert_eq!(frame(&mut name, vec![]), None);
        assert_eq!(frame(&mut name, vec![]), None);
        ctx.memory_mut(|memory| memory.request_focus(egui::Id::unique((id, "name"))));
        assert_eq!(frame(&mut name, vec![egui::Event::Paste("Café".into())]), None);
        assert!(name.is_empty());
        assert_eq!(frame(&mut name, vec![egui::Event::Paste("Trips".into())]), None);
        assert_eq!(name, "Trips");
        for event in [egui::Event::Text("é".into()), egui::Event::Paste("Bad|name".into())] {
            assert_eq!(frame(&mut name, vec![event]), None);
            assert_eq!(name, "Trips");
        }
    }

    #[test]
    fn folder_divider_drag_survives_a_restart_and_a_temporarily_smaller_window() {
        let p = crate::theme::Theme::default().palette();
        let frame = |ctx: &egui::Context, width: f32, events| {
            let body = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 400.0));
            let mut displayed = 0.0;
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(body),
                    events,
                    ..Default::default()
                },
                |ui| {
                    displayed = folder_rail_width(ui, &p, body);
                },
            );
            output.textures_delta.clear();
            displayed
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let ctx = egui::Context::default();
        let start = Pos2::new(RAIL_W + RAIL_HANDLE * 0.5, 100.0);
        let end = start + Vec2::new(82.0, 0.0);
        assert_eq!(frame(&ctx, 1000.0, vec![]), RAIL_W);
        frame(&ctx, 1000.0, vec![egui::Event::PointerMoved(start), button(start, true)]);
        frame(&ctx, 1000.0, vec![egui::Event::PointerMoved(end)]);
        let resized = frame(&ctx, 1000.0, vec![button(end, false)]);
        assert_eq!(resized, RAIL_W + 82.0);

        let saved = ron::to_string(&ctx.memory(|memory| memory.clone())).unwrap();
        let restored = egui::Context::default();
        restored.memory_mut(|memory| *memory = ron::from_str(&saved).unwrap());
        assert_eq!(frame(&restored, WIDE, vec![]), WIDE - PREVIEW_W - RAIL_HANDLE - MIN_LIST_W);
        assert_eq!(frame(&restored, 1000.0, vec![]), resized);
    }

    #[test]
    fn history_reordering_discards_cached_row_indices() {
        let mut state = AuroraState {
            catalog: Some(((0, 0, 2, 0, 0), Arc::new(Catalog::default()))),
            selected: Some(Key::Visit(0)),
            pending_click: Some((Key::Visit(1), 0.0)),
            ..Default::default()
        };
        state.history_reordered();
        assert!(state.catalog.is_none());
        assert!(state.selected.is_none());
        assert!(state.pending_click.is_none());
    }

    #[test]
    fn only_a_landmark_opened_from_elsewhere_replaces_the_lists() {
        use crate::world::place_details::PlaceDetails;
        let open = |source| {
            let mut details = PlaceDetails::default();
            details.open_panel(source, &WorldMap::default(), &mut Landmarks::default(), std::time::Instant::now());
            details
        };
        let landmark = open(Profile::Landmark { item: id(1), asset: id(2) });
        // a notecard's landmark, the inventory's About Landmark, the map
        assert!(opened_landmark(true, landmark.panel.as_ref()).is_some());
        // a line of the list keeps its preview
        assert!(opened_landmark(false, landmark.panel.as_ref()).is_none());
        // a place link or a parcel stays in the preview
        let parcel = open(Profile::Parcel(id(3)));
        assert!(opened_landmark(true, parcel.panel.as_ref()).is_none());
        // Back closed the profile
        assert!(opened_landmark(true, None).is_none());
    }

    /// A landmark opened from outside, here one the lists do not hold: its
    /// profile replaces the list, Back returns to a list that works, and the
    /// wide preview asks for its line again instead of waiting on the profile
    /// Back closed.
    #[test]
    fn back_from_an_opened_landmark_returns_to_a_working_list() {
        use crate::scene::avatar::AvatarLibrary;
        use std::collections::HashMap;

        fn pointer(pos: Pos2, pressed: bool) -> Vec<egui::Event> {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        }

        let library = Arc::new(AvatarLibrary::load());
        let opened = Profile::Landmark {
            item: id(300),
            asset: id(3000),
        };
        for width in [400.0, 900.0] {
            let wide = width >= WIDE;
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let mut world = World::new(Arc::clone(&library));
            world.inventory = inventory();
            let images = HashMap::new();
            let mut emoji = crate::ui::emoji::Emoji::load();
            let mut names = HashSet::new();
            let mut wanted_images = HashSet::new();
            let mut groups = HashSet::new();
            let mut places = PlacesUi::default();
            let mut time = 0.0;
            let mut frame = |events, places: &mut PlacesUi, world: &mut World| {
                time += 0.1;
                let mut actions = Vec::new();
                let mut layer = egui::LayerId::background();
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 800.0))),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        layer = ui.layer_id();
                        let env = Env {
                            sort: PlacesSort::default(),
                            favorites: &[id(200)],
                            can_delete: &|_| true,
                        };
                        let mut c = Ctx {
                            p: &p,
                            world,
                            images: &images,
                            emoji: &mut emoji,
                            want_names: &mut names,
                            wanted_images: &mut wanted_images,
                            want_groups: &mut groups,
                        };
                        places.aurora_body(ui, &mut c, &env, &mut actions);
                    },
                );
                output.textures_delta.clear();
                // the profile's Back arrow, the first button of its header,
                // where this frame laid it out
                let back = ctx.viewport(|v| {
                    v.prev_pass
                        .widgets
                        .get_layer(layer)
                        .find(|w| w.sense.senses_click())
                        .map(|w| w.interact_rect.center())
                });
                // what the app does with them, before the next frame
                let closed = actions.iter().any(|a| matches!(a, PlacesAction::CloseProfile));
                for action in actions {
                    match action {
                        PlacesAction::OpenProfile(source) => {
                            let w = &mut *world;
                            w.place_details
                                .open_panel(source, &w.map, &mut w.landmarks, std::time::Instant::now());
                        }
                        PlacesAction::CloseProfile => world.place_details.close_panel(),
                        _ => {}
                    }
                }
                (back, closed)
            };
            let source = |world: &World| world.place_details.panel.as_ref().map(|place| place.source.clone());

            frame(vec![], &mut places, &mut world);
            let line = source(&world);
            assert_eq!(line.is_some(), wide, "the wide preview shows its first line");

            let w = &mut world;
            w.place_details
                .open_panel(opened.clone(), &w.map, &mut w.landmarks, std::time::Instant::now());
            places.show_profile();
            let (back, _) = frame(vec![], &mut places, &mut world);
            let back = back.expect("the profile's Back arrow");
            assert!(places.aurora.opened);
            assert_eq!(source(&world).as_ref(), Some(&opened), "no line takes the profile's place");

            frame(pointer(back, true), &mut places, &mut world);
            let (_, closed) = frame(pointer(back, false), &mut places, &mut world);
            assert!(closed, "Back closes the profile");
            assert!(!places.aurora.opened);
            assert_eq!(source(&world), None);

            frame(vec![], &mut places, &mut world);
            assert_eq!(source(&world), line, "the preview gets its line back");
            assert_eq!(places.aurora.previewed, line);
            assert_eq!(places.aurora.selected.is_some(), wide);
        }
    }

    fn folder(n: u128, parent: u128, t: i32) -> InvFolder {
        InvFolder {
            id: id(n),
            parent: id(parent),
            name: format!("f{n}"),
            type_default: t,
            version: 1,
            ..Default::default()
        }
    }

    fn landmark(n: u128, parent: u128, asset: u128, copy: bool) -> InvItem {
        InvItem {
            id: id(n),
            parent: id(parent),
            name: format!("lm{n}"),
            asset_type: 3,
            inv_type: 3,
            asset_id: id(asset),
            owner: id(7),
            owner_mask: if copy { 0x7fff_ffff } else { 0x7fff_ffff & !actions::COPY },
            base_mask: 0x7fff_ffff,
            ..Default::default()
        }
    }

    /// Landmarks 10 (sub-folder 11), Favorites 20, Trash 30.
    fn inventory() -> Inventory {
        let mut inv = Inventory {
            owner: id(7),
            ..Default::default()
        };
        let contents = |f: InvFolder, folders: Vec<InvFolder>, items: Vec<InvItem>| FolderContents {
            folder_id: f.id,
            owner_id: Uuid::nil(),
            version: 2,
            folders,
            items,
        };
        let root = folder(1, 0, 8);
        inv.root = root.id;
        let (lms, sub, fav, trash) = (folder(10, 1, 3), folder(11, 10, -1), folder(20, 1, 23), folder(30, 1, 14));
        inv.apply(vec![contents(root, vec![lms.clone(), fav.clone(), trash.clone()], Vec::new())]);
        inv.apply(vec![contents(
            lms,
            vec![sub.clone()],
            vec![landmark(100, 10, 1000, true), landmark(101, 10, 1001, false)],
        )]);
        inv.apply(vec![contents(sub, Vec::new(), Vec::new())]);
        inv.apply(vec![contents(
            fav,
            Vec::new(),
            vec![landmark(200, 20, 1000, true), landmark(201, 20, 1002, true)],
        )]);
        inv.apply(vec![contents(trash, Vec::new(), Vec::new())]);
        inv
    }

    #[test]
    fn landmark_link_profile_and_teleport_use_the_original_asset() {
        let mut inv = inventory();
        let link = inv.items.get_mut(&id(201)).expect("favorite");
        link.asset_type = 24;
        link.asset_id = id(101);
        let place = Place {
            item: Some(id(201)),
            favorite: Some(id(201)),
            ..Default::default()
        };
        assert!(matches!(profile_of(&place, &inv, &[]), Some(Profile::Landmark { item, asset }) if item == id(101) && asset == id(1001)));
        let mut state = PlacesUi::default();
        state.teleport(Key::Landmark(id(1001)), &place, &inv, &[]);
        assert!(matches!(state.confirm, Some(Confirm::Landmark { asset, .. }) if asset == id(1001)));
    }

    #[test]
    fn narrow_place_actions_stay_visible_and_clickable_with_large_text() {
        fn pointer(pos: Pos2, pressed: bool) -> Vec<egui::Event> {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        }

        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.inventory = inventory();
        let global = DVec3::new(256_040.0, 256_300.0, 22.0);
        world.tp_storage.items.push(HistoryItem {
            title: "Test visit".into(),
            global,
            date: 1.0,
            slurl: String::new(),
        });
        let images = std::collections::HashMap::new();
        let mut emoji = crate::ui::emoji::Emoji::load();
        let mut names = HashSet::new();
        let mut wanted_images = HashSet::new();
        let mut groups = HashSet::new();
        for width in [236.0, 296.0, 456.0] {
            for text_size in [1.0, 1.5, 2.0] {
                for source in [Source::Favorites, Source::All, Source::History] {
                    let ctx = egui::Context::default();
                    let theme = crate::theme::Theme::default();
                    theme.apply(&ctx, text_size);
                    let p = theme.palette();
                    let key = if source == Source::History {
                        Key::Visit(0)
                    } else {
                        Key::Landmark(id(1000))
                    };
                    let place = Place {
                        item: (source != Source::History).then_some(id(100)),
                        asset: (source != Source::History).then_some(id(1000)),
                        history: Some(0),
                        global: Some(global),
                        ..Default::default()
                    };
                    let mut state = PlacesUi::default();
                    state.aurora.source = source;
                    state.aurora.selected = Some(key);
                    let mut time = 0.0;
                    let mut frame = |events, state: &mut PlacesUi| {
                        time += 0.1;
                        let mut actions = Vec::new();
                        let mut layer = egui::LayerId::background();
                        let mut output = ctx.run_ui(
                            egui::RawInput {
                                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 700.0))),
                                time: Some(time),
                                events,
                                ..Default::default()
                            },
                            |ui| {
                                layer = ui.layer_id();
                                let mut c = Ctx {
                                    p: &p,
                                    world: &world,
                                    images: &images,
                                    emoji: &mut emoji,
                                    want_names: &mut names,
                                    wanted_images: &mut wanted_images,
                                    want_groups: &mut groups,
                                };
                                state.narrow_details(ui, &mut c, &place, &mut actions);
                            },
                        );
                        output.textures_delta.clear();
                        let buttons: Vec<_> = ctx.viewport(|v| {
                            v.prev_pass
                                .widgets
                                .get_layer(layer)
                                .filter(|w| w.sense.senses_click())
                                .map(|w| w.rect)
                                .collect()
                        });
                        (actions, buttons, output.shapes)
                    };
                    frame(vec![], &mut state);
                    let (_, buttons, shapes) = frame(vec![], &mut state);
                    assert_eq!(buttons.len(), 3, "Teleport, Map, More");
                    let bounds = Rect::from_min_size(Pos2::ZERO, Vec2::new(width, 700.0));
                    for rect in &buttons {
                        assert!(
                            bounds.contains_rect(*rect),
                            "clipped action: {source:?}, width {width}, text {text_size}: {rect:?}"
                        );
                    }
                    for label in [aurora_i18n::tr!("common-teleport-3"), aurora_i18n::tr!("common-map")] {
                        let text = shapes
                            .iter()
                            .find_map(|s| match &s.shape {
                                egui::epaint::Shape::Text(t) if t.galley.text() == label => Some((t.visual_bounding_rect(), s.clip_rect)),
                                _ => None,
                            })
                            .expect("action label drawn");
                        assert!(
                            text.1.contains_rect(text.0.shrink(0.5)),
                            "clipped {label}, width {width}, text {text_size}"
                        );
                    }
                    for i in 0..buttons.len() {
                        for j in i + 1..buttons.len() {
                            assert!(!buttons[i].intersects(buttons[j]), "actions overlap");
                        }
                    }
                    frame(pointer(buttons[0].center(), true), &mut state);
                    frame(pointer(buttons[0].center(), false), &mut state);
                    assert!(state.confirm.is_some(), "Teleport reachable");
                    state.confirm = None;
                    frame(pointer(buttons[1].center(), true), &mut state);
                    let (actions, ..) = frame(pointer(buttons[1].center(), false), &mut state);
                    assert!(
                        actions.iter().any(|a| matches!(a, PlacesAction::ShowOnMap(g) if *g == global)),
                        "Map reachable"
                    );
                    frame(pointer(buttons[2].center(), true), &mut state);
                    frame(pointer(buttons[2].center(), false), &mut state);
                    assert!(egui::Popup::is_any_open(&ctx), "More reachable");
                }
            }
        }
    }

    #[test]
    fn folder_caret_keeps_the_place_filter_and_keyboard_target() {
        let mut world = World::new(Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.inventory = inventory();
        // A deep branch and a sibling which moves when that branch folds.
        world.inventory.apply(vec![FolderContents {
            folder_id: id(11),
            owner_id: Uuid::nil(),
            version: 3,
            folders: vec![folder(110, 11, -1)],
            items: vec![],
        }]);
        for n in 110..127 {
            let mut folders = vec![folder(n + 1, n, -1)];
            if n == 110 {
                folders.push(folder(150, n, -1));
            }
            world.inventory.apply(vec![FolderContents {
                folder_id: id(n),
                owner_id: Uuid::nil(),
                version: 3,
                folders,
                items: vec![],
            }]);
        }
        let cat = model::catalog(&world.inventory, &world.landmarks, &world.map, &[], false);
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let mut places = PlacesUi {
            filter: "lm100".into(),
            ..Default::default()
        };
        let selected = Some(Key::Landmark(id(1000)));
        places.aurora.selected = selected;

        let frame = |places: &mut PlacesUi, events| {
            let mut ids = [egui::Id::NULL; 3];
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(180.0, 1000.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ids = [111, 126, 150].map(|n| ui.make_persistent_id(("places-folder", id(n))));
                    let env = Env {
                        sort: PlacesSort::default(),
                        favorites: &[],
                        can_delete: &|_| true,
                    };
                    places.rail(ui, &p, &world, &cat, &env, &mut Vec::new());
                },
            );
            output.textures_delta.clear();
            ids
        };
        let [branch, deep, sibling] = frame(&mut places, vec![]);
        let rect = |id| ctx.viewport(|v| v.prev_pass.widgets.get(id).map(|w| w.rect));
        let visible = |id| rect(id).expect("visible folder control");
        let caret = |id: egui::Id| id.with("rail_caret");
        assert!(visible(deep).contains_rect(visible(caret(deep))), "deep caret fits in the rail");
        let click = |places: &mut PlacesUi, pos| {
            for pressed in [true, false] {
                frame(
                    places,
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
            frame(places, vec![]);
        };
        let before = visible(sibling).top();
        click(&mut places, visible(caret(branch)).center());
        assert!(visible(sibling).top() < before);
        assert!(rect(deep).is_none());
        assert_eq!(places.aurora.source, Source::All);
        assert_eq!(places.aurora.selected, selected);
        assert_eq!(places.filter, "lm100");

        ctx.memory_mut(|m| m.request_focus(caret(branch)));
        frame(
            &mut places,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        frame(&mut places, vec![]);
        assert_eq!(visible(sibling).top(), before);
        assert_eq!(places.aurora.selected, selected);
        click(&mut places, visible(sibling).center());
        assert_eq!(places.aurora.source, Source::Folder(id(150)));
        assert_eq!(places.aurora.selected, None);
        assert_eq!(places.filter, "lm100");
    }

    fn place(inv: &Inventory, asset: u128) -> Place {
        let cat = model::catalog(inv, &crate::world::landmarks::Landmarks::default(), &Default::default(), &[], false);
        cat.landmark(id(asset)).cloned().expect("place")
    }

    fn parent_of(change: &Mutation, item: u128) -> Option<Uuid> {
        change.operations.iter().find_map(|op| match op {
            Operation::Patch { id: i, body, .. } if *i == id(item) => Some(body["parent_id"].as_uuid()),
            _ => None,
        })
    }

    #[test]
    fn the_star_copies_into_favorites_and_takes_the_copy_away() {
        let inv = inventory();
        // starred: a copy in Favorites
        let change = toggle_favorite(&inv, &place(&inv, 1001)).expect("no-copy: moved");
        assert_eq!(parent_of(&change, 101), Some(id(20)), "a no-copy landmark moves to Favorites");
        let lm = Landmarks::default();
        let _ = lm;
        let mut plain = place(&inv, 1001);
        plain.item = Some(id(100));
        plain.favorite = None;
        let change = toggle_favorite(&inv, &plain).expect("copied");
        assert!(matches!(&change.copies[..], [c] if c.item == id(100) && c.parent == id(20)));
        // unstarred: the copy goes to the Trash, the landmark stays
        let change = toggle_favorite(&inv, &place(&inv, 1000)).expect("unstarred");
        assert_eq!(parent_of(&change, 200), Some(id(30)));
        assert_eq!(parent_of(&change, 100), None);
        // a favourite only: back to Landmarks
        let change = toggle_favorite(&inv, &place(&inv, 1002)).expect("back");
        assert_eq!(parent_of(&change, 201), Some(id(10)));
    }

    /// With a Suitcase Favorites whose id is smaller than My Inventory's,
    /// starring still copies into My Inventory > Favorites.
    #[test]
    fn the_star_copies_into_my_inventory_favorites_not_the_suitcase() {
        let mut inv = inventory();
        // `inventory()` upserts Landmarks / Favorites / Trash under the root
        // id without inserting the root folder itself; put one in so
        // `system_folder` can prefer root children over a Suitcase Favorites.
        let root_children = [10u128, 20, 30, 60].map(id).to_vec();
        inv.folders.insert(
            id(1),
            crate::world::inventory::Folder {
                info: folder(1, 0, 8),
                children: root_children,
                items: Vec::new(),
                state: FetchState::Fetched,
                library: false,
            },
        );
        // Suitcase (60) under root, with Favorites (5) under it: id 5 < 20.
        inv.folders.insert(
            id(60),
            crate::world::inventory::Folder {
                info: folder(60, 1, 100),
                children: vec![id(5)],
                items: Vec::new(),
                state: FetchState::Fetched,
                library: false,
            },
        );
        inv.folders.insert(
            id(5),
            crate::world::inventory::Folder {
                info: folder(5, 60, model::FOLDER_FAVORITES),
                children: Vec::new(),
                items: Vec::new(),
                state: FetchState::Fetched,
                library: false,
            },
        );
        inv.generation += 1;
        assert_eq!(system_folder(&inv, model::FOLDER_FAVORITES), Some(id(20)));
        let mut plain = place(&inv, 1001);
        plain.item = Some(id(100));
        plain.favorite = None;
        let change = toggle_favorite(&inv, &plain).expect("copied");
        assert!(matches!(&change.copies[..], [c] if c.item == id(100) && c.parent == id(20)));
    }

    #[test]
    fn folders_delete_and_notes() {
        let inv = inventory();
        let change = move_to_folder(&inv, &place(&inv, 1000), id(11)).expect("moved");
        assert_eq!(parent_of(&change, 100), Some(id(11)), "the landmark moves, its favourite stays");
        assert_eq!(parent_of(&change, 200), None);
        let change = move_to_folder(&inv, &place(&inv, 1002), id(11)).expect("copied");
        assert!(matches!(&change.copies[..], [c] if c.item == id(201) && c.parent == id(11)));
        assert_eq!(items_of(&place(&inv, 1000)), [id(100), id(200)], "deleted with its favourite");
        let change = patch_all(&inv, &place(&inv, 1000), llsd_map! { "desc" => "jazz" }).expect("notes");
        assert_eq!(change.operations.len(), 2, "both copies keep the same notes");
    }

    #[test]
    fn a_history_picture_follows_its_entry_not_its_index() {
        let entry = |title: &str, x: f64, date: f64| HistoryItem {
            title: title.into(),
            global: DVec3::new(256_000.0 + x, 256_300.0, 22.0),
            date,
            slurl: String::new(),
        };
        let mut history = vec![entry("Lagune", 40.0, 1.0), entry("Nordheim", 140.0, 2.0)];
        let lm = Landmarks::default();
        let spot = |history: &[HistoryItem], i: usize| {
            let cat = model::catalog(&inventory(), &lm, &Default::default(), history, false);
            let place = cat.place(Key::Visit(i), history).expect("line");
            snapshot_spot(&place, &lm).map(|(s, ..)| s)
        };
        let nordheim = Some(Spot::at(history[1].global));
        assert_eq!(spot(&history, 1), nordheim);
        assert_ne!(spot(&history, 0), nordheim);
        // "Remove from history" of the first: Nordheim is now index 0 and
        // keeps its own picture (#798)
        history.remove(0);
        assert_eq!(spot(&history, 0), nordheim);
        // a landmark whose asset is not read yet waits for it
        assert_eq!(snapshot_spot(&place(&inventory(), 1000), &lm), None);
    }

    #[test]
    fn places_double_click_teleports_without_toggling_details() {
        use crate::scene::avatar::AvatarLibrary;
        use std::collections::HashMap;

        fn pointer(pos: Pos2, pressed: bool) -> Vec<egui::Event> {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        }

        let library = Arc::new(AvatarLibrary::load());
        for source in [Source::Favorites, Source::All, Source::History] {
            for initially_open in [false, true] {
                let ctx = egui::Context::default();
                let theme = crate::theme::Theme::default();
                theme.apply(&ctx, 1.0);
                // Exercise the configured interval rather than assuming 300 ms.
                ctx.options_mut(|o| o.input_options.max_double_click_delay = 0.4);
                let p = theme.palette();
                let mut world = World::new(Arc::clone(&library));
                world.inventory = inventory();
                world.tp_storage.items = vec![HistoryItem {
                    title: "Test visit".into(),
                    global: DVec3::new(256_040.0, 256_300.0, 22.0),
                    date: 1.0,
                    slurl: String::new(),
                }];
                let history = &world.tp_storage.items;
                let env = Env {
                    sort: PlacesSort::default(),
                    favorites: &[id(200)],
                    can_delete: &|_| true,
                };
                let cat = model::catalog(&world.inventory, &world.landmarks, &world.map, history, false);
                let mut places = PlacesUi::default();
                places.aurora.source = source;
                let lines = places.lines(&cat, history, &env);
                let key = lines
                    .iter()
                    .find_map(|l| match l {
                        Line::Place(k, _) => Some(*k),
                        _ => None,
                    })
                    .expect("a place in every source");
                let initial = initially_open.then_some(key);
                places.aurora.selected = initial;
                let images = HashMap::new();
                let mut emoji = crate::ui::emoji::Emoji::load();
                let mut names = HashSet::new();
                let mut wanted_images = HashSet::new();
                let mut groups = HashSet::new();
                let mut row_pos = Pos2::ZERO;
                let mut frame = |time, events, places: &mut PlacesUi| {
                    let mut actions = Vec::new();
                    let mut output = ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 1200.0))),
                            time: Some(time),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            let mut c = Ctx {
                                p: &p,
                                world: &world,
                                images: &images,
                                emoji: &mut emoji,
                                want_names: &mut names,
                                wanted_images: &mut wanted_images,
                                want_groups: &mut groups,
                            };
                            // History has a section header before its first row.
                            row_pos = ui.cursor().min + Vec2::new(80.0, if source == Source::History { 46.0 } else { 16.0 });
                            places.rows(ui, &mut c, &lines, false, &mut actions);
                        },
                    );
                    output.textures_delta.clear();
                    (row_pos, actions)
                };
                frame(0.0, vec![], &mut places);
                let (pos, _) = frame(0.01, vec![], &mut places);
                frame(1.0, pointer(pos, true), &mut places);
                let (_, actions) = frame(1.01, pointer(pos, false), &mut places);
                assert_eq!(places.aurora.selected, initial, "first click: {source:?}");
                assert!(actions.is_empty());
                assert!(places.confirm.is_none());
                frame(1.1, pointer(pos, true), &mut places);
                let (_, actions) = frame(1.11, pointer(pos, false), &mut places);
                assert_eq!(places.aurora.selected, initial, "double click: {source:?}");
                assert!(actions.is_empty(), "no profile request for a double click");
                match source {
                    Source::History => {
                        assert!(matches!(places.confirm, Some(Confirm::History { global, .. }) if global == history[0].global))
                    }
                    _ => assert!(matches!(places.confirm, Some(Confirm::Landmark { asset, .. }) if asset == id(1000))),
                }
                frame(1.8, vec![], &mut places);
                assert_eq!(places.aurora.selected, initial, "no delayed toggle after teleport");

                // A genuine single click still opens or closes the details, once.
                places.confirm = None;
                frame(2.0, pointer(pos, true), &mut places);
                frame(2.01, pointer(pos, false), &mut places);
                frame(2.35, vec![], &mut places);
                assert_eq!(places.aurora.selected, initial, "wait for the full configured interval");
                frame(2.5, vec![], &mut places);
                let toggled = (!initially_open).then_some(key);
                assert_eq!(places.aurora.selected, toggled, "single click: {source:?}");
                frame(2.8, vec![], &mut places);
                assert_eq!(places.aurora.selected, toggled, "only one toggle");

                frame(3.0, pointer(pos, true), &mut places);
                frame(3.01, pointer(pos, false), &mut places);
                places.set_source(Source::Folder(id(11)));
                frame(3.5, vec![], &mut places);
                assert_eq!(places.aurora.selected, None, "navigation cancels the pending click");
            }
        }
    }

    #[test]
    fn aurora_history_sections_fold_expand_and_open_while_filtering() {
        let library = Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let now = now_secs();
        let mut world = World::new(library);
        world.inventory = inventory();
        // Stored oldest-first because `history_sections` walks `tp_storage.items` in reverse.
        world.tp_storage.items = vec![
            HistoryItem {
                title: "Older Spot".into(),
                global: DVec3::new(256_080.0, 256_340.0, 22.0),
                date: now - 86_400.0 * 3.0,
                slurl: String::new(),
            },
            HistoryItem {
                title: "Today Spot".into(),
                global: DVec3::new(256_040.0, 256_300.0, 22.0),
                date: now - 60.0,
                slurl: String::new(),
            },
        ];
        let env = Env {
            sort: PlacesSort::default(),
            favorites: &[],
            can_delete: &|_| true,
        };
        let mut places = PlacesUi::default();
        places.aurora.source = Source::History;
        let images = std::collections::HashMap::new();
        let mut emoji = crate::ui::emoji::Emoji::load();
        let mut names = HashSet::new();
        let mut wanted_images = HashSet::new();
        let mut groups = HashSet::new();

        let place_names = |places: &PlacesUi, world: &World| -> Vec<String> {
            let cat = model::catalog(&world.inventory, &world.landmarks, &world.map, &world.tp_storage.items, false);
            places
                .lines(&cat, &world.tp_storage.items, &env)
                .into_iter()
                .filter_map(|l| match l {
                    Line::Place(_, place) => Some(place.name),
                    Line::Section { .. } => None,
                })
                .collect()
        };
        let place_count = |places: &PlacesUi, world: &World| place_names(places, world).len();
        let text_pos = |shapes: &[egui::epaint::ClippedShape], label: &str| -> Pos2 {
            fn find(shape: &egui::Shape, label: &str) -> Option<Pos2> {
                match shape {
                    egui::Shape::Text(t) if t.galley.text() == label => Some(t.pos + Vec2::new(6.0, t.galley.size().y * 0.5)),
                    egui::Shape::Vec(items) => items.iter().find_map(|s| find(s, label)),
                    _ => None,
                }
            }
            shapes.iter().find_map(|s| find(&s.shape, label)).expect(label)
        };
        let mut run = |events: Vec<egui::Event>, places: &mut PlacesUi| -> Vec<egui::epaint::ClippedShape> {
            let cat = model::catalog(&world.inventory, &world.landmarks, &world.map, &world.tp_storage.items, false);
            let lines = places.lines(&cat, &world.tp_storage.items, &env);
            let mut actions = Vec::new();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 800.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    let mut c = Ctx {
                        p: &p,
                        world: &world,
                        images: &images,
                        emoji: &mut emoji,
                        want_names: &mut names,
                        wanted_images: &mut wanted_images,
                        want_groups: &mut groups,
                    };
                    places.rows(ui, &mut c, &lines, false, &mut actions);
                },
            );
            output.textures_delta.clear();
            output.shapes
        };
        let mut click = |button: egui::PointerButton, label: &str, places: &mut PlacesUi| {
            let shapes = run(vec![], places);
            let pos = text_pos(&shapes, label);
            for pressed in [true, false] {
                run(
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    places,
                );
            }
        };

        let first_section = {
            let cat = model::catalog(&world.inventory, &world.landmarks, &world.map, &world.tp_storage.items, false);
            places
                .lines(&cat, &world.tp_storage.items, &env)
                .into_iter()
                .find_map(|l| match l {
                    Line::Section { section, title, .. } => Some((section, title)),
                    _ => None,
                })
                .expect("first history section")
        };
        let first_header = first_section.1.ui_upper();
        assert_eq!(place_count(&places, &world), 2);

        // Click first section header (Today) to collapse it.
        click(egui::PointerButton::Primary, &first_header, &mut places);
        assert!(places.collapsed.contains(&first_section.0));
        assert_eq!(place_names(&places, &world), vec!["Older Spot"]);

        // Filtering opens the collapsed section temporarily; clearing folds it again.
        places.filter = "Today Spot".into();
        assert_eq!(place_names(&places, &world), vec!["Today Spot"]);
        places.filter.clear();
        assert!(places.collapsed.contains(&first_section.0));
        assert_eq!(place_names(&places, &world), vec!["Older Spot"]);

        // Click the collapsed section header again to expand it.
        click(egui::PointerButton::Primary, &first_header, &mut places);
        assert!(!places.collapsed.contains(&first_section.0));
        assert_eq!(place_count(&places, &world), 2);

        // Context menu Collapse all folds both sections and clears selection.
        places.aurora.selected = Some(Key::Visit(0));
        click(egui::PointerButton::Secondary, &first_header, &mut places);
        click(
            egui::PointerButton::Primary,
            aurora_i18n::tr!("ui-places-collapse-all-folders"),
            &mut places,
        );
        assert_eq!(place_count(&places, &world), 0);
        assert_eq!(places.aurora.selected, None);

        // Context menu Expand all reopens both sections.
        click(egui::PointerButton::Secondary, &first_header, &mut places);
        click(
            egui::PointerButton::Primary,
            aurora_i18n::tr!("ui-places-expand-all-folders"),
            &mut places,
        );
        assert_eq!(place_count(&places, &world), 2);
    }

    #[test]
    fn history_section_header_grows_with_large_text() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 2.0);
        let p = theme.palette();
        let mut height = 0.0;
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 200.0))),
                ..Default::default()
            },
            |ui| {
                height = widgets::collapsing_header(ui, &p, egui::Id::unique("test-history-header"), "TODAY", Some("12"), true, true)
                    .rect
                    .height();
            },
        );
        output.textures_delta.clear();
        assert!(height > 24.0, "expected header to grow past 24 px at 2x text scale, got {height}");
    }
}
