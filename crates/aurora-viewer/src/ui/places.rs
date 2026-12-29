// Original copyright notices of the code this file ports or follows, from the
// Firestorm sources (indra/):
//   [Firestorm] newview/fsfloaterplacedetails.cpp, newview/fsfloaterplacedetails.h
//     Copyright (c) 2012 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/llfloatersidepanelcontainer.cpp,
//   newview/llfloatersidepanelcontainer.h, newview/llpanellandmarks.cpp,
//   newview/llpanelplaces.cpp, newview/llpanelplaces.h,
//   newview/llpanelteleporthistory.cpp, newview/llplacesinventorypanel.cpp,
//   newview/llplacesinventorypanel.h, newview/llslurl.cpp, newview/llslurl.h,
//   newview/llteleporthistorystorage.cpp, newview/llteleporthistorystorage.h
//     Copyright (C) 2010-2011, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, clearing teleport history,
//     Teleport/Map/Profile buttons and empty folders hidden by filter), Beq
//     Janus (FS:Beq, teleport history time zone) and Kitty Barnett (RLVa:KB,
//     @showloc hidden region)
//   [Firestorm] newview/skins/default/xui/en/menu_places_gear_folder.xml,
//   newview/skins/default/xui/en/menu_places_gear_landmark.xml,
//   newview/skins/default/xui/en/menu_places_gear_sorting.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "Places" window, as Firestorm shows it by default (LLFloaterSidePanelContainer
//! "places" with LLPanelPlaces; FSUseStandalonePlaceDetailsFloater off).
//! Port of LLPanelPlaces, LLLandmarksPanel / LLFavoritesPanel and
//! LLTeleportHistoryPanel (indra/newview/llpanelplaces.cpp,
//! llpanellandmarks.cpp, llpanelteleporthistory.cpp, floater_places.xml,
//! panel_places.xml, panel_landmarks.xml, panel_favorites.xml,
//! panel_teleport_history.xml and their menus, originally LGPL 2.1):
//! a filter, the ⚙ / sort / + / trash buttons, three tabs (Favorites: the
//! Favorites folder, Landmarks: the Landmarks folder tree, Teleport
//! history: the saved teleport history in day sections), and at the bottom
//! Teleport / Map / Profile (FIRE-31033). The profile of a place link,
//! a history entry or a landmark replaces the tabs, with a back arrow
//! (`place_details.rs` draws it). Double-click teleports, after the
//! TeleportFromLandmark / TeleportToHistoryEntry confirmations.
//!
//! Aurora's own look of the window (the default) is `places/aurora.rs`, on
//! the data of `places/model.rs`; Preferences › Aurora › Places brings these
//! tabs back.

pub mod aurora;
pub(crate) mod drag;
pub mod legacy_inventory;
pub mod model;

use super::place_details::{self, ButtonLook, Ctx};
use super::widgets::{self, Floater};
use crate::settings::HistoryZone;
use crate::theme::Palette;
use crate::world::World;
use crate::world::inventory::{FetchState, Inventory};
use crate::world::landmarks::Resolved;
use crate::world::place_details::Source;
use crate::world::tphistory::{self, HistoryItem};
use egui::{RichText, Sense, Vec2};
use glam::DVec3;
use legacy_inventory::{
    Action as InventoryAction, Command as InventoryCommand, Env as InventoryEnv, Request as InventoryRequest, Target as InventoryTarget,
};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub const TAB_FAVORITES: usize = 0;
pub const TAB_LANDMARKS: usize = 1;
pub const TAB_HISTORY: usize = 2;

/// FT_FAVORITE / FT_LANDMARK folder types.
const FOLDER_FAVORITES: i32 = 23;
pub(crate) const FOLDER_LANDMARKS: i32 = 3;
/// AURORA_DEMO_PLACES and the like: a tab by its name or index (the former
/// French names are still accepted).
pub fn tab_from_name(name: &str) -> Option<usize> {
    match name.trim().to_lowercase().as_str() {
        "favorites" | "favoris" | "0" => Some(TAB_FAVORITES),
        "landmarks" | "reperes" | "repères" | "1" => Some(TAB_LANDMARKS),
        // history-big: same tab, a large demo history (#2955)
        "history" | "historique" | "history-big" | "2" => Some(TAB_HISTORY),
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Sel {
    Item(Uuid),
    Folder(Uuid),
    /// Index in `World::tp_storage.items`.
    History(usize),
}

/// A confirmation in progress (notifications.xml).
enum Confirm {
    /// TeleportFromLandmark.
    Landmark {
        asset: Uuid,
        name: String,
        /// Asked by Command Search, which lists no place under `@showloc`.
        from_search: bool,
    },
    /// TeleportToHistoryEntry.
    History { global: DVec3, title: String },
    /// Teleport home, asked by Command Search.
    Home,
    /// ConfirmClearTeleportHistory.
    Clear,
}

pub enum PlacesAction {
    /// A place link or a history entry from its profile (no confirmation),
    /// or a confirmed history entry (LLTeleportHistoryStorage::goToItem).
    Teleport(DVec3),
    /// A confirmed landmark (teleport_via_landmark).
    TeleportLandmark(Uuid),
    /// A confirmed Teleport home (Command Search).
    TeleportHome,
    ShowOnMap(DVec3),
    /// Show a profile (LLPanelPlaces::onOpen with its key).
    OpenProfile(Source),
    /// The back arrow.
    CloseProfile,
    RemoveHistory(usize),
    /// Confirmed "Clear teleport history".
    ClearHistory,
    /// "Sort by date" (LandmarksSortedByDate).
    SortByDate(bool),
    /// "Do not show again" ticked in an accepted teleport confirmation.
    StopConfirmingTeleports,
    /// "Add landmark" (LLLandmarksPanel::onAddAction "add_landmark"): the
    /// Create Landmark window, saving in the selected folder if any.
    CreateLandmark(Option<Uuid>),
    /// "Create pick" of a landmark (item, asset): its parcel is asked first.
    CreatePick {
        item: Uuid,
        asset: Uuid,
    },
    /// An inventory change (a star, a folder, notes, a name,
    /// a deletion), sent as the inventory window sends its own.
    Edit(aurora_net::inventory::operations::Mutation),
    /// A folder named in Legacy Places, with Places-owned completion feedback.
    CreateLegacyFolder(aurora_net::inventory::operations::Mutation),
    /// A refused Places action, shown locally and through the inventory notice.
    Notice(String),
    /// Legacy Places shares the Inventory clipboard and mutation pipeline.
    Inventory(InventoryRequest),
    /// Delete landmarks or a folder of theirs, asked in Aurora's look.
    Delete(Vec<Uuid>),
    /// A favourite was starred: its row is marked as just added.
    ExpectFavorite,
    /// A favourite dropped before the one at that rank of the bar.
    MoveFavorite(Uuid, usize),
    /// "Place profile": the standalone window of FSFloaterPlaceDetails.
    OpenWindow(Source),
    /// The order of Aurora's lists.
    Sort(model::PlacesSort),
    /// The history's time zone (FSTPHistoryTZ).
    HistoryZone(HistoryZone),
    ImportLegacyHistory,
    ChooseLegacyHistoryFolder,
}

/// One line of a landmarks tab.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub depth: usize,
    pub id: Uuid,
    pub name: String,
    /// None: a landmark; Some(open): a folder.
    pub folder: Option<bool>,
}

/// The Favorites or Landmarks folder of our inventory, the one the rail lists
/// (`model::folders`) when an account has two.
///
/// Delegates to [`Inventory::system_folder`]: prefer the folder under My
/// Inventory, lowest id on a tie. An OpenSim or hypergrid inventory can also
/// hold a Favorites folder under My Suitcase; a hash-order `.find` could pick
/// that one and send a starred landmark there while the Favorites bar lists
/// My Inventory's.
pub(crate) fn system_folder(inv: &Inventory, kind: i32) -> Option<Uuid> {
    inv.system_folder(kind)
}

fn matches(name: &str, filter: &str) -> bool {
    filter.is_empty() || name.to_lowercase().contains(&filter.to_lowercase())
}

/// Does a folder hold a landmark the filter keeps (FIRE-31051: folders
/// without one are hidden while filtering)?
fn has_match(inv: &Inventory, folder: Uuid, filter: &str, depth: usize) -> bool {
    let Some(f) = inv.folders.get(&folder) else {
        return false;
    };
    depth < 32
        && (f
            .items
            .iter()
            .filter_map(|i| crate::world::landmarks::inventory_item(inv, *i))
            .any(|i| matches(&i.name, filter))
            || f.children.iter().any(|c| has_match(inv, *c, filter, depth + 1)))
}

/// The deepest row drawn by the Legacy Landmarks tree.
const MAX_LANDMARK_ROW_DEPTH: usize = 32;

/// The lines of a landmarks tab (LLPlacesInventoryPanel limited to
/// landmarks): sub-folders by name, then landmarks newest first when sorted
/// by date (SO_DATE) or by name. Without a filter every folder shows
/// (SHOW_ALL_FOLDERS) in the Landmarks tab, only those holding landmarks in
/// Favorites; with one, only folders holding a match, opened.
pub fn landmark_rows(inv: &Inventory, root: Uuid, filter: &str, by_date: bool, open: &HashSet<Uuid>, all_folders: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    add_rows(inv, root, filter, by_date, open, all_folders, 0, &mut rows);
    rows
}

#[allow(clippy::too_many_arguments)]
fn add_rows(
    inv: &Inventory,
    folder: Uuid,
    filter: &str,
    by_date: bool,
    open: &HashSet<Uuid>,
    all: bool,
    depth: usize,
    rows: &mut Vec<Row>,
) {
    let Some(f) = inv.folders.get(&folder) else {
        return;
    };
    if depth > MAX_LANDMARK_ROW_DEPTH {
        return;
    }
    let mut kids: Vec<_> = f.children.iter().filter_map(|c| inv.folders.get(c)).collect();
    kids.sort_by_key(|k| crate::natural_order::key(&k.info.name));
    for k in kids {
        let keep = if filter.is_empty() {
            all || has_match(inv, k.info.id, "", 0)
        } else {
            has_match(inv, k.info.id, filter, 0)
        };
        if !keep {
            continue;
        }
        let is_open = !filter.is_empty() || open.contains(&k.info.id);
        rows.push(Row {
            depth,
            id: k.info.id,
            name: k.info.name.clone(),
            folder: Some(is_open),
        });
        if is_open {
            add_rows(inv, k.info.id, filter, by_date, open, all, depth + 1, rows);
        }
    }
    let mut items: Vec<_> = f
        .items
        .iter()
        .filter_map(|id| crate::world::landmarks::inventory_item(inv, *id).map(|item| (*id, item)))
        .filter(|(_, i)| matches(&i.name, filter))
        .collect();
    if by_date {
        items.sort_by(|(a_id, a), (b_id, b)| {
            inv.items[b_id]
                .created_at
                .cmp(&inv.items[a_id].created_at)
                .then_with(|| crate::natural_order::cmp(&a.name, &b.name))
        });
    } else {
        items.sort_by_key(|(_, i)| crate::natural_order::key(&i.name));
    }
    rows.extend(items.into_iter().map(|(id, i)| Row {
        depth,
        id,
        name: i.name.clone(),
        folder: None,
    }));
}

/// The history in its sections (LLTeleportHistoryPanel::refresh): newest
/// first, filtered by title; empty sections are left out. `offset`: the
/// zone's, `history_offset`.
pub fn history_sections(items: &[HistoryItem], filter: &str, now: f64, offset: f64) -> Vec<(usize, Vec<usize>)> {
    let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
    let section_for = tphistory::history_section_lookup(now, offset);
    for (i, it) in items.iter().enumerate().rev() {
        if !tphistory::history_matches(&it.title, filter) {
            continue;
        }
        let s = section_for(it.date);
        match out.last_mut() {
            Some((last, v)) if *last == s => v.push(i),
            _ => out.push((s, vec![i])),
        }
    }
    out
}

/// The region of a SLURL for a global position: the map's, else the region
/// part of a history title ("Parcel, Region"). Under @showloc a connected
/// region is "(Hidden region)" in it (`slurl::make`), as
/// LLTeleportHistoryPanel::onCopySLURL copies LLSLURL::getSLURLString
/// (llpanelteleporthistory.cpp, llslurl.cpp) with no RLVa test of its own.
fn slurl_at(world: &World, global: DVec3, title: &str) -> Option<String> {
    let region = world
        .map
        .sim_at_global(global.x, global.y)
        .map(|(_, s)| s.name.clone())
        .or_else(|| title.rsplit(", ").next().map(str::to_owned))
        .filter(|r| !r.is_empty())?;
    let (x, y) = world.map.local_xy(global.x, global.y);
    let pos = glam::Vec3::new(x as f32, y as f32, global.z as f32);
    Some(crate::slurl::make(&region, pos))
}

fn now_secs() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Seconds to add to UTC for the history's zone at `now`, as
/// LLStringOps::getPacificTimeOffset and getLocalTimeOffset give it (the
/// offset of the moment, for every entry).
pub(crate) fn history_offset(zone: HistoryZone, now: f64) -> f64 {
    use crate::settings::ClockZone;
    let clock = match zone {
        HistoryZone::Utc => return 0.0,
        HistoryZone::Slt => ClockZone::Slt,
        HistoryZone::Local => ClockZone::Local,
    };
    super::bars::clock::offset(clock, now as i64) as f64
}

/// menu_teleport_history_gear.xml's "Select Timezone..." (FS:Beq): UTC,
/// SLT or local time for the days and hours of the history, both looks.
fn history_zone_menu(ui: &mut egui::Ui, p: &Palette, zone: HistoryZone, actions: &mut Vec<PlacesAction>) {
    super::menu::submenu(ui, p, "clock-filled", aurora_i18n::tr!("ui-places-history-time-zone"), true, |ui| {
        for (choice, label) in [
            (HistoryZone::Utc, aurora_i18n::tr!("ui-places-history-zone-utc")),
            (HistoryZone::Slt, aurora_i18n::tr!("ui-options-clock-zone-slt")),
            (HistoryZone::Local, aurora_i18n::tr!("ui-options-clock-zone-local")),
        ] {
            if super::menu::check(ui, p, "clock-filled", label, zone == choice, true) && zone != choice {
                actions.push(PlacesAction::HistoryZone(choice));
            }
        }
    });
}

fn legacy_history_menu(ui: &mut egui::Ui, p: &Palette, world: &World, demo_import_menu: bool, actions: &mut Vec<PlacesAction>) {
    if !demo_import_menu && world.login.is_none() {
        return;
    }
    super::menu::separator(ui, p);
    if super::menu::item(ui, p, "file-import", aurora_i18n::tr!("ui-places-legacy-history-import")) {
        actions.push(PlacesAction::ImportLegacyHistory);
    }
    if super::menu::item(ui, p, "folder-open-filled", aurora_i18n::tr!("ui-places-legacy-history-folder")) {
        actions.push(PlacesAction::ChooseLegacyHistoryFolder);
    }
}

#[derive(Default)]
pub struct PlacesUi {
    pub tab: usize,
    filter: String,
    selected: Option<Sel>,
    /// Folders opened in the landmarks tabs.
    open_folders: HashSet<Uuid>,
    /// History sections closed by the user (isAccordionCollapsedByUser).
    collapsed: HashSet<usize>,
    confirm: Option<Confirm>,
    /// The destination captured by the Legacy folder menu and the name being typed.
    legacy_new_folder: Option<(Uuid, String)>,
    /// The pending inventory request and the folder ID it asked to create.
    legacy_folder_pending: Option<(Uuid, Uuid)>,
    /// The server-assigned folder ID to scroll into view on Landmarks.
    legacy_folder_reveal: Option<Uuid>,
    /// The latest folder-creation error, until dismissed or another write starts.
    legacy_folder_notice: Option<String>,
    legacy_rename: Option<(InventoryTarget, String)>,
    /// The box "Do not show again" of the teleport confirmation on screen.
    dont_ask: bool,
    /// Landmark assets to load / resolve (the app calls Landmarks::resolve).
    pub want_landmarks: HashSet<Uuid>,
    /// Inventory folders to fetch.
    pub want_folders: HashSet<Uuid>,
    /// Map cells (region grid x, y) whose region names Aurora's rows wait for.
    pub want_cells: Vec<(i64, i64)>,
    /// Parcel snapshots of Aurora's rows on screen without a thumbnail
    /// (spot, global point, region id or nil), for `World::place_snapshots`.
    pub want_snapshots: Vec<(crate::world::place_snapshots::Spot, glam::DVec3, Uuid)>,
    /// Aurora's look.
    pub aurora: aurora::AuroraState,
    raise: bool,
    /// The Legacy tabs' Teleport / Map / Profile bar: the width it needs to
    /// show its three equal buttons whole, as measured last frame (0 before
    /// it is drawn). The window's minimum width follows it.
    legacy_bar_width: f32,
    /// The history's time zone, `Settings::tp_history_zone`, set by the app
    /// before each frame.
    pub history_zone: HistoryZone,
    /// AURORA_DEMO_PLACES=…:utc / :local: that zone for the run, until one
    /// is chosen in the menu (not saved).
    pub demo_zone: Option<HistoryZone>,
    /// AURORA_DEMO_PLACES=…:classic: the Legacy Viewer's tabs for this run,
    /// whatever Preferences › Aurora › Places says (not saved).
    pub demo_classic: bool,
    /// In the offline demo, show the import menu without looking for real histories.
    pub demo_import_menu: bool,
    /// `HistoryStorage::moved` when this window last looked.
    history_moved: u64,
}

impl PlacesUi {
    pub fn history_reordered(&mut self) {
        if matches!(self.selected, Some(Sel::History(_))) {
            self.selected = None;
        }
        self.aurora.history_reordered();
    }

    /// The session ended: a question left open ends with it.
    pub fn forget_question(&mut self) {
        self.confirm = None;
        self.legacy_new_folder = None;
        self.legacy_folder_pending = None;
        self.legacy_folder_reveal = None;
        self.legacy_folder_notice = None;
        self.legacy_rename = None;
        self.dont_ask = false;
    }

    /// "open_landmark_tab" / "open_teleport_history_tab": the lists on a tab.
    pub fn open_tab(&mut self, tab: usize) {
        self.tab = tab.min(TAB_HISTORY);
        self.selected = None;
        self.legacy_folder_reveal = None;
        self.aurora.open_tab(self.tab);
        self.raise = true;
    }

    /// The window, when open, shows the teleport history: the History tab
    /// of the classic look (`classic`) or of Aurora's.
    pub fn history_shown(&self, classic: bool) -> bool {
        if classic {
            self.tab == TAB_HISTORY
        } else {
            self.aurora.source == aurora::Source::History
        }
    }

    /// Bring the window to the front (a profile was opened).
    pub fn raise(&mut self) {
        self.raise = true;
    }

    /// A place profile opened from outside the lists (a notecard's landmark,
    /// the inventory, the map): the window comes to the front and Aurora's
    /// shows that profile (LLFloaterSidePanelContainer::showPanel "places",
    /// indra/newview/fsfloaterplacedetails.cpp). The Legacy tabs show any
    /// open profile on their own and clear the flag.
    pub fn show_profile(&mut self) {
        self.raise();
        self.aurora.opened = true;
    }

    /// TeleportFromLandmark from elsewhere (a standalone landmark window).
    pub fn confirm_landmark(&mut self, asset: Uuid, name: String) {
        self.confirm = Some(Confirm::Landmark {
            asset,
            name,
            from_search: false,
        });
    }

    /// `confirm_landmark` for a place found by Command Search.
    pub fn confirm_search_landmark(&mut self, asset: Uuid, name: String) {
        self.confirm = Some(Confirm::Landmark {
            asset,
            name,
            from_search: true,
        });
    }

    /// Teleport home asked by Command Search, under the same setting as a
    /// landmark.
    pub fn confirm_search_home(&mut self) {
        self.confirm = Some(Confirm::Home);
    }

    /// `@showloc` that comes while the palette's question stands takes the
    /// question back: its text names the place.
    fn withdraw_search_question(&mut self, location_hidden: bool) {
        if location_hidden && matches!(self.confirm, Some(Confirm::Landmark { from_search: true, .. })) {
            self.confirm = None;
            // a box ticked for this question is not the next one's answer
            self.dont_ask = false;
        }
    }

    /// `confirm_teleports`: `Settings::confirm_teleports`, off once the box
    /// "Do not show again" of a teleport confirmation was ticked.
    /// `aurora`: Aurora's look and what it needs, None for the Legacy
    /// Viewer's tabs.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        c: &mut Ctx,
        open: &mut bool,
        by_date: bool,
        confirm_teleports: bool,
        aurora: Option<&aurora::Env>,
        legacy: Option<&InventoryEnv>,
    ) -> Vec<PlacesAction> {
        let mut actions = Vec::new();
        // an arrival at a place already visited: the notes shown would be
        // written to the visit that took its index
        if std::mem::replace(&mut self.history_moved, c.world.tp_storage.moved) != c.world.tp_storage.moved {
            self.history_reordered();
        }
        self.withdraw_search_question(c.world.rlva.has("showloc"));
        self.show_confirm(ctx, c.p, confirm_teleports, &mut actions);
        if !*open {
            self.legacy_new_folder = None;
            legacy_inventory::release_focus(ctx);
            self.legacy_rename = None;
            self.aurora.pending_click = None;
            return actions;
        }
        if std::mem::take(&mut self.raise) {
            widgets::expand_floater(ctx, "places");
        }
        let screen = ctx.content_rect();
        // floater_places.xml: 333 x 588 (200 x 200 at least)
        let size = Vec2::new(400.0, 588.0);
        let pos = screen.center() - size * 0.5 + Vec2::new(120.0, 0.0);
        let mut floater = Floater::new("places", aurora_i18n::tr!("common-places"), pos, size);
        floater.min_size = Vec2::new(260.0, 300.0);
        if let Some(env) = aurora {
            self.legacy_new_folder = None;
            // A Legacy notice must not overlap the Aurora search row.
            self.legacy_folder_notice = None;
            legacy_inventory::release_focus(ctx);
            self.legacy_rename = None;
            // the mockup's panes reach the window's edges
            floater.flush_body = true;
            floater.min_size = Vec2::new(320.0, 360.0);
            floater.show(ctx, c.p, open, |ui| {
                let body = egui::Rect::from_min_max(ui.cursor().min, ui.max_rect().max);
                let mut child = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(body)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                child.set_clip_rect(body.intersect(ui.clip_rect()));
                self.aurora_body(&mut child, c, env, legacy, &mut actions);
                ui.allocate_rect(body, Sense::hover());
            });
            return actions;
        }
        self.aurora.pending_click = None;
        // a profile shown here is the Legacy tabs' own: Aurora's must not
        // take it over after a switch of look
        self.aurora.opened = false;
        // panel_places.xml keeps Teleport / Map / Profile side by side, each
        // a third of the row: with a larger text they need more than the
        // 260 points, so the window keeps at least what they need (#2641
        // checked them up to text × 1)
        floater.min_size.x = floater.min_size.x.max(self.legacy_bar_width + widgets::floater_chrome(ctx).x);
        floater.show(ctx, c.p, open, |ui| {
            let body = egui::Rect::from_min_max(ui.cursor().min, ui.max_rect().max);
            ui.allocate_rect(body, Sense::hover());
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(body)
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            child.set_clip_rect(body.intersect(ui.clip_rect()));
            let ui = &mut child;
            self.show_legacy_folder_notice(ui, c.p);
            match c.world.place_details.panel.clone() {
                Some(place) => {
                    legacy_inventory::release_focus(ctx);
                    self.legacy_rename = None;
                    self.legacy_new_folder = None;
                    self.profile_view(ui, c, &place, false, legacy, &mut actions);
                }
                None => self.list_view(ui, c, by_date, &mut actions, legacy),
            }
        });
        if *open && !widgets::floater_minimized(ctx, "places") {
            if self.tab == TAB_LANDMARKS {
                self.show_legacy_folder_dialog(ctx, c.p, &c.world.inventory, legacy, &mut actions);
            } else {
                self.legacy_new_folder = None;
            }
            self.show_legacy_rename(ctx, c.p, &c.world.inventory, legacy, &mut actions);
        } else {
            self.legacy_new_folder = None;
            legacy_inventory::release_focus(ctx);
            self.legacy_rename = None;
        }
        actions
    }

    fn inventory_target(&self) -> Option<InventoryTarget> {
        InventoryTarget::new(self.tab, self.selected)
    }

    fn inventory_enabled(&self, inv: &Inventory, env: Option<&InventoryEnv>, command: InventoryCommand) -> bool {
        self.legacy_rename.is_none()
            && self
                .inventory_target()
                .is_some_and(|target| env.is_some_and(|env| env.enabled(inv, target, command)))
    }

    fn inventory_action(&self, action: InventoryAction, actions: &mut Vec<PlacesAction>) {
        if let Some(target) = self.inventory_target() {
            actions.push(PlacesAction::Inventory(InventoryRequest { target, action }));
        }
    }

    fn begin_legacy_rename(&mut self, inv: &Inventory) {
        if let Some(target) = self.inventory_target()
            && let Some(id) = target.id(inv)
        {
            self.legacy_rename = Some((target, crate::world::inventory::actions::name(inv, id)));
        }
    }

    fn show_legacy_rename(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        inv: &Inventory,
        env: Option<&InventoryEnv>,
        actions: &mut Vec<PlacesAction>,
    ) {
        let Some((target, mut name)) = self.legacy_rename.take() else {
            return;
        };
        if !env.is_some_and(|env| env.enabled(inv, target, InventoryCommand::Rename)) {
            return;
        }
        match aurora::name_dialog(ctx, p, "places_legacy_rename", aurora_i18n::tr!("common-rename"), &mut name) {
            Some(true) => actions.push(PlacesAction::Inventory(InventoryRequest {
                target,
                action: InventoryAction::Rename(name),
            })),
            Some(false) => {}
            None => self.legacy_rename = Some((target, name)),
        }
    }

    fn show_confirm(&mut self, ctx: &egui::Context, p: &Palette, confirm_teleports: bool, actions: &mut Vec<PlacesAction>) {
        let Some(confirm) = &self.confirm else {
            return;
        };
        // the question of a teleport (with its "Do not show again" box)
        let teleport = match confirm {
            Confirm::Landmark { name, .. } => Some(aurora_i18n::tr!(
                "ui-places-do-you-really-want-to-teleport-to",
                name = name.to_string()
            )),
            Confirm::History { title, .. } => Some(aurora_i18n::tr!("ui-places-teleport-to", title = title.to_string())),
            Confirm::Home => Some(aurora_i18n::tr!(
                "ui-places-teleport-to",
                title = aurora_i18n::tr!("common-home").to_string()
            )),
            Confirm::Clear => None,
        };
        let answer = match teleport {
            // turned off: the teleport starts without a question
            Some(_) if !confirm_teleports => Some(true),
            Some(text) => super::context::teleport_confirm(ctx, p, "places_confirm", &text, &mut self.dont_ask),
            None => {
                let mut answer = None;
                let modal = crate::ui::widgets::Modal::new(egui::Id::unique("places_confirm")).show(ctx, |ui| {
                    ui.set_width(340.0);
                    ui.label(
                        RichText::new(aurora_i18n::tr!("common-teleport-history"))
                            .size(15.0)
                            .strong()
                            .color(p.ink),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(aurora_i18n::tr!("ui-places-do-you-really-want-to-clear-your-teleport-history"))
                            .size(12.5)
                            .color(p.muted),
                    );
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if widgets::default_button(widgets::flat_button(ui, p, aurora_i18n::tr!("common-ok"))).clicked() {
                            answer = Some(true);
                        }
                        if widgets::flat_button(ui, p, aurora_i18n::tr!("common-cancel")).clicked() {
                            answer = Some(false);
                        }
                    });
                });
                if modal.should_close() && answer.is_none() {
                    answer = Some(false);
                }
                answer
            }
        };
        if let Some(yes) = answer {
            let dont_ask = std::mem::take(&mut self.dont_ask);
            if yes && let Some(c) = self.confirm.take() {
                if dont_ask && !matches!(c, Confirm::Clear) {
                    actions.push(PlacesAction::StopConfirmingTeleports);
                }
                actions.push(match c {
                    Confirm::Landmark { asset, .. } => PlacesAction::TeleportLandmark(asset),
                    Confirm::History { global, .. } => PlacesAction::Teleport(global),
                    Confirm::Home => PlacesAction::TeleportHome,
                    Confirm::Clear => PlacesAction::ClearHistory,
                });
            }
            self.confirm = None;
        }
    }

    // ---------------------------------------------------------------- lists

    fn list_view(&mut self, ui: &mut egui::Ui, c: &mut Ctx, by_date: bool, actions: &mut Vec<PlacesAction>, legacy: Option<&InventoryEnv>) {
        let p = c.p;
        let world = c.world;
        let history = self.tab == TAB_HISTORY;
        if history || legacy.is_none() {
            legacy_inventory::release_focus(ui.ctx());
        }
        // top_menu_panel: filter, ⚙, sort, + and trash (the last two hidden
        // for the history, which creates and deletes nothing)
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let buttons = if history { 2.0 } else { 4.0 };
            let w = (ui.available_width() - buttons * 25.0).max(60.0);
            crate::ui::widgets::search_text_edit(ui, p, &mut self.filter, |edit| {
                edit.hint_text(aurora_i18n::tr!("ui-places-filter-places")).desired_width(w)
            });
            widgets::icon_menu(ui, p, "settings-filled", aurora_i18n::tr!("ui-places-show-options"), |ui| {
                if history {
                    self.history_item_menu(ui, p, world, actions);
                    legacy_history_menu(ui, p, world, self.demo_import_menu, actions);
                } else {
                    self.landmark_gear_menu(ui, p, world, by_date, actions, legacy);
                }
            });
            widgets::icon_menu(
                ui,
                p,
                "sort-ascending-2-filled",
                aurora_i18n::tr!("ui-places-show-sorting-options"),
                |ui| {
                    if history {
                        self.history_gear_menu(ui, p, world, actions);
                    } else {
                        self.sorting_menu(ui, p, world, by_date, actions);
                    }
                },
            );
            if !history {
                widgets::icon_menu(ui, p, "plus", aurora_i18n::tr!("ui-places-add-a-new-landmark-or-folder"), |ui| {
                    self.legacy_add_folder_menu(ui, p, &world.inventory, legacy, true, aurora_i18n::tr!("ui-places-add-folder"));
                    // "add_landmark_root": the Landmarks folder
                    if super::menu::item(ui, p, "map-pin-filled", aurora_i18n::tr!("ui-places-add-landmark")) {
                        actions.push(PlacesAction::CreateLandmark(None));
                    }
                });
                if widgets::icon_button(
                    ui,
                    p,
                    "trash-filled",
                    aurora_i18n::tr!("common-delete"),
                    self.inventory_enabled(&world.inventory, legacy, InventoryCommand::Delete),
                ) {
                    self.inventory_action(InventoryAction::Delete, actions);
                }
            }
        });
        ui.add_space(4.0);
        let before = self.tab;
        widgets::tabs(
            ui,
            p,
            &mut self.tab,
            &[
                (aurora_i18n::tr!("common-favorites"), true),
                (aurora_i18n::tr!("common-landmarks"), true),
                (aurora_i18n::tr!("ui-places-teleport-history"), true),
            ],
        );
        if before != self.tab {
            self.selected = None;
            self.legacy_folder_reveal = None;
            self.legacy_rename = None;
            legacy_inventory::release_focus(ui.ctx());
        }
        let history = self.tab == TAB_HISTORY;
        ui.add_space(4.0);
        // panel_places.xml: button_layout_panel keeps its height at the
        // bottom and places_layout_panel takes what is left above it. A
        // fixed share for the buttons cut them off once the theme's spacing
        // and button height outgrew it (#2641)
        let (mut list, foot) = widgets::above_footer(ui);
        if !history && legacy.is_some() {
            let rect = list.available_rect_before_wrap();
            legacy_inventory::list_focus(&mut list, rect);
        }
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt(("places-list", self.tab))
            .auto_shrink([false, false])
            .show(&mut list, |ui| {
                if history {
                    self.history_list(ui, p, world, actions);
                } else {
                    self.landmark_list(ui, p, world, by_date, actions, legacy);
                }
            });
        if !history
            && self.legacy_rename.is_none()
            && legacy.is_some()
            && !actions.iter().any(|action| matches!(action, PlacesAction::Inventory(_)))
            && let Some(shortcut) = legacy_inventory::shortcut(&mut list)
        {
            match shortcut {
                legacy_inventory::Shortcut::Rename if self.inventory_enabled(&world.inventory, legacy, InventoryCommand::Rename) => {
                    self.begin_legacy_rename(&world.inventory);
                }
                legacy_inventory::Shortcut::Action(action) => self.inventory_action(action, actions),
                _ => {}
            }
        }
        foot.show(ui, |ui| {
            ui.add_space(6.0);
            self.list_buttons(ui, p, world, actions);
        });
    }

    /// The landmark selected, with its asset.
    fn selected_landmark<'w>(&self, world: &'w World) -> Option<&'w aurora_net::inventory::InvItem> {
        match self.selected {
            Some(Sel::Item(id)) => crate::world::landmarks::inventory_item(&world.inventory, id),
            _ => None,
        }
    }

    fn landmark_list(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        world: &World,
        by_date: bool,
        actions: &mut Vec<PlacesAction>,
        legacy: Option<&InventoryEnv>,
    ) {
        let kind = if self.tab == TAB_FAVORITES {
            FOLDER_FAVORITES
        } else {
            FOLDER_LANDMARKS
        };
        let Some(root) = system_folder(&world.inventory, kind) else {
            ui.label(RichText::new(place_details::loading()).size(12.0).color(p.muted));
            return;
        };
        // fetch what is shown (and everything while filtering)
        self.want_fetch(&world.inventory, root, !self.filter.is_empty(), 0);
        // Favorites keep their own order (EXT-1758): by name here
        let by_date = by_date && self.tab == TAB_LANDMARKS;
        if widgets::search_cleared(ui)
            && let Some(Sel::Folder(id) | Sel::Item(id)) = self.selected
        {
            self.open_folders
                .extend(crate::world::inventory::actions::ancestors(&world.inventory, id).skip(1));
        }
        let reveal = self.legacy_folder_reveal.take();
        let rows = landmark_rows(
            &world.inventory,
            root,
            self.filter.trim(),
            by_date,
            &self.open_folders,
            self.tab == TAB_LANDMARKS,
        );
        if rows.is_empty() {
            let fetching = world.inventory.folders.get(&root).is_some_and(|f| f.state != FetchState::Fetched);
            let text = if fetching {
                place_details::loading()
            } else if self.tab == TAB_FAVORITES {
                // FavoritesNoMatchingItems
                aurora_i18n::tr!("ui-places-drag-a-landmark-here-to-add-it-to-your")
            } else {
                // PlacesNoMatchingItems (the search is not ported yet)
                aurora_i18n::tr!("ui-places-did-not-find-what-you-were-looking-for-try-2")
            };
            ui.add(egui::Label::new(RichText::new(text).size(12.0).color(p.muted)).wrap());
            return;
        }
        for row in rows {
            let sel = match row.folder {
                Some(_) => Sel::Folder(row.id),
                None => Sel::Item(row.id),
            };
            let icon = match row.folder {
                Some(true) => "folder-open-filled",
                Some(false) => "folder-filled",
                None => "map-pin-filled",
            };
            // a landmark's region, once its asset is read and the region known
            let rating =
                crate::world::landmarks::inventory_item(&world.inventory, row.id).and_then(|it| match world.landmarks.peek(it.asset_id) {
                    Resolved::Ready { global, .. } => world.map.sim_at_global(global.x, global.y).map(|(_, s)| s.access),
                    _ => None,
                });
            let opacity = if ui.is_rect_visible(egui::Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), 20.0)))
                && legacy.is_some_and(|env| {
                    env.state.cut
                        && crate::world::inventory::actions::ancestors(&world.inventory, row.id).any(|id| env.state.clipboard.contains(&id))
                }) {
                0.5
            } else {
                1.0
            };
            let r = list_row(
                ui,
                p,
                row.depth,
                row.folder,
                icon,
                rating,
                &row.name,
                self.selected == Some(sel),
                false,
                opacity,
            );
            if reveal == Some(row.id) && row.folder.is_some() && self.selected == Some(sel) {
                ui.scroll_to_rect(r.response.rect, Some(egui::Align::Center));
            }
            if row.folder.is_none() {
                drag::source(&r.response, || drag::PlaceDrag {
                    target: drag::Target::Landmark(row.id),
                    favorite: (self.tab == TAB_FAVORITES).then_some(row.id),
                    name: row.name.clone(),
                    thumbnail: None,
                });
            }
            if r.response.clicked() || r.response.secondary_clicked() {
                self.selected = Some(sel);
                if legacy.is_some() {
                    legacy_inventory::request_focus(ui.ctx());
                }
                if let Some(it) = crate::world::landmarks::inventory_item(&world.inventory, row.id) {
                    self.want_landmarks.insert(it.asset_id);
                }
            }
            if r.toggle
                && let Some(open) = row.folder
            {
                if open {
                    self.open_folders.remove(&row.id);
                } else {
                    self.open_folders.insert(row.id);
                }
            }
            match row.folder {
                Some(open) => {
                    if r.response.double_clicked() {
                        if open {
                            self.open_folders.remove(&row.id);
                        } else {
                            self.open_folders.insert(row.id);
                        }
                    }
                    super::menu::context_menu(&r.response, p, |ui| self.folder_menu(ui, p, world, by_date, actions, legacy));
                }
                None => {
                    // LLLandmarkBridgeAction::doIt: TeleportFromLandmark
                    if r.response.double_clicked()
                        && let Some(it) = crate::world::landmarks::inventory_item(&world.inventory, row.id)
                    {
                        self.confirm = Some(Confirm::Landmark {
                            asset: it.asset_id,
                            name: it.name.clone(),
                            from_search: false,
                        });
                    }
                    super::menu::context_menu(&r.response, p, |ui| {
                        self.landmark_menu(ui, p, world, by_date, actions, legacy);
                    });
                }
            }
        }
    }

    fn want_fetch(&mut self, inv: &Inventory, folder: Uuid, deep: bool, depth: usize) {
        let Some(f) = inv.folders.get(&folder) else {
            return;
        };
        if matches!(f.state, FetchState::Unknown | FetchState::Failed) {
            self.want_folders.insert(folder);
        }
        if depth < 32 {
            for c in &f.children {
                if deep || self.open_folders.contains(c) {
                    self.want_fetch(inv, *c, deep, depth + 1);
                }
            }
        }
    }

    fn all_folders(world: &World, root: Option<Uuid>) -> Vec<Uuid> {
        let mut out = Vec::new();
        let mut stack: Vec<Uuid> = root.into_iter().collect();
        while let Some(f) = stack.pop() {
            if let Some(folder) = world.inventory.folders.get(&f) {
                for c in &folder.children {
                    out.push(*c);
                    stack.push(*c);
                }
            }
        }
        out
    }

    fn current_root(&self, world: &World) -> Option<Uuid> {
        let kind = if self.tab == TAB_FAVORITES {
            FOLDER_FAVORITES
        } else {
            FOLDER_LANDMARKS
        };
        system_folder(&world.inventory, kind)
    }

    /// "Expand / Collapse all folders" and "Sort by date"
    /// (menu_places_gear_sorting.xml, the end of the gear menus).
    fn expand_collapse_sort(&mut self, ui: &mut egui::Ui, p: &Palette, world: &World, by_date: bool, actions: &mut Vec<PlacesAction>) {
        let folders = Self::all_folders(world, self.current_root(world));
        let any_closed = folders.iter().any(|f| !self.open_folders.contains(f));
        let any_open = folders.iter().any(|f| self.open_folders.contains(f));
        if super::menu::item_if(
            ui,
            p,
            "square-rounded-chevrons-down-filled",
            aurora_i18n::tr!("ui-places-expand-all-folders"),
            any_closed,
        ) {
            self.open_folders.extend(folders.iter().copied());
        }
        if super::menu::item_if(
            ui,
            p,
            "square-rounded-chevrons-up-filled",
            aurora_i18n::tr!("ui-places-collapse-all-folders"),
            any_open,
        ) {
            self.open_folders.clear();
        }
        // disabled for Favorites: they keep their own order (EXT-1758)
        if super::menu::check(
            ui,
            p,
            "calendar-filled",
            aurora_i18n::tr!("ui-places-sort-by-date"),
            by_date,
            self.tab == TAB_LANDMARKS,
        ) {
            actions.push(PlacesAction::SortByDate(!by_date));
        }
    }

    fn sorting_menu(&mut self, ui: &mut egui::Ui, p: &Palette, world: &World, by_date: bool, actions: &mut Vec<PlacesAction>) {
        self.expand_collapse_sort(ui, p, world, by_date, actions);
    }

    /// LLLandmarksPanel::onAddAction / isActionEnabled (llpanellandmarks.cpp):
    /// category_root ignores selection; category uses the selected folder or
    /// landmark's parent. Neither command is enabled outside Landmarks.
    fn legacy_folder_parent(&self, inv: &Inventory, at_root: bool) -> Option<Uuid> {
        if self.tab != TAB_LANDMARKS {
            return None;
        }
        let root = system_folder(inv, FOLDER_LANDMARKS)?;
        let parent = if at_root {
            root
        } else {
            self.inventory_target().and_then(|target| target.destination(inv)).unwrap_or(root)
        };
        Self::legacy_folder_destination(inv, parent).then_some(parent)
    }

    /// The Landmarks root is not drawn; a new child's row depth is its
    /// parent's distance from that root.
    fn legacy_folder_destination(inv: &Inventory, parent: Uuid) -> bool {
        Self::legacy_folder_within_depth(inv, parent, MAX_LANDMARK_ROW_DEPTH)
    }

    fn legacy_folder_within_depth(inv: &Inventory, id: Uuid, max_distance: usize) -> bool {
        use crate::world::inventory::actions;
        system_folder(inv, FOLDER_LANDMARKS)
            .is_some_and(|root| actions::ancestors(inv, id).take(max_distance + 1).any(|ancestor| ancestor == root))
            && actions::destination(inv, id)
    }

    fn legacy_add_folder_menu(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        inv: &Inventory,
        legacy: Option<&InventoryEnv>,
        at_root: bool,
        label: &str,
    ) {
        let parent = self.legacy_folder_parent(inv, at_root);
        let ready = legacy.is_some_and(|env| env.state.external_edit_ready());
        if super::menu::item_if(ui, p, "folder-filled", label, ready && parent.is_some())
            && let Some(parent) = parent
        {
            self.legacy_new_folder = Some((parent, String::new()));
        }
    }

    fn show_legacy_folder_dialog(
        &mut self,
        ctx: &egui::Context,
        p: &Palette,
        inv: &Inventory,
        legacy: Option<&InventoryEnv>,
        actions: &mut Vec<PlacesAction>,
    ) {
        let ready = legacy.is_some_and(|env| env.state.external_edit_ready());
        if let Some((_, name)) = self.legacy_new_folder.as_mut()
            && let Some(accepted) = aurora::name_dialog_with_acceptance(
                ctx,
                p,
                "places_legacy_new_folder",
                aurora_i18n::tr!("ui-places-new-folder-prompt"),
                name,
                ready,
            )
        {
            self.finish_legacy_folder(inv, accepted, ready, actions);
        }
    }

    fn finish_legacy_folder(&mut self, inv: &Inventory, accepted: bool, ready: bool, actions: &mut Vec<PlacesAction>) {
        use crate::world::inventory::actions as inventory_actions;
        if accepted && !ready {
            return;
        }
        // Keep the original destination even if selection changed. Do not
        // create elsewhere if the folder disappeared or moved out of Landmarks.
        if let Some((parent, name)) = self.legacy_new_folder.take()
            && accepted
        {
            if self.tab != TAB_LANDMARKS || !Self::legacy_folder_destination(inv, parent) {
                actions.push(PlacesAction::Notice(aurora_i18n::tr!("world-mod-destination-unavailable").into()));
                return;
            }
            // A typed name must not pass through generated_name's lossy
            // conversion, which is reserved for generated inventory labels.
            let change = inventory_actions::clean_name(&name)
                .and_then(|_| crate::text_validation::require(crate::text_validation::Policy::PrintableNoPipe, &name))
                .and_then(|()| inventory_actions::create_folder(parent, &name));
            match change {
                Ok(change) => {
                    self.open_folders.extend(inventory_actions::ancestors(inv, parent));
                    actions.push(PlacesAction::CreateLegacyFolder(change));
                }
                Err(reason) => {
                    self.legacy_new_folder = Some((parent, name));
                    actions.push(PlacesAction::Notice(reason));
                }
            }
        }
    }

    /// Show a validation or server error in Places, even with Inventory closed.
    pub(crate) fn legacy_folder_notice(&mut self, reason: String) {
        self.legacy_folder_notice = Some(reason);
    }

    fn show_legacy_folder_notice(&mut self, ui: &mut egui::Ui, p: &Palette) {
        if let Some(reason) = &self.legacy_folder_notice {
            let dismiss = ui.horizontal(|ui| {
                let dismiss = widgets::icon_button(ui, p, "x", aurora_i18n::tr!("common-close"), true);
                ui.add(egui::Label::new(RichText::new(reason).color(p.danger)).wrap());
                dismiss
            });
            if dismiss.inner {
                self.legacy_folder_notice = None;
            }
        }
    }

    pub(crate) fn expect_legacy_folder(&mut self, request: Uuid, requested: Uuid) {
        self.legacy_folder_pending = Some((request, requested));
        self.legacy_folder_notice = None;
    }

    /// True only for the mutation that Places owns, even if the window is
    /// closed or the user has switched tabs before the server answers.
    pub(crate) fn finish_legacy_folder_creation(
        &mut self,
        request: Uuid,
        inv: &Inventory,
        result: Result<&HashMap<Uuid, Uuid>, &str>,
    ) -> bool {
        let Some((pending, requested)) = self.legacy_folder_pending else {
            return false;
        };
        if pending != request {
            return false;
        }
        self.legacy_folder_pending = None;
        match result {
            Err(reason) => self.legacy_folder_notice(reason.to_owned()),
            Ok(created) => {
                if self.tab == TAB_LANDMARKS
                    && let Some(&id) = created.get(&requested)
                    // A successful child at the deepest row is still visible,
                    // even though it cannot receive another folder.
                    && Self::legacy_folder_within_depth(inv, id, MAX_LANDMARK_ROW_DEPTH + 1)
                    && let Some(folder) = inv.folders.get(&id)
                {
                    self.open_folders
                        .extend(crate::world::inventory::actions::ancestors(inv, folder.info.parent));
                    // Deliberate difference from Firestorm: an empty folder
                    // has no matching landmark under a filter, so clear it
                    // to show the folder just created.
                    self.filter.clear();
                    self.selected = Some(Sel::Folder(id));
                    self.legacy_folder_reveal = Some(id);
                }
            }
        }
        true
    }

    /// The ⚙ menu: menu_places_gear_landmark.xml when a landmark is
    /// selected, menu_places_gear_folder.xml otherwise.
    fn landmark_gear_menu(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        world: &World,
        by_date: bool,
        actions: &mut Vec<PlacesAction>,
        legacy: Option<&InventoryEnv>,
    ) {
        if self.selected_landmark(world).is_some() {
            self.landmark_menu(ui, p, world, by_date, actions, legacy);
        } else {
            self.folder_menu(ui, p, world, by_date, actions, legacy);
        }
    }

    /// menu_places_gear_landmark.xml.
    fn landmark_menu(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        world: &World,
        by_date: bool,
        actions: &mut Vec<PlacesAction>,
        legacy: Option<&InventoryEnv>,
    ) {
        let Some(it) = self.selected_landmark(world).cloned() else {
            return;
        };
        let resolved = match world.landmarks.peek(it.asset_id) {
            Resolved::Ready { global, .. } => Some(global),
            _ => None,
        };
        if super::menu::item(ui, p, "location-filled", aurora_i18n::tr!("common-teleport-3")) {
            self.confirm = Some(Confirm::Landmark {
                asset: it.asset_id,
                name: it.name.clone(),
                from_search: false,
            });
        }
        // LLLandmarksPanel::isActionEnabled ("show_on_map"): not under @showworldmap
        let mappable = resolved.is_some() && super::context::can_show_on_map(world);
        if super::menu::item_if(ui, p, "map", aurora_i18n::tr!("common-show-on-map"), mappable)
            && let Some(g) = resolved
        {
            actions.push(PlacesAction::ShowOnMap(g));
        }
        if super::menu::item_if(
            ui,
            p,
            "share",
            aurora_i18n::tr!("common-share"),
            self.inventory_enabled(&world.inventory, legacy, InventoryCommand::Share),
        ) {
            self.inventory_action(InventoryAction::Share, actions);
        }
        if super::menu::item(ui, p, "info-circle-filled", aurora_i18n::tr!("ui-places-more-information")) {
            actions.push(landmark_profile(&it));
        }
        // the row itself, not what a link points to: the link is what moves
        let in_favorites = match self.selected {
            Some(Sel::Item(row)) => system_folder(&world.inventory, FOLDER_FAVORITES)
                .is_some_and(|f| crate::world::inventory::actions::under(&world.inventory, row, f)),
            _ => false,
        };
        let (icon, label, command, action) = if in_favorites {
            (
                "map-pin-filled",
                aurora_i18n::tr!("ui-places-move-to-landmarks"),
                InventoryCommand::MoveToLandmarks,
                InventoryAction::MoveToLandmarks,
            )
        } else {
            (
                "star-filled",
                aurora_i18n::tr!("ui-places-move-to-favorites"),
                InventoryCommand::MoveToFavorites,
                InventoryAction::MoveToFavorites,
            )
        };
        if super::menu::item_if(ui, p, icon, label, self.inventory_enabled(&world.inventory, legacy, command)) {
            self.inventory_action(action, actions);
        }
        super::menu::separator(ui, p);
        // "add_landmark" on a landmark: no destination folder
        if super::menu::item(ui, p, "map-pin-filled", aurora_i18n::tr!("ui-places-create-landmark")) {
            actions.push(PlacesAction::CreateLandmark(None));
        }
        self.legacy_add_folder_menu(ui, p, &world.inventory, legacy, false, aurora_i18n::tr!("ui-places-create-folder"));
        super::menu::separator(ui, p);
        if super::menu::item_if(
            ui,
            p,
            "cut",
            aurora_i18n::tr!("common-cut"),
            self.inventory_enabled(&world.inventory, legacy, InventoryCommand::Cut),
        ) {
            self.inventory_action(InventoryAction::Cut, actions);
        }
        if super::menu::item_if(
            ui,
            p,
            "copy-filled",
            aurora_i18n::tr!("ui-places-copy-landmark"),
            self.inventory_enabled(&world.inventory, legacy, InventoryCommand::Copy),
        ) {
            self.inventory_action(InventoryAction::Copy, actions);
        }
        let slurl = resolved.and_then(|g| slurl_at(world, g, ""));
        if super::menu::item_if(ui, p, "link-filled", aurora_i18n::tr!("common-copy-slurl"), slurl.is_some())
            && let Some(s) = slurl
        {
            ui.ctx().copy_text(s);
        }
        if super::menu::item_if(
            ui,
            p,
            "clipboard-text-filled",
            aurora_i18n::tr!("common-paste"),
            self.inventory_enabled(&world.inventory, legacy, InventoryCommand::Paste),
        ) {
            self.inventory_action(InventoryAction::Paste(None), actions);
        }
        if super::menu::item_if(
            ui,
            p,
            "pencil-filled",
            aurora_i18n::tr!("common-rename"),
            self.inventory_enabled(&world.inventory, legacy, InventoryCommand::Rename),
        ) {
            self.begin_legacy_rename(&world.inventory);
        }
        if super::menu::item_if(
            ui,
            p,
            "trash-filled",
            aurora_i18n::tr!("common-delete"),
            self.inventory_enabled(&world.inventory, legacy, InventoryCommand::Delete),
        ) {
            self.inventory_action(InventoryAction::Delete, actions);
        }
        super::menu::separator(ui, p);
        self.expand_collapse_sort(ui, p, world, by_date, actions);
        super::menu::separator(ui, p);
        // LLLandmarksPanel::isActionEnabled ("create_pick")
        if place_details::create_pick_row(ui, p, world, true) {
            actions.push(PlacesAction::CreatePick {
                item: it.id,
                asset: it.asset_id,
            });
        }
    }

    /// menu_places_gear_folder.xml.
    fn folder_menu(
        &mut self,
        ui: &mut egui::Ui,
        p: &Palette,
        world: &World,
        by_date: bool,
        actions: &mut Vec<PlacesAction>,
        legacy: Option<&InventoryEnv>,
    ) {
        // "add_landmark": saved in the selected folder
        let folder = match self.selected {
            Some(Sel::Folder(f)) => Some(f),
            _ => None,
        };
        if super::menu::item_if(
            ui,
            p,
            "map-pin-filled",
            aurora_i18n::tr!("ui-places-add-landmark"),
            folder.is_some(),
        ) {
            actions.push(PlacesAction::CreateLandmark(folder));
        }
        self.legacy_add_folder_menu(ui, p, &world.inventory, legacy, false, aurora_i18n::tr!("ui-places-add-folder"));
        super::menu::separator(ui, p);
        if super::menu::item_if(
            ui,
            p,
            "cut",
            aurora_i18n::tr!("common-cut"),
            self.inventory_enabled(&world.inventory, legacy, InventoryCommand::Cut),
        ) {
            self.inventory_action(InventoryAction::Cut, actions);
        }
        if super::menu::item_if(
            ui,
            p,
            "copy-filled",
            aurora_i18n::tr!("common-copy-2"),
            self.inventory_enabled(&world.inventory, legacy, InventoryCommand::Copy),
        ) {
            self.inventory_action(InventoryAction::Copy, actions);
        }
        if super::menu::item_if(
            ui,
            p,
            "clipboard-text-filled",
            aurora_i18n::tr!("common-paste"),
            self.inventory_enabled(&world.inventory, legacy, InventoryCommand::Paste),
        ) {
            self.inventory_action(InventoryAction::Paste(None), actions);
        }
        if super::menu::item_if(
            ui,
            p,
            "pencil-filled",
            aurora_i18n::tr!("common-rename"),
            self.inventory_enabled(&world.inventory, legacy, InventoryCommand::Rename),
        ) {
            self.begin_legacy_rename(&world.inventory);
        }
        if super::menu::item_if(
            ui,
            p,
            "trash-filled",
            aurora_i18n::tr!("common-delete"),
            self.inventory_enabled(&world.inventory, legacy, InventoryCommand::Delete),
        ) {
            self.inventory_action(InventoryAction::Delete, actions);
        }
        super::menu::separator(ui, p);
        let folder = match self.selected {
            Some(Sel::Folder(f)) => Some(f),
            _ => None,
        };
        let open = folder.is_some_and(|f| self.open_folders.contains(&f));
        if super::menu::item_if(
            ui,
            p,
            "caret-down-filled",
            aurora_i18n::tr!("common-expand"),
            folder.is_some() && !open,
        ) && let Some(f) = folder
        {
            self.open_folders.insert(f);
        }
        if super::menu::item_if(ui, p, "caret-right-filled", aurora_i18n::tr!("common-collapse"), open)
            && let Some(f) = folder
        {
            self.open_folders.remove(&f);
        }
        self.expand_collapse_sort(ui, p, world, by_date, actions);
    }

    fn history_list(&mut self, ui: &mut egui::Ui, p: &Palette, world: &World, actions: &mut Vec<PlacesAction>) {
        let items = &world.tp_storage.items;
        let filter = self.filter.trim().to_owned();
        let now = now_secs();
        let sections = history_sections(items, &filter, now, history_offset(self.history_zone, now));
        if sections.is_empty() {
            // no_teleports_msg / no_matched_teleports_msg (the search is not
            // ported yet)
            let text = if filter.is_empty() {
                aurora_i18n::tr!("ui-places-teleport-history-is-empty-try-search")
            } else {
                aurora_i18n::tr!("ui-places-did-not-find-what-you-were-looking-for-try")
            };
            ui.add(egui::Label::new(RichText::new(text).size(12.0).color(p.muted)).wrap());
            return;
        }
        let popup_open = egui::Popup::is_any_open(ui.ctx());
        for (section, indices) in sections {
            // every section opens while filtering
            let open = !filter.is_empty() || !self.collapsed.contains(&section);
            if section_header(ui, p, tphistory::history_sections()[section], open).clicked() && filter.is_empty() {
                if open {
                    self.collapsed.insert(section);
                } else {
                    self.collapsed.remove(&section);
                }
            }
            if !open {
                continue;
            }
            for i in indices {
                let it = &items[i];
                // the region where the entry led, by its position, else by
                // the name at the end of its title (asked once if unknown)
                let rating = world
                    .map
                    .sim_at_global(it.global.x, it.global.y)
                    .map(|(_, s)| s.access)
                    .or_else(|| {
                        let region = it.title.rsplit(", ").next().unwrap_or_default();
                        widgets::region_rating(ui.ctx(), &world.map.ratings, region)
                    });
                let r = list_row(
                    ui,
                    p,
                    0,
                    None,
                    "map-pin-filled",
                    rating,
                    &it.title,
                    self.selected == Some(Sel::History(i)),
                    true,
                    1.0,
                );
                drag::source(&r.response, || drag::PlaceDrag {
                    target: drag::Target::History(it.global),
                    favorite: None,
                    name: it.title.clone(),
                    thumbnail: None,
                });
                if r.response.clicked() || r.response.secondary_clicked() {
                    self.selected = Some(Sel::History(i));
                }
                // the "i" button of LLTeleportHistoryFlatItem
                if r.info {
                    actions.push(history_profile(it));
                }
                if r.response.double_clicked() {
                    self.confirm = Some(Confirm::History {
                        global: it.global,
                        title: it.title.clone(),
                    });
                }
                if ui.is_rect_visible(r.response.rect) || (popup_open && r.response.context_menu_opened()) {
                    super::menu::context_menu(&r.response, p, |ui| self.history_item_menu(ui, p, world, actions));
                }
            }
        }
    }

    fn selected_history<'w>(&self, world: &'w World) -> Option<(usize, &'w HistoryItem)> {
        match self.selected {
            Some(Sel::History(i)) => world.tp_storage.items.get(i).map(|it| (i, it)),
            _ => None,
        }
    }

    /// menu_teleport_history_item.xml.
    fn history_item_menu(&mut self, ui: &mut egui::Ui, p: &Palette, world: &World, actions: &mut Vec<PlacesAction>) {
        let sel = self.selected_history(world).map(|(i, it)| (i, it.clone()));
        let some = sel.is_some();
        if super::menu::item_if(ui, p, "location-filled", aurora_i18n::tr!("common-teleport-3"), some)
            && let Some((_, it)) = &sel
        {
            self.confirm = Some(Confirm::History {
                global: it.global,
                title: it.title.clone(),
            });
        }
        if super::menu::item_if(ui, p, "info-circle-filled", aurora_i18n::tr!("ui-places-more-information"), some)
            && let Some((_, it)) = &sel
        {
            actions.push(history_profile(it));
        }
        // LLTeleportHistoryPanel::isActionEnabled ("show_on_map"): not under @showworldmap
        let mappable = some && super::context::can_show_on_map(world);
        if super::menu::item_if(ui, p, "map", aurora_i18n::tr!("common-show-on-map"), mappable)
            && let Some((_, it)) = &sel
        {
            actions.push(PlacesAction::ShowOnMap(it.global));
        }
        let slurl = sel.as_ref().and_then(|(_, it)| slurl_at(world, it.global, &it.title));
        if super::menu::item_if(ui, p, "link-filled", aurora_i18n::tr!("common-copy-slurl"), slurl.is_some())
            && let Some(s) = slurl
        {
            ui.ctx().copy_text(s);
        }
        if super::menu::item_if(ui, p, "trash-filled", aurora_i18n::tr!("ui-places-remove-from-history"), some)
            && let Some((i, _)) = sel
        {
            actions.push(PlacesAction::RemoveHistory(i));
            self.selected = None;
        }
    }

    /// menu_teleport_history_gear.xml.
    fn history_gear_menu(&mut self, ui: &mut egui::Ui, p: &Palette, world: &World, actions: &mut Vec<PlacesAction>) {
        let now = now_secs();
        let present: Vec<usize> = history_sections(&world.tp_storage.items, "", now, history_offset(self.history_zone, now))
            .into_iter()
            .map(|(s, _)| s)
            .collect();
        let any_closed = present.iter().any(|s| self.collapsed.contains(s));
        let any_open = present.iter().any(|s| !self.collapsed.contains(s));
        if super::menu::item_if(
            ui,
            p,
            "square-rounded-chevrons-down-filled",
            aurora_i18n::tr!("ui-places-expand-all-folders"),
            any_closed,
        ) {
            self.collapsed.clear();
        }
        if super::menu::item_if(
            ui,
            p,
            "square-rounded-chevrons-up-filled",
            aurora_i18n::tr!("ui-places-collapse-all-folders"),
            any_open,
        ) {
            self.collapsed.extend(0..tphistory::history_sections().len());
            self.selected = None;
        }
        history_zone_menu(ui, p, self.history_zone, actions);
        // FIRE-31025
        if super::menu::item_if(
            ui,
            p,
            "trash-filled",
            aurora_i18n::tr!("ui-places-clear-teleport-history"),
            !world.tp_storage.items.is_empty(),
        ) {
            self.confirm = Some(Confirm::Clear);
        }
    }

    /// Teleport / Map / Profile (FIRE-31033), for the selection.
    fn list_buttons(&mut self, ui: &mut egui::Ui, p: &Palette, world: &World, actions: &mut Vec<PlacesAction>) {
        let landmark = self.selected_landmark(world).cloned();
        let history = self.selected_history(world).map(|(_, it)| it.clone());
        let map_target = match (&landmark, &history) {
            (Some(it), _) => match world.landmarks.peek(it.asset_id) {
                Resolved::Ready { global, .. } => Some(global),
                _ => None,
            },
            (_, Some(h)) => Some(h.global),
            _ => None,
        };
        let any = landmark.is_some() || history.is_some();
        // the widest of the three buttons on one line, to size the window
        let mut widest = 0.0f32;
        let mut natural = |r: egui::Response| {
            widest = widest.max(r.intrinsic_size().map_or(r.rect.width(), |s| s.x));
            r.clicked()
        };
        let gap = 3.0;
        // top-aligned: a label taller than the bar (a large text) grows its
        // button, and a centred row would step each next button lower
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let w = ((ui.available_width() - 2.0 * gap) / 3.0).max(60.0);
            if natural(place_details::button(
                ui,
                p,
                aurora_i18n::tr!("common-teleport"),
                aurora_i18n::tr!("ui-places-teleport-to-a-location-of-your-choice"),
                any,
                w,
            )) {
                self.confirm = match (&landmark, &history) {
                    (Some(it), _) => Some(Confirm::Landmark {
                        asset: it.asset_id,
                        name: it.name.clone(),
                        from_search: false,
                    }),
                    (_, Some(h)) => Some(Confirm::History {
                        global: h.global,
                        title: h.title.clone(),
                    }),
                    _ => None,
                };
            }
            if natural(place_details::button(
                ui,
                p,
                aurora_i18n::tr!("common-map"),
                aurora_i18n::tr!("ui-places-show-the-corresponding-location-on-the-map"),
                // LLTeleportHistoryPanel::updateVerbs: not under @showworldmap
                map_target.is_some() && super::context::can_show_on_map(world),
                w,
            )) && let Some(g) = map_target
            {
                actions.push(PlacesAction::ShowOnMap(g));
            }
            if natural(place_details::button(
                ui,
                p,
                aurora_i18n::tr!("common-profile"),
                aurora_i18n::tr!("ui-places-show-place-profile"),
                any,
                w,
            )) {
                match (&landmark, &history) {
                    (Some(it), _) => actions.push(landmark_profile(it)),
                    (_, Some(h)) => actions.push(history_profile(h)),
                    _ => {}
                }
            }
        });
        self.legacy_bar_width = 3.0 * widest + 2.0 * gap;
    }

    // -------------------------------------------------------------- profile

    /// `aurora`: drawn in Aurora's look (a profile opened from outside its
    /// lists), which gives the bottom bar Aurora's buttons.
    fn profile_view(
        &mut self,
        ui: &mut egui::Ui,
        c: &mut Ctx,
        place: &crate::world::place_details::Place,
        aurora: bool,
        inventory: Option<&InventoryEnv>,
        actions: &mut Vec<PlacesAction>,
    ) {
        let p = c.p;
        let world = c.world;
        // header_container: back arrow and title
        ui.horizontal(|ui| {
            if widgets::icon_button(ui, p, "caret-left-filled", aurora_i18n::tr!("common-back"), true) {
                actions.push(PlacesAction::CloseProfile);
            }
            ui.label(RichText::new(place_details::header_title(place)).size(16.0).strong().color(p.ink));
        });
        ui.add_space(4.0);
        // the profile takes what the buttons leave above them: a fixed share
        // for the buttons cut them off when the theme's spacing differed
        // from it
        let (mut body, foot) = widgets::above_footer(ui);
        crate::ui::scroll_area::ScrollArea::vertical()
            .id_salt(("places-profile", place.serial))
            .auto_shrink([false, false])
            .show(&mut body, |ui| place_details::profile_body(ui, c, place));
        // updateVerbs with a profile shown: Teleport, Map and the
        // overflow menu (Profile hidden)
        foot.show(ui, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ButtonLook::gap(aurora);
                // the Legacy style's two halves, beside the menu button
                let look = ButtonLook::of(aurora, ((ui.available_width() - 30.0) / 2.0).max(60.0));
                if place_details::teleport_button(
                    ui,
                    p,
                    look,
                    aurora_i18n::tr!("common-teleport"),
                    aurora_i18n::tr!("ui-places-teleport-to-a-location-of-your-choice"),
                    place.global.is_some() && place_details::teleport_allowed(place, world),
                ) && let Some(a) = place_details::teleport_action(place, world)
                {
                    match a {
                        place_details::PlaceAction::TeleportLandmark { asset, name } => {
                            self.confirm = Some(Confirm::Landmark {
                                asset,
                                name,
                                from_search: false,
                            });
                        }
                        place_details::PlaceAction::Teleport(g) => actions.push(PlacesAction::Teleport(g)),
                        _ => {}
                    }
                }
                if place_details::map_button(
                    ui,
                    p,
                    look,
                    aurora_i18n::tr!("common-map"),
                    aurora_i18n::tr!("ui-places-show-the-corresponding-location-on-the-map"),
                    // LLPanelPlaces::updateVerbs: not under @showworldmap
                    place.global.is_some() && super::context::can_show_on_map(world),
                ) && let Some(g) = place.global
                {
                    actions.push(PlacesAction::ShowOnMap(g));
                }
                widgets::icon_menu(ui, p, "caret-up-filled", aurora_i18n::tr!("ui-places-show-more-options"), |ui| {
                    if let Some(request) = place_details::overflow_menu(ui, p, world, place, inventory) {
                        let close = request.is_delete();
                        actions.push(PlacesAction::Inventory(request));
                        if close {
                            actions.push(PlacesAction::CloseProfile);
                        }
                    }
                });
            });
        });
    }
}

fn landmark_profile(it: &aurora_net::inventory::InvItem) -> PlacesAction {
    PlacesAction::OpenProfile(Source::Landmark {
        item: it.id,
        asset: it.asset_id,
    })
}

fn history_profile(it: &HistoryItem) -> PlacesAction {
    PlacesAction::OpenProfile(Source::History {
        title: it.title.clone(),
        global: it.global,
    })
}

/// What happened on a list line.
struct RowResponse {
    response: egui::Response,
    /// The folder's caret was clicked.
    toggle: bool,
    /// The "i" button was clicked.
    info: bool,
}

/// One line of a list: indentation, caret for a folder, icon, the rating
/// badge of the place's region when known, name; the history lines show an
/// "i" button while hovered.
#[allow(clippy::too_many_arguments)]
fn list_row(
    ui: &mut egui::Ui,
    p: &Palette,
    depth: usize,
    folder: Option<bool>,
    icon: &str,
    rating: Option<u8>,
    name: &str,
    selected: bool,
    info_button: bool,
    opacity: f32,
) -> RowResponse {
    let w = ui.available_width();
    let sense = if folder.is_none() {
        Sense::click_and_drag()
    } else {
        Sense::click()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(w, 20.0), sense);
    widgets::reveal_search_selection(ui, &response, selected);
    // large Teleport History (#2955): skip paint and text layout off screen
    if !ui.is_rect_visible(rect) {
        return RowResponse {
            response,
            toggle: false,
            info: false,
        };
    }
    let mut painter = ui.painter().clone();
    painter.set_opacity(opacity);
    if selected {
        painter.rect_filled(rect, ui.visuals().window_corner_radius, p.violet.gamma_multiply(0.28));
    } else if response.hovered() {
        painter.rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
    }
    let mut x = rect.left() + 4.0 + depth as f32 * 14.0;
    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    let mut toggle = false;
    if let Some(open) = folder {
        let caret = egui::Rect::from_center_size(egui::pos2(x + 6.0, rect.center().y), Vec2::splat(12.0));
        if let Some(t) = super::icons::global(if open { "caret-down-filled" } else { "caret-right-filled" }) {
            painter.image(t.id(), caret, uv, p.muted);
        }
        toggle = response.clicked() && response.interact_pointer_pos().is_some_and(|pos| caret.expand(3.0).contains(pos));
        x += 14.0;
    }
    if let Some(t) = super::icons::global(icon) {
        let tint = if folder.is_some() { p.violet_light } else { p.ink };
        painter.image(
            t.id(),
            egui::Rect::from_center_size(egui::pos2(x + 8.0, rect.center().y), Vec2::splat(15.0)),
            uv,
            tint,
        );
    }
    x += 21.0;
    if let Some(access) = rating {
        let side = 13.0;
        let badge = egui::Rect::from_min_size(egui::pos2(x, rect.center().y - side * 0.5), Vec2::splat(side));
        if widgets::paint_maturity_badge(
            &painter,
            p,
            super::bars::maturity_name(access),
            badge,
            widgets::inner_radius(ui.visuals()),
        ) {
            x += side + 5.0;
        }
    }
    let mut right = rect.right() - 4.0;
    let mut info = false;
    if info_button && (response.hovered() || selected) {
        let r = egui::Rect::from_center_size(egui::pos2(right - 8.0, rect.center().y), Vec2::splat(16.0));
        let hovered = response.hover_pos().is_some_and(|pos| r.contains(pos));
        if let Some(t) = super::icons::global("info-circle-filled") {
            painter.image(t.id(), r, uv, if hovered { p.ink } else { p.muted });
        }
        info = response.clicked() && response.interact_pointer_pos().is_some_and(|pos| r.contains(pos));
        right -= 20.0;
    }
    let galley = painter.layout(name.to_owned(), egui::FontId::proportional(12.5), p.ink, f32::INFINITY);
    let clip = egui::Rect::from_min_max(egui::pos2(x, rect.top()), egui::pos2(right, rect.bottom()));
    painter
        .with_clip_rect(clip.intersect(ui.clip_rect()))
        .galley(egui::pos2(x, rect.center().y - galley.size().y * 0.5), galley, p.ink);
    let response = if ui.fonts_mut(|f| f.layout_no_wrap(name.to_owned(), egui::FontId::proportional(12.5), p.ink).size().x) > right - x {
        response.on_hover_text(name)
    } else {
        response
    };
    RowResponse { response, toggle, info }
}

/// An accordion tab header of the history.
fn section_header(ui: &mut egui::Ui, p: &Palette, title: &str, open: bool) -> egui::Response {
    let w = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(Vec2::new(w, 22.0), Sense::click());
    let fill = if response.hovered() { p.raised } else { p.field };
    ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, fill);
    let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    if let Some(t) = super::icons::global(if open { "caret-down-filled" } else { "caret-right-filled" }) {
        ui.painter().image(
            t.id(),
            egui::Rect::from_center_size(egui::pos2(rect.left() + 10.0, rect.center().y), Vec2::splat(12.0)),
            uv,
            p.muted,
        );
    }
    ui.painter().text(
        egui::pos2(rect.left() + 20.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(12.5),
        p.ink,
    );
    ui.add_space(1.0);
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use aurora_net::inventory::{FolderContents, InvFolder, InvItem};

    const DAY: f64 = 86_400.0;

    /// Runs the confirmation of `ui`, clicking in turn the texts of `clicks`,
    /// and gives the actions it asked for.
    fn answer_confirm(ui: &mut PlacesUi, confirm_teleports: bool, clicks: &[&str]) -> Vec<PlacesAction> {
        // The last text drawn: in English the title and the button of the
        // question are both "Teleport", and the button comes after.
        fn text_pos(shape: &egui::epaint::Shape, text: &str) -> Option<egui::Pos2> {
            match shape {
                egui::epaint::Shape::Text(t) if t.galley.text() == text => Some(t.pos + egui::vec2(4.0, 4.0)),
                egui::epaint::Shape::Vec(v) => v.iter().rev().find_map(|s| text_pos(s, text)),
                _ => None,
            }
        }
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let mut actions = Vec::new();
        let mut frame = |events: Vec<egui::Event>| {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0))),
                    events,
                    ..Default::default()
                },
                |root| ui.show_confirm(root.ctx(), &theme.palette(), confirm_teleports, &mut actions),
            );
            output.textures_delta.clear();
            output
        };
        for _ in 0..3 {
            frame(Vec::new());
        }
        for text in clicks {
            let output = frame(Vec::new());
            let pos = output
                .shapes
                .iter()
                .rev()
                .find_map(|s| text_pos(&s.shape, text))
                .unwrap_or_else(|| panic!("« {text} » in the confirmation"));
            for pressed in [true, false] {
                frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
        }
        actions
    }

    /// A profile opened from outside while the Legacy tabs are shown is
    /// theirs: switching to Aurora's look later does not open on it.
    #[test]
    fn a_restriction_takes_back_only_the_palettes_question() {
        let asset = Uuid::from_u128(5);
        let mut ui = PlacesUi::default();
        ui.confirm_search_landmark(asset, "Plage".into());
        ui.dont_ask = true;
        ui.withdraw_search_question(false);
        assert!(ui.confirm.is_some() && ui.dont_ask);
        ui.withdraw_search_question(true);
        assert!(ui.confirm.is_none() && !ui.dont_ask);
        ui.confirm_landmark(asset, "Plage".into());
        ui.withdraw_search_question(true);
        assert!(ui.confirm.is_some(), "other entries, as before");
    }

    #[test]
    fn the_legacy_tabs_clear_an_opened_profile() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let images = std::collections::HashMap::new();
        let mut emoji = crate::ui::emoji::Emoji::load();
        let (mut names, mut wanted_images, mut groups) = (HashSet::new(), HashSet::new(), HashSet::new());
        let mut places = PlacesUi::default();
        places.show_profile();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut c = Ctx {
                p: &p,
                world: &world,
                images: &images,
                emoji: &mut emoji,
                want_names: &mut names,
                wanted_images: &mut wanted_images,
                want_groups: &mut groups,
            };
            places.show(ui.ctx(), &mut c, &mut true, false, false, None, None);
        });
        output.textures_delta.clear();
        assert!(!places.aurora.opened);
    }

    #[test]
    fn legacy_folder_notice_is_cleared_when_switching_to_aurora() {
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        let images = HashMap::new();
        let mut emoji = crate::ui::emoji::Emoji::load();
        let (mut names, mut wanted_images, mut groups) = (HashSet::new(), HashSet::new(), HashSet::new());
        let mut places = PlacesUi::default();
        places.legacy_folder_notice("server refused".into());
        let env = aurora::Env {
            sort: model::PlacesSort::default(),
            favorites: &[],
            can_delete: &|_| true,
        };
        let mut frame = |places: &mut PlacesUi, aurora: Option<&aurora::Env>| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let mut c = Ctx {
                    p: &p,
                    world: &world,
                    images: &images,
                    emoji: &mut emoji,
                    want_names: &mut names,
                    wanted_images: &mut wanted_images,
                    want_groups: &mut groups,
                };
                places.show(ui.ctx(), &mut c, &mut true, false, false, aurora, None);
            });
            output.textures_delta.clear();
        };
        frame(&mut places, None);
        assert_eq!(places.legacy_folder_notice.as_deref(), Some("server refused"));
        frame(&mut places, Some(&env));
        assert!(places.legacy_folder_notice.is_none());
    }

    /// A world with a long teleport history (80 lines): the list must give
    /// way, not the buttons under it.
    fn long_history_world() -> World {
        let library = std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load());
        let mut world = World::new(library);
        for i in 0..80 {
            let global = glam::DVec3::new(256000.0 + f64::from(i), 256000.0, 25.0);
            world
                .tp_storage
                .add(&format!("Parcel {i}, Region"), global, 1.7e9 + f64::from(i), String::new());
        }
        world
    }

    /// One frame of "Places" in the Legacy Viewer's tabs.
    fn show_legacy(places: &mut PlacesUi, ctx: &egui::Context, p: &Palette, world: &World, emoji: &mut crate::ui::emoji::Emoji) {
        let images = std::collections::HashMap::new();
        let (mut names, mut wanted, mut groups) = (HashSet::new(), HashSet::new(), HashSet::new());
        let mut c = Ctx {
            p,
            world,
            images: &images,
            emoji,
            want_names: &mut names,
            wanted_images: &mut wanted,
            want_groups: &mut groups,
        };
        places.show(ctx, &mut c, &mut true, false, false, None, None);
    }

    /// #2641: in the Legacy Viewer's tabs, Teleport / Map / Profile stay
    /// whole at the bottom of the window (the list gives way): at its
    /// opening size, at its minimum, wide, and at more than one interface
    /// scale, with an empty list and a long teleport history. With the text
    /// 1.4 and 2 times larger, the window placed 260 points wide keeps the
    /// width the three buttons need: they ran past its right edge before.
    #[test]
    fn legacy_tabs_keep_their_bottom_buttons_whole() {
        // each text: its glyphs' bounds, its clip, the top of its line
        fn collect(shape: &egui::epaint::Shape, clip: egui::Rect, out: &mut Vec<(String, egui::Rect, egui::Rect, f32)>) {
            match shape {
                egui::epaint::Shape::Text(t) => out.push((t.galley.text().to_owned(), t.visual_bounding_rect(), clip, t.pos.y)),
                egui::epaint::Shape::Vec(v) => v.iter().for_each(|s| collect(s, clip, out)),
                _ => {}
            }
        }
        let world = long_history_world();
        let mut emoji = crate::ui::emoji::Emoji::load();
        let buttons = [
            aurora_i18n::tr!("common-teleport"),
            aurora_i18n::tr!("common-map"),
            aurora_i18n::tr!("common-profile"),
        ];
        let min = Vec2::new(260.0, 300.0);
        let narrow = Vec2::new(260.0, 588.0);
        // the tab shown: 0 Favorites (empty), 2 Teleport history (80 lines)
        for (size, zoom, tab, text) in [
            (None, 1.0, 0, 1.0),
            (Some(min), 1.0, 0, 1.0),
            (Some(min), 1.5, 0, 1.0),
            (Some(Vec2::new(700.0, 588.0)), 1.0, 0, 1.0),
            (None, 1.5, 0, 1.0),
            (None, 1.0, 2, 1.0),
            (Some(min), 1.0, 2, 1.0),
            (Some(min), 1.5, 2, 1.0),
            (Some(narrow), 1.0, 0, 2.0),
            (Some(narrow), 1.0, 2, 2.0),
            (Some(min), 1.0, 2, 2.0),
            (Some(min), 1.0, 2, 1.4),
            (None, 1.0, 2, 2.0),
        ] {
            let ctx = egui::Context::default();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, text);
            ctx.set_zoom_factor(zoom);
            // the icons as in the viewer (without them, the menus fall back
            // to wider text buttons)
            let _icons = crate::ui::icons::Icons::load(&ctx, None);
            let p = theme.palette();
            if let Some(size) = size {
                widgets::size_floater(&ctx, "places", size);
            }
            let mut places = PlacesUi { tab, ..Default::default() };
            let mut shapes = Vec::new();
            for _ in 0..4 {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0))),
                        ..Default::default()
                    },
                    |root| show_legacy(&mut places, root.ctx(), &p, &world, &mut emoji),
                );
                output.textures_delta.clear();
                shapes = output.shapes;
            }
            let mut drawn = Vec::new();
            for s in &shapes {
                collect(&s.shape, s.clip_rect, &mut drawn);
            }
            if tab == 2 {
                assert!(
                    drawn.iter().any(|(t, ..)| t.starts_with("Parcel ")),
                    "the teleport history is listed ({size:?}, zoom {zoom}, text {text})"
                );
            }
            for label in &buttons {
                let (_, rect, clip, _) = drawn
                    .iter()
                    .find(|(t, ..)| t == label)
                    .unwrap_or_else(|| panic!("« {label} » drawn ({size:?}, zoom {zoom}, tab {tab}, text {text})"));
                assert!(
                    clip.contains_rect(rect.expand(-0.5)),
                    "« {label} » cut off ({size:?}, zoom {zoom}, tab {tab}, text {text}): text {rect:?}, clip {clip:?}"
                );
            }
            let tops: Vec<f32> = buttons
                .iter()
                .filter_map(|label| drawn.iter().find(|(t, ..)| t == label).map(|(.., top)| *top))
                .collect();
            assert!(
                tops.iter().all(|top| (top - tops[0]).abs() < 0.5),
                "the three buttons' labels on one line ({size:?}, zoom {zoom}, tab {tab}, text {text}): tops {tops:?}"
            );
        }
    }

    /// The Legacy Viewer's tabs keep the window's size frame after frame,
    /// the buttons inside it, on the empty Favorites and on the long
    /// teleport history (`widgets::above_footer`): at the opening size, at
    /// the minimum height, and placed 260 points wide, where a larger text
    /// widens the window once to its buttons' width and no more.
    #[test]
    fn legacy_tabs_window_keeps_its_size() {
        let world = long_history_world();
        let mut emoji = crate::ui::emoji::Emoji::load();
        // the icons as in the viewer: without them, the header's menus fall
        // back to text buttons wider than the window
        let _icons = crate::ui::icons::Icons::load(&egui::Context::default(), None);
        for tab in [0, 2] {
            crate::ui::widgets::steady_tests::assert_window_steady(
                "places",
                &[Vec2::new(400.0, 588.0), Vec2::new(400.0, 300.0), Vec2::new(260.0, 588.0)],
                aurora_i18n::tr!("common-profile"),
                || PlacesUi { tab, ..Default::default() },
                |places, ctx, p| show_legacy(places, ctx, p, &world, &mut emoji),
            );
        }
    }

    #[test]
    fn teleport_confirmation_has_a_do_not_show_again_box() {
        let asset = Uuid::from_u128(7);
        let teleport = aurora_i18n::tr!("common-teleport-3");
        let dont_ask = aurora_i18n::tr!("ui-context-do-not-show-again");
        let pending = || {
            let mut ui = PlacesUi::default();
            ui.confirm_landmark(asset, "Plage".into());
            ui
        };

        // asked, box left alone: the teleport only
        let mut ui = pending();
        let actions = answer_confirm(&mut ui, true, &[teleport]);
        assert!(matches!(&actions[..], [PlacesAction::TeleportLandmark(a)] if *a == asset));
        assert!(ui.confirm.is_none());

        // box ticked, then "Teleport": the setting goes off first
        let mut ui = pending();
        let actions = answer_confirm(&mut ui, true, &[dont_ask, teleport]);
        assert!(matches!(
            &actions[..],
            [PlacesAction::StopConfirmingTeleports, PlacesAction::TeleportLandmark(a)] if *a == asset
        ));
        assert!(!ui.dont_ask, "the box starts empty for the next question");

        // box ticked, then "Cancel": nothing happens, the question stays on
        let mut ui = pending();
        let actions = answer_confirm(&mut ui, true, &[dont_ask, aurora_i18n::tr!("common-cancel")]);
        assert!(actions.is_empty());
        assert!(ui.confirm.is_none() && !ui.dont_ask);

        // A checkbox ticked without answering belongs to the session that ended.
        let mut ui = pending();
        assert!(answer_confirm(&mut ui, true, &[dont_ask]).is_empty());
        assert!(ui.dont_ask);
        ui.forget_question();
        assert!(ui.confirm.is_none());
        ui.confirm_landmark(asset, "Landmark".into());
        assert!(matches!(&answer_confirm(&mut ui, true, &[teleport])[..], [PlacesAction::TeleportLandmark(a)] if *a == asset));

        // turned off: no question, a history entry too
        let mut ui = pending();
        let actions = answer_confirm(&mut ui, false, &[]);
        assert!(matches!(&actions[..], [PlacesAction::TeleportLandmark(a)] if *a == asset));
        let mut ui = PlacesUi {
            confirm: Some(Confirm::History {
                global: DVec3::new(1.0, 2.0, 3.0),
                title: "Lagune".into(),
            }),
            ..Default::default()
        };
        let actions = answer_confirm(&mut ui, false, &[]);
        assert!(matches!(&actions[..], [PlacesAction::Teleport(g)] if *g == DVec3::new(1.0, 2.0, 3.0)));

        // clearing the history is always asked, and has no such box
        let mut ui = PlacesUi {
            confirm: Some(Confirm::Clear),
            ..Default::default()
        };
        assert!(answer_confirm(&mut ui, false, &[]).is_empty());
        assert!(ui.confirm.is_some());
        let actions = answer_confirm(&mut ui, false, &[aurora_i18n::tr!("common-ok")]);
        assert!(matches!(&actions[..], [PlacesAction::ClearHistory]));
    }

    fn folder(id: u128, parent: u128, name: &str, t: i32) -> InvFolder {
        InvFolder {
            id: Uuid::from_u128(id),
            parent: Uuid::from_u128(parent),
            name: name.into(),
            type_default: t,
            version: 1,
            favorite: false,
            favorite_known: false,
            thumbnail: Uuid::nil(),
            thumbnail_known: false,
        }
    }

    fn landmark(id: u128, parent: u128, name: &str, created: i64) -> InvItem {
        InvItem {
            id: Uuid::from_u128(id),
            parent: Uuid::from_u128(parent),
            name: name.into(),
            desc: String::new(),
            asset_type: 3,
            inv_type: 3,
            asset_id: Uuid::from_u128(id + 1000),
            flags: 0,
            favorite: false,
            favorite_known: false,
            creator: Uuid::nil(),
            created_at: created,
            owner: Uuid::nil(),
            group_mask: 0,
            everyone_mask: 0,
            next_owner_mask: 0,
            ..Default::default()
        }
    }

    fn inventory() -> Inventory {
        let mut inv = Inventory::default();
        let contents = |f: InvFolder, folders: Vec<InvFolder>, items: Vec<InvItem>| FolderContents {
            folder_id: f.id,
            owner_id: Uuid::nil(),
            version: 2,
            folders,
            items,
        };
        let root = folder(1, 0, aurora_i18n::tr!("common-my-inventory"), 8);
        let lms = folder(10, 1, aurora_i18n::tr!("common-landmarks"), 3);
        let shops = folder(20, 10, aurora_i18n::tr!("common-shopping"), -1);
        let empty = folder(21, 10, "Vide", -1);
        inv.apply(vec![contents(root, vec![lms.clone()], Vec::new())]);
        inv.apply(vec![contents(
            lms.clone(),
            vec![shops.clone(), empty.clone()],
            vec![
                landmark(100, 10, "Plage", 300),
                landmark(101, 10, "Arbre", 100),
                landmark(102, 10, "Musée", 200),
            ],
        )]);
        inv.apply(vec![contents(shops, Vec::new(), vec![landmark(200, 20, "Boutique du Loup", 50)])]);
        inv.apply(vec![contents(empty, Vec::new(), Vec::new())]);
        inv
    }

    #[test]
    fn legacy_add_folder_targets_the_root_folder_or_landmark_parent() {
        let mut inv = inventory();
        let id = Uuid::from_u128;
        let mut places = PlacesUi {
            tab: TAB_LANDMARKS,
            ..Default::default()
        };
        assert_eq!(places.legacy_folder_parent(&inv, true), Some(id(10)));
        assert_eq!(places.legacy_folder_parent(&inv, false), Some(id(10)));
        places.selected = Some(Sel::Folder(id(20)));
        assert_eq!(places.legacy_folder_parent(&inv, true), Some(id(10)));
        assert_eq!(places.legacy_folder_parent(&inv, false), Some(id(20)));
        places.selected = Some(Sel::Item(id(200)));
        assert_eq!(places.legacy_folder_parent(&inv, false), Some(id(20)));
        let mut link = landmark(300, 21, "Link", 400);
        link.asset_type = 24;
        link.asset_id = id(200);
        inv.items.insert(link.id, link);
        places.selected = Some(Sel::Item(id(300)));
        assert_eq!(places.legacy_folder_parent(&inv, false), Some(id(21)));
        for tab in [TAB_FAVORITES, TAB_HISTORY] {
            places.tab = tab;
            assert_eq!(places.legacy_folder_parent(&inv, true), None);
            assert_eq!(places.legacy_folder_parent(&inv, false), None);
        }
        places.tab = TAB_LANDMARKS;
        places.selected = Some(Sel::Folder(id(1)));
        assert_eq!(places.legacy_folder_parent(&inv, false), Some(id(10)));
        places.selected = Some(Sel::Folder(id(999)));
        assert_eq!(places.legacy_folder_parent(&inv, false), Some(id(10)));
        places.selected = Some(Sel::Item(id(200)));
        inv.items.get_mut(&id(200)).expect("landmark").parent = id(1);
        assert_eq!(places.legacy_folder_parent(&inv, false), Some(id(10)));
        places.selected = Some(Sel::Folder(id(20)));
        inv.folders.get_mut(&id(20)).expect("folder").library = true;
        assert_eq!(places.legacy_folder_parent(&inv, false), Some(id(10)));
        assert_eq!(places.legacy_folder_parent(&Inventory::default(), true), None);
    }

    #[test]
    fn legacy_add_folder_respects_the_landmarks_row_depth_limit() {
        let mut inv = inventory();
        let id = Uuid::from_u128;
        let mut parent = 10;
        // The root is not a row. Its 32nd descendant can receive a child
        // at row depth 32, but that child cannot receive another folder.
        for child in 1000..1032 {
            inv.created_folders(vec![folder(child, parent, "Nested", -1)]);
            parent = child;
        }
        let mut places = PlacesUi {
            tab: TAB_LANDMARKS,
            selected: Some(Sel::Folder(id(parent))),
            ..Default::default()
        };
        assert_eq!(places.legacy_folder_parent(&inv, false), Some(id(parent)));
        places.legacy_new_folder = Some((id(parent), "Deepest".into()));
        let mut actions = Vec::new();
        places.finish_legacy_folder(&inv, true, true, &mut actions);
        assert!(matches!(actions.as_slice(), [PlacesAction::CreateLegacyFolder(_)]));

        let deepest = id(1032);
        inv.created_folders(vec![folder(1032, parent, "Deepest", -1)]);
        places.expect_legacy_folder(id(900), id(901));
        assert!(places.finish_legacy_folder_creation(id(900), &inv, Ok(&HashMap::from([(id(901), deepest)]))));
        assert_eq!(places.selected, Some(Sel::Folder(deepest)));
        assert_eq!(places.legacy_folder_reveal, Some(deepest));
        assert!(
            landmark_rows(&inv, id(10), "", false, &places.open_folders, true)
                .iter()
                .any(|row| row.id == deepest && row.depth == MAX_LANDMARK_ROW_DEPTH)
        );
        assert_eq!(places.legacy_folder_parent(&inv, false), None);
        assert_eq!(places.legacy_folder_parent(&inv, true), Some(id(10)));

        // Recheck the depth even if the dialog already captured this parent.
        actions.clear();
        places.legacy_new_folder = Some((deepest, "Too deep".into()));
        places.finish_legacy_folder(&inv, true, true, &mut actions);
        assert!(
            matches!(actions.as_slice(), [PlacesAction::Notice(reason)] if reason == aurora_i18n::tr!("world-mod-destination-unavailable"))
        );
    }

    #[test]
    fn legacy_add_folder_confirmation_creates_once_in_the_captured_destination() {
        use aurora_net::inventory::operations::Operation;
        let inv = inventory();
        let id = Uuid::from_u128;
        let mut places = PlacesUi {
            tab: TAB_LANDMARKS,
            ..Default::default()
        };
        places.legacy_new_folder = Some((id(20), "  Test folder  ".into()));
        places.selected = Some(Sel::Folder(id(21)));
        let mut actions = Vec::new();
        places.finish_legacy_folder(&inv, true, false, &mut actions);
        assert!(actions.is_empty());
        assert_eq!(
            places.legacy_new_folder.as_ref().map(|(parent, name)| (*parent, name.as_str())),
            Some((id(20), "  Test folder  "))
        );
        places.finish_legacy_folder(&inv, true, true, &mut actions);
        places.finish_legacy_folder(&inv, true, true, &mut actions);
        let [PlacesAction::CreateLegacyFolder(change)] = actions.as_slice() else {
            panic!("one folder mutation");
        };
        let [
            Operation::Folder {
                id: created,
                parent,
                name,
                type_default,
            },
        ] = change.operations.as_slice()
        else {
            panic!("one folder creation");
        };
        assert_eq!(*parent, id(20));
        assert_eq!(name, "Test folder");
        assert_eq!(*type_default, -1);
        assert_eq!(change.refresh, vec![id(20), *created]);
        assert!(places.open_folders.contains(&id(20)));
        assert!(places.legacy_new_folder.is_none());
    }

    #[test]
    fn legacy_add_folder_cancel_invalid_or_stale_destination_does_not_create() {
        let mut inv = inventory();
        let id = Uuid::from_u128;
        let mut places = PlacesUi {
            tab: TAB_LANDMARKS,
            ..Default::default()
        };
        let mut actions = Vec::new();
        places.filter = "Plage".into();
        let unavailable = aurora_i18n::tr!("world-mod-destination-unavailable");
        for (parent, name, accepted) in [(20, "Cancelled", false), (999, "Missing", true)] {
            places.legacy_new_folder = Some((id(parent), name.into()));
            places.finish_legacy_folder(&inv, accepted, true, &mut actions);
            assert!(places.legacy_new_folder.is_none());
            if accepted {
                assert!(matches!(actions.as_slice(), [PlacesAction::Notice(reason)] if reason == unavailable));
            } else {
                assert!(actions.is_empty());
            }
            actions.clear();
        }
        for name in ["  ", "Bad|name", "Bad\u{0007}name"] {
            places.legacy_new_folder = Some((id(20), name.into()));
            places.finish_legacy_folder(&inv, true, true, &mut actions);
            let expected = crate::world::inventory::actions::clean_name(name).expect_err("invalid folder name");
            assert!(
                matches!(actions.as_slice(), [PlacesAction::Notice(reason)] if reason == &expected),
                "expected validation notice for {name:?}, got {} actions",
                actions.len()
            );
            assert_eq!(
                places.legacy_new_folder.as_ref().map(|(parent, name)| (*parent, name.as_str())),
                Some((id(20), name))
            );
            actions.clear();
        }
        for name in ["Café", "桜", "Trips😀"] {
            places.legacy_new_folder = Some((id(20), name.into()));
            places.finish_legacy_folder(&inv, true, true, &mut actions);
            let expected = crate::text_validation::reason(crate::text_validation::Policy::PrintableNoPipe);
            assert!(matches!(actions.as_slice(), [PlacesAction::Notice(reason)] if reason == expected));
            assert_eq!(
                places.legacy_new_folder.as_ref().map(|(parent, name)| (*parent, name.as_str())),
                Some((id(20), name))
            );
            actions.clear();
        }
        // The same dialog can be corrected without choosing a destination again.
        places.legacy_new_folder.as_mut().unwrap().1 = "Trips".into();
        places.finish_legacy_folder(&inv, true, true, &mut actions);
        assert!(matches!(actions.as_slice(), [PlacesAction::CreateLegacyFolder(_)]));
        assert!(places.legacy_new_folder.is_none());
        actions.clear();
        assert_eq!(places.filter, "Plage");
        places.legacy_new_folder = Some((id(20), "Moved".into()));
        inv.folders.get_mut(&id(20)).expect("folder").info.parent = id(1);
        places.finish_legacy_folder(&inv, true, true, &mut actions);
        assert!(matches!(actions.as_slice(), [PlacesAction::Notice(reason)] if reason == unavailable));
        assert!(places.legacy_new_folder.is_none());
        places.legacy_new_folder = Some((id(10), "Logged out".into()));
        places.forget_question();
        assert!(places.legacy_new_folder.is_none());
    }

    #[test]
    fn legacy_folder_dialog_waits_for_pending_inventory_changes() {
        use crate::ui::inventory::{Facts, InventoryPreferences, InventoryUi};

        let inv = inventory();
        let id = Uuid::from_u128;
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let prefs = InventoryPreferences::default();
        let facts = Facts::default();
        let mut state = InventoryUi::default();
        let mut places = PlacesUi {
            tab: TAB_LANDMARKS,
            legacy_new_folder: Some((id(20), "Pending folder".into())),
            ..Default::default()
        };

        let frame = |places: &mut PlacesUi, state: &InventoryUi, events: Vec<egui::Event>| {
            let mut actions = Vec::new();
            let env = InventoryEnv {
                state,
                prefs: &prefs,
                facts: &|| &facts,
            };
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(800.0, 600.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    places.show_legacy_folder_dialog(ui.ctx(), &p, &inv, Some(&env), &mut actions);
                },
            );
            output.textures_delta.clear();
            actions
        };

        let key = |key, pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::default(),
        };

        assert!(frame(&mut places, &state, vec![]).is_empty());
        assert!(frame(&mut places, &state, vec![]).is_empty());

        state.pending = Some(id(999));
        assert!(frame(&mut places, &state, vec![key(egui::Key::Enter, true)]).is_empty());
        assert!(frame(&mut places, &state, vec![key(egui::Key::Enter, false)]).is_empty());
        assert_eq!(
            places.legacy_new_folder.as_ref().map(|(parent, name)| (*parent, name.as_str())),
            Some((id(20), "Pending folder"))
        );

        state.pending = None;
        assert!(frame(&mut places, &state, vec![]).is_empty());
        let mut actions = frame(&mut places, &state, vec![key(egui::Key::Enter, true)]);
        actions.extend(frame(&mut places, &state, vec![]));
        assert!(matches!(actions.as_slice(), [PlacesAction::CreateLegacyFolder(_)]));
        assert!(places.legacy_new_folder.is_none());

        state.pending = Some(id(999));
        places.legacy_new_folder = Some((id(20), "Cancelled folder".into()));
        assert!(frame(&mut places, &state, vec![key(egui::Key::Enter, false)]).is_empty());
        assert!(frame(&mut places, &state, vec![]).is_empty());
        assert!(frame(&mut places, &state, vec![key(egui::Key::Escape, true)]).is_empty());
        assert!(places.legacy_new_folder.is_none());
    }

    #[test]
    fn legacy_created_folder_selection_uses_the_matching_server_reply() {
        let mut inv = inventory();
        let id = Uuid::from_u128;
        let mut places = PlacesUi {
            tab: TAB_LANDMARKS,
            selected: Some(Sel::Item(id(100))),
            ..Default::default()
        };

        places.filter = "Plage".into();
        places.expect_legacy_folder(id(900), id(901));
        let created = HashMap::from([(id(901), id(22))]);
        inv.created_folders(vec![folder(22, 20, "Trips", -1)]);
        assert!(!places.finish_legacy_folder_creation(id(999), &inv, Err("unrelated")));
        assert_eq!(places.selected, Some(Sel::Item(id(100))));
        assert_eq!(places.legacy_folder_pending, Some((id(900), id(901))));
        assert!(places.legacy_folder_reveal.is_none());
        assert!(places.legacy_folder_notice.is_none());
        assert_eq!(places.filter, "Plage");
        assert!(
            !landmark_rows(&inv, id(10), &places.filter, false, &places.open_folders, true)
                .iter()
                .any(|row| row.id == id(22))
        );

        assert!(places.finish_legacy_folder_creation(id(900), &inv, Ok(&created)));
        assert_eq!(places.selected, Some(Sel::Folder(id(22))));
        assert!(places.legacy_folder_pending.is_none());
        assert!(places.filter.is_empty());
        assert!(
            landmark_rows(&inv, id(10), &places.filter, false, &places.open_folders, true)
                .iter()
                .any(|row| row.id == id(22))
        );
        assert_eq!(places.legacy_folder_reveal.take(), Some(id(22)));
        assert!(places.open_folders.contains(&id(20)));

        places.filter = "Arbre".into();
        places.expect_legacy_folder(id(902), id(903));
        assert!(places.finish_legacy_folder_creation(id(902), &inv, Err("server refused")));
        assert_eq!(places.selected, Some(Sel::Folder(id(22))));
        assert_eq!(places.filter, "Arbre");
        assert_eq!(places.legacy_folder_notice.as_deref(), Some("server refused"));
        assert!(places.legacy_folder_reveal.is_none());
        assert!(places.legacy_folder_pending.is_none());
        assert!(!places.finish_legacy_folder_creation(id(902), &inv, Err("duplicate")));
        assert_eq!(places.legacy_folder_notice.as_deref(), Some("server refused"));

        places.expect_legacy_folder(id(904), id(905));
        assert!(places.legacy_folder_notice.is_none());
        assert!(places.finish_legacy_folder_creation(id(904), &inv, Ok(&HashMap::new())));
        assert_eq!(places.filter, "Arbre");
        assert!(places.legacy_folder_reveal.is_none());

        places.expect_legacy_folder(id(906), id(907));
        places.tab = TAB_FAVORITES;
        places.selected = None;
        assert!(places.finish_legacy_folder_creation(id(906), &inv, Ok(&HashMap::from([(id(907), id(20))]))));
        assert!(places.selected.is_none());
        assert_eq!(places.filter, "Arbre");
        assert!(places.legacy_folder_pending.is_none());

        places.expect_legacy_folder(id(908), id(909));
        places.legacy_folder_notice("previous error".into());
        places.legacy_folder_reveal = Some(id(20));
        places.forget_question();
        assert!(places.legacy_folder_reveal.is_none());
        assert!(places.legacy_folder_notice.is_none());
        assert!(!places.finish_legacy_folder_creation(id(908), &inv, Err("old session")));
        assert!(places.legacy_folder_pending.is_none());
    }

    fn legacy_inventory_fixture() -> Inventory {
        let mut inv = inventory();
        let id = Uuid::from_u128;
        inv.root = id(1);
        inv.add_folders(vec![folder(1, 0, "My Inventory", 8)], false);
        inv.folders.get_mut(&inv.root).expect("root").state = FetchState::Fetched;
        for (n, kind, name) in [(30, 23, "Favorites"), (40, 14, "Trash"), (50, -1, "Other")] {
            let info = folder(n, 1, name, kind);
            inv.folders.insert(
                info.id,
                crate::world::inventory::Folder {
                    info,
                    children: Vec::new(),
                    items: Vec::new(),
                    state: FetchState::Fetched,
                    library: false,
                },
            );
            inv.folders.get_mut(&id(1)).expect("root").children.push(id(n));
        }
        for (n, parent, name) in [(300, 20, "Link"), (400, 30, "Favorite"), (500, 50, "Outside"), (501, 50, "Object")] {
            let mut item = landmark(n, parent, name, 0);
            if n == 300 {
                item.asset_type = 24;
                item.asset_id = id(100);
            } else if n == 501 {
                item.asset_type = 6;
                item.inv_type = 6;
            }
            inv.items.insert(item.id, item);
            inv.folders.get_mut(&id(parent)).expect("parent").items.push(id(n));
        }
        // the agent's own items, as an inventory read from the grid gives them
        inv.owner = id(2);
        for n in [100, 101, 102, 200, 300, 400, 500, 501] {
            let item = inv.items.get_mut(&id(n)).expect("item");
            item.owner = id(2);
            item.owner_mask = crate::world::inventory::actions::COPY
                | crate::world::inventory::actions::MODIFY
                | crate::world::inventory::actions::TRANSFER;
        }
        inv.generation += 1;
        inv
    }

    #[test]
    fn legacy_inventory_targets_the_entry_not_its_link_original() {
        let mut inv = legacy_inventory_fixture();
        let id = Uuid::from_u128;
        let target = |tab, sel| InventoryTarget::new(tab, Some(sel)).unwrap();
        let link = target(TAB_LANDMARKS, Sel::Item(id(300)));
        assert_eq!(link.id(&inv), Some(id(300)));
        assert_eq!(link.destination(&inv), Some(id(20)));
        assert_eq!(target(TAB_LANDMARKS, Sel::Folder(id(21))).destination(&inv), Some(id(21)));
        assert_eq!(target(TAB_LANDMARKS, Sel::Item(id(100))).destination(&inv), Some(id(10)));
        assert_eq!(target(TAB_FAVORITES, Sel::Item(id(400))).destination(&inv), Some(id(30)));
        assert!(target(TAB_LANDMARKS, Sel::Folder(id(10))).id(&inv).is_none());
        assert!(target(TAB_FAVORITES, Sel::Folder(id(20))).id(&inv).is_none());
        assert!(target(TAB_HISTORY, Sel::Item(id(100))).id(&inv).is_none());
        assert!(InventoryTarget::new(TAB_LANDMARKS, None).is_none());
        inv.items.get_mut(&id(300)).unwrap().parent = id(40);
        assert!(link.id(&inv).is_none());
    }

    #[test]
    fn legacy_inventory_uses_the_shared_clipboard_and_consumes_a_cut_only_on_success() {
        use crate::ui::inventory::{Facts, InvAction, InventoryPreferences, InventoryUi};
        use aurora_net::inventory::operations::Operation;
        let inv = legacy_inventory_fixture();
        let id = Uuid::from_u128;
        let prefs = InventoryPreferences::default();
        let facts = Facts::default();
        let mut state = InventoryUi::default();
        let ctx = egui::Context::default();
        let run = |state: &mut InventoryUi, sel, action| {
            let mut actions = Vec::new();
            let mut action = Some(action);
            crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |_| {
                if let Some(action) = action.take() {
                    actions = legacy_inventory::execute(
                        &ctx,
                        &inv,
                        state,
                        &prefs,
                        &facts,
                        InventoryRequest {
                            target: InventoryTarget::new(TAB_LANDMARKS, Some(sel)).unwrap(),
                            action,
                        },
                    );
                }
            }));
            actions
        };
        assert!(run(&mut state, Sel::Item(id(100)), InventoryAction::Copy).is_empty());
        assert_eq!(state.clipboard, [id(100)]);
        assert!(!state.cut);
        let actions = run(&mut state, Sel::Folder(id(20)), InventoryAction::Paste(None));
        assert!(matches!(actions.as_slice(), [InvAction::Edit(change)]
            if change.copies.len() == 1 && change.copies[0].item == id(100) && change.copies[0].parent == id(20)));
        assert!(!state.consume_clipboard);
        assert!(run(&mut state, Sel::Item(id(300)), InventoryAction::Cut).is_empty());
        assert_eq!(state.clipboard, [id(300)]);
        assert!(state.cut);
        assert!(
            run(
                &mut state,
                Sel::Folder(id(21)),
                InventoryAction::Paste(Some("external text".into()))
            )
            .is_empty()
        );
        assert!(!state.consume_clipboard);
        let actions = run(&mut state, Sel::Folder(id(21)), InventoryAction::Paste(Some(id(300).to_string())));
        assert!(matches!(actions.as_slice(), [InvAction::Edit(change)] if change.move_only()
            && matches!(change.operations.as_slice(), [Operation::Patch { id: entry, body, .. }]
                if *entry == id(300) && body["parent_id"].as_uuid() == id(21))));
        assert!(state.consume_clipboard);
        assert_eq!(state.clipboard, [id(300)]);
        // A selection supplied by Inventory can be pasted into Places too.
        state.clipboard = vec![id(500)];
        state.cut = false;
        let actions = run(&mut state, Sel::Item(id(200)), InventoryAction::Paste(Some(id(500).to_string())));
        assert!(matches!(actions.as_slice(), [InvAction::Edit(change)]
            if change.copies.len() == 1 && change.copies[0].item == id(500) && change.copies[0].parent == id(20)));
    }

    #[test]
    fn legacy_inventory_permissions_and_favorites_paste_are_checked() {
        use crate::ui::inventory::{Facts, InventoryPreferences, InventoryUi};
        let mut inv = legacy_inventory_fixture();
        let id = Uuid::from_u128;
        let mut prefs = InventoryPreferences::default();
        prefs.protected.insert(id(20));
        let facts = Facts::default();
        let mut state = InventoryUi::default();
        let folder = InventoryTarget::new(TAB_LANDMARKS, Some(Sel::Folder(id(20)))).unwrap();
        let favorite = InventoryTarget::new(TAB_FAVORITES, Some(Sel::Item(id(400)))).unwrap();
        let enabled = |inv: &Inventory, state: &InventoryUi, target, command| {
            InventoryEnv {
                state,
                prefs: &prefs,
                facts: &|| &facts,
            }
            .enabled(inv, target, command)
        };
        assert!(!enabled(&inv, &state, folder, InventoryCommand::Cut));
        assert!(!enabled(&inv, &state, folder, InventoryCommand::Delete));
        assert!(enabled(&inv, &state, folder, InventoryCommand::Rename));
        assert!(enabled(&inv, &state, favorite, InventoryCommand::Delete));
        state.clipboard = vec![id(500), id(501)];
        assert!(!enabled(&inv, &state, favorite, InventoryCommand::Paste));
        state.clipboard = vec![id(501)];
        assert!(!enabled(&inv, &state, favorite, InventoryCommand::Paste));
        state.clipboard = vec![id(21)];
        assert!(!enabled(&inv, &state, favorite, InventoryCommand::Paste));
        state.clipboard = vec![id(500)];
        assert!(enabled(&inv, &state, favorite, InventoryCommand::Paste));
        inv.items.get_mut(&id(500)).unwrap().owner_mask = 0;
        assert!(!enabled(&inv, &state, favorite, InventoryCommand::Paste));
        state.pending = Some(id(999));
        assert!(!enabled(&inv, &state, favorite, InventoryCommand::Delete));
    }

    fn legacy_inventory_world() -> World {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        world.inventory = legacy_inventory_fixture();
        let fixture_owner = world.inventory.owner;
        world.inventory.owner = world.agent_id;
        for item in world.inventory.items.values_mut().filter(|item| item.owner == fixture_owner) {
            item.owner = world.agent_id;
        }
        world.active_gestures.clear();
        world
    }

    // Check the menu and the actual command, including commands like Cut
    // that change the clipboard rather than returning an inventory action.
    fn assert_legacy_inventory_permission(world: &World, sel: Sel, command: InventoryCommand, clipboard: Option<Uuid>, allowed: bool) {
        use crate::ui::inventory::{Facts, InvAction, InventoryPreferences, InventoryUi};
        let inv = &world.inventory;
        let target = InventoryTarget::new(TAB_LANDMARKS, Some(sel)).unwrap();
        let prefs = InventoryPreferences {
            confirm_delete: false,
            ..Default::default()
        };
        let mut state = InventoryUi::default();
        if let Some(id) = clipboard {
            state.clipboard = vec![id];
            state.cut = true;
        }
        let light = Facts::permissions_only(world, false);
        let full = Facts::from_world(world, false);
        for facts in [&light, &full] {
            let env = InventoryEnv {
                state: &state,
                prefs: &prefs,
                facts: &|| facts,
            };
            assert_eq!(env.enabled(inv, target, command), allowed, "{sel:?} {command:?}");
        }
        let ctx = egui::Context::default();
        let mut action = Some(match command {
            InventoryCommand::Cut => InventoryAction::Cut,
            InventoryCommand::Paste => InventoryAction::Paste(None),
            InventoryCommand::Delete => InventoryAction::Delete,
            _ => unreachable!("only Cut, Paste and Delete are checked here"),
        });
        let mut actions = Vec::new();
        crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |_| {
            if let Some(action) = action.take() {
                actions = legacy_inventory::execute(&ctx, inv, &mut state, &prefs, &full, InventoryRequest { target, action });
            }
        }));
        assert!(state.dialog.is_none());
        if !allowed {
            assert!(actions.is_empty(), "a disabled command must not mutate inventory");
            assert_eq!(state.clipboard, clipboard.into_iter().collect::<Vec<_>>());
            assert_eq!(state.cut, clipboard.is_some());
            assert!(!state.consume_clipboard);
        } else {
            match command {
                InventoryCommand::Cut => {
                    assert!(actions.is_empty());
                    assert_eq!(state.clipboard, [target.id(inv).unwrap()]);
                    assert!(state.cut);
                }
                InventoryCommand::Paste => {
                    assert!(matches!(actions.as_slice(), [InvAction::Edit(change)] if change.move_only()));
                    assert!(state.consume_clipboard);
                }
                InventoryCommand::Delete => {
                    assert!(matches!(actions.as_slice(), [InvAction::Delete(request)] if request.change.move_only()));
                }
                _ => unreachable!(),
            }
        }
    }

    #[test]
    fn legacy_inventory_world_permissions_keep_worn_objects_and_active_gestures() {
        use crate::ui::inventory::Facts;
        let mut world = legacy_inventory_world();
        let id = Uuid::from_u128;
        // Separate folders isolate the two reasons Delete must be disabled.
        let mut object = landmark(502, 20, "Worn object", 0);
        object.asset_type = 6;
        object.inv_type = 6;
        let mut gesture = landmark(503, 21, "Active gesture", 0);
        gesture.asset_type = 21;
        gesture.inv_type = 20;
        for item in [object, gesture] {
            let parent = item.parent;
            let item_id = item.id;
            world.inventory.items.insert(item_id, item);
            world.inventory.folders.get_mut(&parent).unwrap().items.push(item_id);
        }
        world.inventory.generation += 1;
        let worn_folder = Sel::Folder(id(20));
        let gesture_folder = Sel::Folder(id(21));
        assert_legacy_inventory_permission(&world, worn_folder, InventoryCommand::Delete, None, true);
        assert_legacy_inventory_permission(&world, gesture_folder, InventoryCommand::Delete, None, true);

        let attachment = crate::demo::outfit_attachment(&aurora_net::AttachRequest {
            item_id: id(502),
            owner_id: world.agent_id,
            point: 5,
            add: true,
            flags: 5,
            group_mask: 0,
            everyone_mask: 0,
            next_owner_mask: 0,
            name: "Worn object".into(),
            desc: String::new(),
        });
        world.objects.upsert(world.main_region.unwrap(), attachment);
        world.active_gestures.insert(id(503));
        world.god_level = 200;
        let light = Facts::permissions_only(&world, true);
        let full = Facts::from_world(&world, true);
        assert_eq!(light.agent, world.agent_id);
        assert!(!light.agent.is_nil());
        assert!(light.god && full.god && light.appearance_busy && full.appearance_busy);
        assert_eq!(light.god_level, 200);
        assert_eq!(light.god_level, full.god_level);
        assert_eq!(light.agent, full.agent);
        assert!(light.worn.contains(&id(502)));
        assert!(light.active_gestures.contains(&id(503)));
        assert_eq!(light.worn, full.worn);
        assert_eq!(light.active_gestures, full.active_gestures);
        assert_eq!(full.worn, full.worn_labels.keys().copied().collect::<HashSet<_>>());
        assert!(light.worn_labels.is_empty() && light.worn_at.is_empty() && light.points.is_empty());
        assert_legacy_inventory_permission(&world, worn_folder, InventoryCommand::Delete, None, false);
        assert_legacy_inventory_permission(&world, gesture_folder, InventoryCommand::Delete, None, false);
        assert_legacy_inventory_permission(&world, Sel::Item(id(100)), InventoryCommand::Delete, None, true);
        world.active_gestures.remove(&id(503));
        assert_legacy_inventory_permission(&world, gesture_folder, InventoryCommand::Delete, None, true);
    }

    #[test]
    fn legacy_inventory_world_permissions_recheck_rlva_locked_cut_and_paste() {
        use crate::ui::inventory::Facts;
        let mut world = legacy_inventory_world();
        let id = Uuid::from_u128;
        // A real #RLV folder lock on a landmark supplied by Inventory.
        // The ordinary Landmarks tree is outside #RLV.
        world.inventory.folders.insert(
            id(60),
            crate::world::inventory::Folder {
                info: folder(60, 1, "#RLV", -1),
                children: vec![id(50)],
                items: Vec::new(),
                state: FetchState::Fetched,
                library: false,
            },
        );
        let root = world.inventory.folders.get_mut(&id(1)).unwrap();
        root.children.retain(|child| *child != id(50));
        root.children.push(id(60));
        world.inventory.folders.get_mut(&id(50)).unwrap().info.parent = id(60);
        world.inventory.generation += 1;
        let destination = Sel::Folder(id(21));
        let locked = id(500);
        assert_legacy_inventory_permission(&world, destination, InventoryCommand::Paste, Some(locked), true);
        world.rlva.configure(true);
        let restriction = |world: &mut World, message: &str| {
            assert!(world.rlva.receive(&aurora_net::ChatMessage {
                from_name: "RLVa fixture".into(),
                source_id: id(900),
                owner_id: world.agent_id,
                source_type: aurora_net::ChatSourceType::Object,
                chat_type: aurora_net::ChatType::OwnerSay,
                region: None,
                position: glam::Vec3::ZERO,
                message: message.into(),
            }));
        };
        restriction(&mut world, "@detachthis:Other=n");
        let light = Facts::permissions_only(&world, false);
        let full = Facts::from_world(&world, false);
        assert!(!light.rlva.removable(&world.inventory, locked));
        assert!(!full.rlva.removable(&world.inventory, locked));
        assert_legacy_inventory_permission(&world, destination, InventoryCommand::Paste, Some(locked), false);
        assert_legacy_inventory_permission(&world, Sel::Item(id(100)), InventoryCommand::Cut, None, true);
        assert_legacy_inventory_permission(&world, destination, InventoryCommand::Paste, Some(id(100)), true);

        // Exercise Cut's locked-target branch with a synthetic inventory
        // in which the shared root is also the typed Landmarks folder.
        // A normal grid's separate Landmarks root cannot be under #RLV.
        world.inventory.folders.get_mut(&id(10)).unwrap().info.type_default = -1;
        world.inventory.folders.get_mut(&id(60)).unwrap().info.type_default = FOLDER_LANDMARKS;
        world.inventory.generation += 1;
        let selected = Sel::Item(locked);
        assert_legacy_inventory_permission(&world, selected, InventoryCommand::Cut, None, false);
        assert_legacy_inventory_permission(&world, selected, InventoryCommand::Delete, None, false);
        restriction(&mut world, "@detachthis:Other=y");
        assert_legacy_inventory_permission(&world, selected, InventoryCommand::Cut, None, true);
        assert_legacy_inventory_permission(&world, selected, InventoryCommand::Delete, None, true);
    }

    /// The rows of the landmark menu and of a landmark's profile: allowed,
    /// then what running them gives (nothing when refused).
    fn run_landmark_command(
        inv: &Inventory,
        prefs: &crate::ui::inventory::InventoryPreferences,
        facts: &crate::ui::inventory::Facts,
        target: InventoryTarget,
        action: InventoryAction,
    ) -> (bool, Vec<crate::ui::inventory::InvAction>, crate::ui::inventory::InventoryUi) {
        let command = match action {
            InventoryAction::Share => InventoryCommand::Share,
            InventoryAction::MoveToLandmarks => InventoryCommand::MoveToLandmarks,
            InventoryAction::MoveToFavorites => InventoryCommand::MoveToFavorites,
            InventoryAction::AddFavorite => InventoryCommand::AddFavorite,
            InventoryAction::Delete => InventoryCommand::Delete,
            _ => unreachable!("not a command of these menus"),
        };
        let mut state = crate::ui::inventory::InventoryUi::default();
        let enabled = InventoryEnv {
            state: &state,
            prefs,
            facts: &|| facts,
        }
        .enabled(inv, target, command);
        let ctx = egui::Context::default();
        let actions = legacy_inventory::execute(&ctx, inv, &mut state, prefs, facts, InventoryRequest { target, action });
        if !enabled {
            assert!(actions.is_empty(), "{command:?} is off and must change nothing");
            assert!(state.share_items.is_empty());
        }
        (enabled, actions, state)
    }

    #[test]
    fn legacy_share_needs_a_transferable_landmark_and_someone_to_give_to() {
        use crate::ui::inventory::{Facts, InventoryPreferences};
        use crate::world::inventory::actions::{COPY, FULL, MODIFY, TRANSFER};
        let id = Uuid::from_u128;
        let prefs = InventoryPreferences::default();
        let share = |inv: &Inventory, facts: &Facts, n| {
            let target = InventoryTarget::landmark(id(n));
            let (enabled, actions, state) = run_landmark_command(inv, &prefs, facts, target, InventoryAction::Share);
            // nothing is given before the picker and its confirmation
            assert!(actions.is_empty());
            assert_eq!(state.share_items, if enabled { vec![id(n)] } else { Vec::new() });
            enabled
        };
        let facts = Facts::default();
        let mut inv = legacy_inventory_fixture();
        assert!(share(&inv, &facts, 100));
        // a link has nothing to give
        assert!(!share(&inv, &facts, 300));
        let masked = |inv: &mut Inventory, mask| inv.items.get_mut(&id(100)).unwrap().owner_mask = mask;
        for (mask, allowed) in [
            (FULL, true),
            (TRANSFER, true),
            (MODIFY | TRANSFER, true),
            (COPY | TRANSFER, true),
            (COPY | MODIFY, false),
            (0, false),
        ] {
            masked(&mut inv, mask);
            assert_eq!(share(&inv, &facts, 100), allowed, "{mask:x}");
        }
        masked(&mut inv, FULL);
        // the group's and someone else's: only what everyone may do
        inv.items.get_mut(&id(100)).unwrap().group_owned = true;
        assert!(!share(&inv, &facts, 100));
        inv.items.get_mut(&id(100)).unwrap().group_owned = false;
        inv.items.get_mut(&id(100)).unwrap().owner = id(77);
        assert!(!share(&inv, &facts, 100));
        inv.items.get_mut(&id(100)).unwrap().owner = inv.owner;
        // the Library's, the Trash's
        inv.folders.get_mut(&id(10)).unwrap().library = true;
        assert!(!share(&inv, &facts, 100));
        inv.folders.get_mut(&id(10)).unwrap().library = false;
        inv.items.get_mut(&id(100)).unwrap().parent = id(40);
        assert!(!share(&inv, &facts, 100));
        inv.items.get_mut(&id(100)).unwrap().parent = id(10);
        // RLVa @share, off, on, then with a resident excepted
        let mut world = legacy_inventory_world();
        let blocked = |world: &World| {
            let light = Facts::permissions_only(world, false);
            assert_eq!(light.share_blocked, Facts::from_world(world, false).share_blocked);
            assert_eq!(share(&world.inventory, &light, 100), !light.share_blocked);
            light.share_blocked
        };
        let restriction = |world: &mut World, message: &str| {
            assert!(world.rlva.receive(&aurora_net::ChatMessage {
                from_name: "RLVa fixture".into(),
                source_id: id(900),
                owner_id: world.agent_id,
                source_type: aurora_net::ChatSourceType::Object,
                chat_type: aurora_net::ChatType::OwnerSay,
                region: None,
                position: glam::Vec3::ZERO,
                message: message.into(),
            }));
        };
        world.rlva.configure(true);
        assert!(!blocked(&world));
        restriction(&mut world, "@share=n");
        assert!(blocked(&world));
        restriction(&mut world, &format!("@share:{}=add", id(77)));
        assert!(!blocked(&world));
        restriction(&mut world, &format!("@share:{}=rem", id(77)));
        assert!(blocked(&world));
        restriction(&mut world, "@share=y");
        assert!(!blocked(&world));
    }

    #[test]
    fn legacy_landmarks_move_between_favorites_and_landmarks() {
        use crate::ui::inventory::{Facts, InvAction, InventoryPreferences};
        use aurora_net::inventory::operations::Operation;
        let id = Uuid::from_u128;
        let mut inv = legacy_inventory_fixture();
        let facts = Facts::default();
        let mut prefs = InventoryPreferences::default();
        let row = |tab, n| InventoryTarget::new(tab, Some(Sel::Item(id(n)))).unwrap();
        let moved = |inv: &Inventory, prefs: &InventoryPreferences, target, action, to: u128| {
            let (enabled, actions, _) = run_landmark_command(inv, prefs, &facts, target, action);
            if enabled {
                let entry = target.id(inv).unwrap();
                assert!(matches!(actions.as_slice(), [InvAction::Edit(change)] if change.move_only()
                    && matches!(change.operations.as_slice(), [Operation::Patch { id: moved, body, .. }]
                        if *moved == entry && body["parent_id"].as_uuid() == id(to))));
            }
            enabled
        };
        let to_favorites = |inv: &Inventory, prefs: &InventoryPreferences, n| {
            moved(inv, prefs, row(TAB_LANDMARKS, n), InventoryAction::MoveToFavorites, 30)
        };
        assert!(to_favorites(&inv, &prefs, 100));
        // the link itself moves, not its original
        assert!(to_favorites(&inv, &prefs, 300));
        assert!(moved(&inv, &prefs, row(TAB_FAVORITES, 400), InventoryAction::MoveToLandmarks, 10));
        // already there
        assert!(!moved(&inv, &prefs, row(TAB_LANDMARKS, 100), InventoryAction::MoveToLandmarks, 10));
        // no right is asked of a move, a no-copy landmark included
        inv.items.get_mut(&id(100)).unwrap().owner_mask = 0;
        assert!(to_favorites(&inv, &prefs, 100));
        // a locked entry stays, a locked folder only holds itself
        prefs.protected.insert(id(20));
        assert!(to_favorites(&inv, &prefs, 200));
        prefs.protected.insert(id(200));
        assert!(!to_favorites(&inv, &prefs, 200));
        // the Library's landmarks stay in the Library
        inv.folders.get_mut(&id(10)).unwrap().library = true;
        assert!(!to_favorites(&inv, &prefs, 100));
        inv.folders.get_mut(&id(10)).unwrap().library = false;
        // no Favorites folder yet
        inv.folders.remove(&id(30));
        assert!(!to_favorites(&inv, &prefs, 100));
    }

    #[test]
    fn a_landmark_profile_deletes_and_adds_to_favorites() {
        use crate::ui::inventory::{Facts, InvAction, InventoryPreferences};
        use crate::world::inventory::actions::{COPY, FULL, TRANSFER};
        let id = Uuid::from_u128;
        let mut inv = legacy_inventory_fixture();
        let facts = Facts::default();
        let prefs = InventoryPreferences {
            confirm_delete: false,
            ..Default::default()
        };
        let run = |inv: &Inventory, n, action| run_landmark_command(inv, &prefs, &facts, InventoryTarget::landmark(id(n)), action);
        // anywhere in the inventory, to the Trash
        for n in [100, 400, 500] {
            let (enabled, actions, _) = run(&inv, n, InventoryAction::Delete);
            assert!(enabled);
            assert!(matches!(actions.as_slice(), [InvAction::Delete(request)] if request.change.move_only()));
        }
        let favorite = |inv: &Inventory, n| {
            let (enabled, actions, _) = run(inv, n, InventoryAction::AddFavorite);
            if enabled {
                assert!(matches!(actions.as_slice(), [InvAction::Edit(change)]
                    if change.operations.is_empty() && change.copies.len() == 1
                        && change.copies[0].item == id(n) && change.copies[0].parent == id(30)
                        && change.copies[0].owner == inv.items[&id(n)].owner));
            }
            enabled
        };
        assert!(favorite(&inv, 100));
        assert!(favorite(&inv, 500));
        // nothing before Favorites is read: it may hold the landmark already
        inv.folders.get_mut(&id(30)).unwrap().state = FetchState::Unknown;
        assert!(!favorite(&inv, 500));
        inv.folders.get_mut(&id(30)).unwrap().state = FetchState::Fetched;
        // not a second time: the favourite itself, or another copy of it
        assert!(!favorite(&inv, 400));
        inv.items.get_mut(&id(500)).unwrap().asset_id = inv.items[&id(400)].asset_id;
        assert!(!favorite(&inv, 500));
        // a copy needs the right to copy, and nothing else
        for (mask, allowed) in [(COPY, true), (TRANSFER, false), (0, false), (FULL, true)] {
            inv.items.get_mut(&id(100)).unwrap().owner_mask = mask;
            assert_eq!(favorite(&inv, 100), allowed, "{mask:x}");
        }
        inv.items.get_mut(&id(100)).unwrap().group_owned = true;
        assert!(!favorite(&inv, 100));
        inv.items.get_mut(&id(100)).unwrap().group_owned = false;
        // the Library's can be copied, never deleted, moved or shared
        inv.folders.get_mut(&id(10)).unwrap().library = true;
        inv.lib_owner = id(77);
        let library = inv.items.get_mut(&id(100)).unwrap();
        library.owner = id(77);
        library.owner_mask = 0;
        library.everyone_mask = COPY;
        assert!(favorite(&inv, 100));
        assert!(!run(&inv, 100, InventoryAction::Delete).0);
        assert!(!run(&inv, 100, InventoryAction::MoveToFavorites).0);
        inv.folders.get_mut(&id(10)).unwrap().library = false;
        // nothing comes back out of the Trash this way
        let trashed = inv.items.get_mut(&id(100)).unwrap();
        trashed.owner = id(2);
        trashed.owner_mask = FULL;
        trashed.parent = id(40);
        assert!(!favorite(&inv, 100));
        assert!(!run(&inv, 100, InventoryAction::Delete).0);
    }

    #[test]
    fn legacy_inventory_rename_and_delete_use_inventory_mutations() {
        use crate::ui::inventory::{EditDialog, Facts, InvAction, InventoryPreferences, InventoryUi};
        use aurora_net::inventory::operations::Operation;
        let inv = legacy_inventory_fixture();
        let id = Uuid::from_u128;
        let mut prefs = InventoryPreferences::default();
        let facts = Facts::default();
        let mut state = InventoryUi::default();
        let ctx = egui::Context::default();
        let item = InventoryTarget::new(TAB_LANDMARKS, Some(Sel::Item(id(100)))).unwrap();
        let link = InventoryTarget::new(TAB_LANDMARKS, Some(Sel::Item(id(300)))).unwrap();
        let run = |state: &mut InventoryUi, prefs: &InventoryPreferences, target, action| {
            legacy_inventory::execute(&ctx, &inv, state, prefs, &facts, InventoryRequest { target, action })
        };
        let actions = run(&mut state, &prefs, item, InventoryAction::Rename("Renamed".into()));
        assert!(matches!(actions.as_slice(), [InvAction::Edit(change)]
            if matches!(change.operations.as_slice(), [Operation::Patch { id: entry, body, .. }]
                if *entry == id(100) && body["name"].as_str() == "Renamed")));
        assert!(run(&mut state, &prefs, item, InventoryAction::Rename("Plage".into())).is_empty());
        prefs.confirm_delete = true;
        assert!(run(&mut state, &prefs, link, InventoryAction::Delete).is_empty());
        assert!(matches!(&state.dialog, Some(EditDialog::Delete { ids, purge: false, from_places: true }) if ids == &[id(300)]));
        state.dialog = None;
        prefs.confirm_delete = false;
        let actions = run(&mut state, &prefs, link, InventoryAction::Delete);
        assert!(
            matches!(actions.as_slice(), [InvAction::Delete(request)] if request.change.move_only()
            && request.change.removed.is_empty()
            && matches!(request.change.operations.as_slice(), [Operation::Patch { id: entry, body, .. }]
                if *entry == id(300) && body["parent_id"].as_uuid() == id(40)))
        );
    }

    /// Aurora's look deletes by the same rules: a protected folder stays,
    /// another one is asked about first.
    #[test]
    fn a_landmark_folder_is_deleted_by_the_inventorys_rules() {
        use crate::ui::inventory::{EditDialog, Facts, InvAction, InventoryPreferences, InventoryUi};
        let inv = legacy_inventory_fixture();
        let folder = Uuid::from_u128(20);
        let facts = Facts::default();
        let mut state = InventoryUi::default();
        let mut prefs = InventoryPreferences {
            confirm_delete: true,
            ..Default::default()
        };
        prefs.protected.insert(folder);
        assert!(!legacy_inventory::can_delete(&inv, &state, &prefs, &facts, &[folder]));
        let actions = legacy_inventory::delete(&inv, &mut state, &prefs, &facts, vec![folder]);
        assert!(matches!(actions.as_slice(), [InvAction::Notice(_)]) && state.dialog.is_none());
        prefs.protected.clear();
        assert!(legacy_inventory::can_delete(&inv, &state, &prefs, &facts, &[folder]));
        assert!(legacy_inventory::delete(&inv, &mut state, &prefs, &facts, vec![folder]).is_empty());
        assert!(matches!(&state.dialog, Some(EditDialog::Delete { ids, purge: false, .. }) if ids == &[folder]));
        // with that question open, another waits
        assert!(!legacy_inventory::can_delete(&inv, &state, &prefs, &facts, &[folder]));
        // "Do not show again"
        state.dialog = None;
        prefs.confirm_delete = false;
        let actions = legacy_inventory::delete(&inv, &mut state, &prefs, &facts, vec![folder]);
        assert!(matches!(actions.as_slice(), [InvAction::Delete(_)]));
    }

    fn names(rows: &[Row]) -> Vec<&str> {
        rows.iter().map(|r| r.name.as_str()).collect()
    }

    #[test]
    fn landmark_links_are_listed_and_filtered_by_the_original_name() {
        let mut inv = inventory();
        let id = Uuid::from_u128;
        let mut link = landmark(300, 20, "Stale link name", 400);
        link.asset_type = 24;
        link.asset_id = id(100);
        inv.items.insert(link.id, link);
        inv.folders.get_mut(&id(20)).expect("subfolder").items.push(id(300));
        let rows = landmark_rows(&inv, id(10), "Plage", true, &HashSet::new(), false);
        assert!(rows.iter().any(|row| row.id == id(20) && row.folder == Some(true)));
        assert!(rows.iter().any(|row| row.id == id(300) && row.name == "Plage"));
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.inventory = inv;
        let ui = PlacesUi {
            selected: Some(Sel::Item(id(300))),
            ..Default::default()
        };
        let target = ui.selected_landmark(&world).expect("selected link resolves");
        assert_eq!(target.id, id(100));
        assert_eq!(target.asset_id, id(1100));
    }

    #[test]
    fn landmark_tree_sorting_and_folders() {
        let inv = inventory();
        let root = system_folder(&inv, FOLDER_LANDMARKS).expect("landmarks folder");
        let none = HashSet::new();
        // folders first by name, then the newest landmark first; the
        // Shopping folder's name is the catalogue's, so the two folders'
        // order is derived from their names (ショッピング sorts after Vide)
        let shopping = aurora_i18n::tr!("common-shopping");
        let shopping_first = crate::natural_order::key(shopping) < crate::natural_order::key("Vide");
        let folders = |shops: &[&'static str]| -> Vec<&'static str> {
            let (mut first, mut second) = (shops.to_vec(), vec!["Vide"]);
            if !shopping_first {
                std::mem::swap(&mut first, &mut second);
            }
            first.into_iter().chain(second).collect()
        };
        let rows = landmark_rows(&inv, root, "", true, &none, true);
        let expected: Vec<&str> = folders(&[shopping]).into_iter().chain(["Plage", "Musée", "Arbre"]).collect();
        assert_eq!(names(&rows), expected);
        let shops_row = rows.iter().position(|r| r.name == shopping).expect("the Shopping folder");
        assert_eq!(rows[shops_row].folder, Some(false));
        // by name, and an opened folder shows its landmarks one level down
        let open: HashSet<Uuid> = [Uuid::from_u128(20)].into();
        let rows = landmark_rows(&inv, root, "", false, &open, true);
        let expected: Vec<&str> = folders(&[shopping, "Boutique du Loup"])
            .into_iter()
            .chain(["Arbre", "Musée", "Plage"])
            .collect();
        assert_eq!(names(&rows), expected);
        let shop = rows
            .iter()
            .position(|r| r.name == "Boutique du Loup")
            .expect("the opened folder's landmark");
        assert_eq!(rows[shop].depth, 1);
        // Favorites-style: empty folders are not shown
        let rows = landmark_rows(&inv, root, "", true, &none, false);
        assert_eq!(names(&rows), [aurora_i18n::tr!("common-shopping"), "Plage", "Musée", "Arbre"]);
    }

    #[test]
    fn filter_keeps_matching_landmarks_and_their_folders() {
        let inv = inventory();
        let root = system_folder(&inv, FOLDER_LANDMARKS).expect("landmarks folder");
        let rows = landmark_rows(&inv, root, "LOUP", true, &HashSet::new(), true);
        assert_eq!(names(&rows), [aurora_i18n::tr!("common-shopping"), "Boutique du Loup"]);
        assert_eq!(rows[0].folder, Some(true), "opened while filtering");
        assert!(landmark_rows(&inv, root, "nulle part", true, &HashSet::new(), true).is_empty());
    }

    #[test]
    fn history_grouped_newest_first() {
        let now = 20_000.0 * DAY + 12.0 * 3600.0;
        let item = |title: &str, date: f64| HistoryItem {
            title: title.into(),
            global: DVec3::ZERO,
            date,
            slurl: String::new(),
        };
        let items = vec![
            item("Ancien", now - 400.0 * DAY),
            item("Avant-hier", now - 2.0 * DAY),
            item(aurora_i18n::tr!("world-tphistory-yesterday"), now - DAY),
            item("Matin", now - 2.0 * 3600.0),
            item(aurora_i18n::tr!("common-midday"), now - 60.0),
        ];
        let s = history_sections(&items, "", now, 0.0);
        assert_eq!(s, vec![(0, vec![4, 3]), (1, vec![2]), (2, vec![1]), (8, vec![0])]);
        let s = history_sections(&items, "MAT", now, 0.0);
        assert_eq!(s, vec![(0, vec![3])]);
    }

    #[test]
    fn tab_names() {
        assert_eq!(tab_from_name("favorites"), Some(TAB_FAVORITES));
        assert_eq!(tab_from_name("landmarks"), Some(TAB_LANDMARKS));
        assert_eq!(tab_from_name("History"), Some(TAB_HISTORY));
        // the former French names
        assert_eq!(tab_from_name("favoris"), Some(TAB_FAVORITES));
        assert_eq!(tab_from_name("reperes"), Some(TAB_LANDMARKS));
        assert_eq!(tab_from_name("historique"), Some(TAB_HISTORY));
        assert_eq!(tab_from_name("autre"), None);
    }

    /// LLTeleportHistoryPanel::onCopySLURL: under RLVa @showloc the place
    /// the agent is in copies as "(Hidden region)", it is no longer refused;
    /// a region the agent is not connected to keeps its address.
    #[test]
    fn showloc_copies_the_history_place_here_as_the_hidden_slurl() {
        let world = crate::world::rlva_location_tests::showloc_world();
        let here = world.region_name();
        crate::slurl::set_hidden_regions(world.rlva_slurl_hidden_regions());
        let global = world.agent_global().expect("arrived");
        let slurl = slurl_at(&world, global, &format!("Parcel, {here}"));
        let far = slurl_at(&world, DVec3::new(9_000_000.0, 9_000_000.0, 20.0), "Parcel, Far Away");
        crate::slurl::set_hidden_regions(None);
        assert_eq!(
            slurl.as_deref(),
            Some(format!("http://maps.secondlife.com/secondlife/{}", aurora_i18n::tr!("rlva-hidden-region")).as_str())
        );
        assert!(far.is_some_and(|s| s.contains("/Far%20Away/")));
    }

    /// My Inventory and My Suitcase both hold a Favorites folder: pick the
    /// one under My Inventory even when the Suitcase folder has a smaller id.
    #[test]
    fn my_inventory_favorites_wins_over_suitcase_favorites() {
        let id = Uuid::from_u128;
        let make = |n: u128, parent: u128, kind: i32, name: &str| crate::world::inventory::Folder {
            info: folder(n, parent, name, kind),
            children: Vec::new(),
            items: Vec::new(),
            state: FetchState::Fetched,
            library: false,
        };
        // Suitcase Favorites id 5 is smaller than My Inventory's 50.
        for suitcase_favorites in [5u128, 500] {
            let mut inv = Inventory {
                root: id(1),
                ..Default::default()
            };
            inv.folders.insert(id(1), make(1, 0, 8, "My Inventory"));
            inv.folders.insert(id(50), make(50, 1, FOLDER_FAVORITES, "Favorites"));
            inv.folders.insert(id(60), make(60, 1, 100, "My Suitcase"));
            inv.folders
                .insert(id(suitcase_favorites), make(suitcase_favorites, 60, FOLDER_FAVORITES, "Favorites"));
            inv.folders.get_mut(&id(1)).expect("root").children = vec![id(50), id(60)];
            inv.folders.get_mut(&id(60)).expect("suitcase").children = vec![id(suitcase_favorites)];
            inv.generation = 1;
            assert_eq!(
                system_folder(&inv, FOLDER_FAVORITES),
                Some(id(50)),
                "suitcase favorites id {suitcase_favorites}"
            );
        }
    }
}
