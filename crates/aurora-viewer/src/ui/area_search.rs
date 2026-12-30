// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/fsareasearch.cpp, newview/fsareasearch.h
//     Copyright (c) 2012 Techwolf Lupindo
//     originally LGPL 2.1 only
//   newview/fsareasearchmenu.cpp, newview/fsareasearchmenu.h
//     Copyright (c) 2014 Ansariel Hiller
//     originally LGPL 2.1 only
//   newview/rlvactions.cpp, newview/rlvactions.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Area Search: rezzed objects received by the viewer, following
//! FSAreaSearch::isSearchableObject / matchObject (indra/newview/fsareasearch.cpp).
//! Avatars are excluded; attachments and linked prims are optional.
//! The right-click menu of the results follows menu_fs_area_search.xml and
//! FSPanelAreaSearchList::onContextMenuItemClick / onContextMenuItemEnable.

pub(crate) mod beacons;
mod chart;
mod list;
pub(crate) mod model;
mod selection;
mod sheet;
mod table;
#[cfg(test)]
mod tests;
mod wide;
pub(crate) use selection::Selection;
pub(crate) use table::{Column, Filters, Row, Table};

use super::menu;
use super::widgets::{self, Floater};
use crate::settings::area_search::{AreaSearch, DEFAULT_COLUMNS};
use crate::theme::Palette;
use egui::{RichText, TextureHandle, Vec2};
use model::Digest;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use uuid::Uuid;

pub const WINDOW: &str = "area_search";

/// The window's size as it first opens, and the least its board of tiles
/// takes (it had a small view too: gone, human request, 2026-11-25).
const SIZE: Vec2 = Vec2::new(800.0, 760.0);
const MIN_SIZE: Vec2 = Vec2::new(680.0, 520.0);
/// How long after a search the pick follows a list that fills, in seconds.
const FILLING: f64 = 10.0;

#[derive(Default)]
pub struct AreaSearchUi {
    pub(crate) table: Table,
    /// Session-only, local world markers for these search results.
    pub(crate) object_beacons: bool,
    /// Distance-ordered row indices for the prepared table generation; world
    /// eligibility is still resolved live on every frame.
    beacon_order: std::cell::RefCell<Option<(u64, Vec<usize>)>>,
    /// Explicit context-menu selection captured at the command, not tied to
    /// subsequent filters or to the draw distance.
    selected_beacons: Vec<(Uuid, String)>,
    demo_selected_beacons: bool,
    visible_columns: Option<[bool; 10]>,
    pub(crate) save_defaults: bool,
    pub(crate) selection: Selection,
    pub(crate) refresh: bool,
    /// Clicks add to the selection ("Select several").
    several: bool,
    /// The details card shows every figure.
    card_open: bool,
    /// The grown tile.
    grown: Option<wide::Tile>,
    /// The places to look in that differ here, and whether the header has
    /// room for them.
    scopes: Vec<model::Scope>,
    scope_shown: bool,
    /// The 3D view.
    pub(crate) stage: super::object_stage::StageUi,
    /// The prim outlined in the 3D view.
    prim: Option<Uuid>,
    /// Profile pictures the window shows, for the app to fetch.
    pub(crate) wanted_pics: std::cell::RefCell<HashSet<Uuid>>,
    /// What the results come to, and the list it was made from.
    digest: Option<(u64, Arc<Digest>)>,
    /// Where the right-click menu opened.
    menu_at: Option<egui::Pos2>,
    /// What RLVa hides of that menu, asked once as it opens: the selection
    /// can hold thousands of rows. The actions are checked again when sent.
    menu_locks: MenuLocks,
    /// The result list the selection was last checked against.
    checked: u64,
    /// What that list was asked for: the top row is picked again when it
    /// changes.
    asked: Option<(Filters, Column, bool, Option<Uuid>)>,
    /// The pointer is over the window.
    pointed: bool,
    /// A pointer button or a key is used this frame: what is selected does
    /// not change under a click or a key press.
    busy: bool,
    /// The top row is to be looked at again once nothing is used.
    due: bool,
    /// When that list was asked for (egui's time): the pick follows the list
    /// while it fills only for a while after.
    asked_at: f64,
    /// egui's time this frame.
    now: f64,
    /// AURORA_DEMO_AREA_SEARCH=menu: right click the second row once shown.
    pub(crate) demo_menu: bool,
    /// `select`: take the third row once shown.
    pub(crate) demo_select: bool,
}

/// What the resets take back (the "…" menu).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    All,
    Search,
    Filters,
    Ranges,
    Columns,
}

/// Figures of the single selected object that the list does not hold.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Facts {
    pub triangles: u32,
    pub texture_memory: u64,
}

/// What the window needs from the app this frame.
pub struct Env<'a> {
    /// The boundaries of the current parcel are known.
    pub parcel_known: bool,
    /// The current parcel is only a part of its region (or not known yet).
    pub parcel_part: bool,
    /// Other regions are in sight.
    pub neighbours: bool,
    /// Zoom is enabled within it (onContextMenuItemEnable "in_dd").
    pub draw_distance: f32,
    /// Whether private world markers are permitted in the current state.
    pub beacons_allowed: bool,
    /// What RLVa refuses on the rows a menu opens on.
    pub locks: &'a dyn Fn(&[Uuid]) -> MenuLocks,
    pub pics: &'a HashMap<Uuid, TextureHandle>,
    pub facts: Option<Facts>,
}

/// What the window asks of the viewer. Several objects: every selected row,
/// as the Legacy Viewer acts on getAllSelected().
pub enum Action {
    Inspect(Vec<Uuid>),
    Zoom(Uuid),
    ScriptInfo(Vec<Uuid>),
    Touch(Vec<Uuid>),
    Sit(Uuid),
    Teleport(Uuid),
    Edit(Vec<Uuid>),
    Return(Vec<Uuid>),
    Delete(Vec<Uuid>),
    Blacklist(Vec<Uuid>),
    Buy(Uuid),
    /// "Filter My Objects": the owner field set to our name.
    FilterMine,
    /// The profile of an owner or a creator, or of the group that owns.
    Profile(Uuid),
    Group(Uuid),
}

/// What RLVa refuses on at least one selected row, by the words of the
/// menu's `on_visible` parameters (menu_fs_area_search.xml): an entry is
/// hidden, not greyed, when one of its words is refused
/// (FSPanelAreaSearchList::onContextMenuItemVisibleRLV, indra/newview/
/// fsareasearch.cpp). Under @interact, or for a row whose object is gone,
/// every word is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MenuLocks {
    /// RlvActions::canTouch.
    pub touch: bool,
    /// RlvActions::canEdit.
    pub edit: bool,
    /// rlvCanDeleteOrReturn.
    pub delete: bool,
    /// RlvActions::canSit.
    pub sit: bool,
    /// RlvActions::canBuyObject.
    pub buy: bool,
    /// RlvActions::canTeleportToLocal, to where the object is.
    pub teleport: bool,
}

impl MenuLocks {
    /// Every RLVa-checked entry hidden.
    pub const ALL: Self = Self {
        touch: true,
        edit: true,
        delete: true,
        sit: true,
        buy: true,
        teleport: true,
    };
}

impl AreaSearchUi {
    /// The window is closed: what it keeps only while shown goes.
    pub(crate) fn closed(&mut self) {
        self.digest = None;
        self.clear_beacons();
        self.several = false;
        self.asked = None;
        self.menu_at = None;
        self.prim = None;
        self.table.owner = None;
    }

    /// These objects are not what their rows were about: nothing the window
    /// has open acts on them.
    pub(crate) fn drop_objects(&mut self, ids: &[Uuid]) {
        if self.selection.ids.iter().any(|id| ids.contains(id)) {
            self.selection.clear();
            self.menu_at = None;
        }
    }

    /// There is just one visible mode at a time; the header returns to the
    /// normal bounded search view even if selected-only markers are active.
    pub(crate) fn toggle_header_beacons(&mut self) {
        self.selected_beacons.clear();
        self.object_beacons = !self.object_beacons;
    }

    pub(crate) fn clear_beacons(&mut self) {
        self.object_beacons = false;
        *self.beacon_order.get_mut() = None;
        self.selected_beacons.clear();
        self.demo_selected_beacons = false;
    }

    pub(crate) fn beacons_enabled(&self) -> bool {
        self.object_beacons || !self.selected_beacons.is_empty()
    }

    /// The explicit command captures all selected UUIDs, including Select All.
    /// Their names are snapshots of the visible search, not extra requests.
    /// Sort by distance only for label overlap priority, never truncate.
    fn show_selected_beacons(&mut self) {
        let ids: HashSet<_> = self.selection.ids.iter().copied().collect();
        let mut rows: Vec<_> = self.table.rows.iter().filter(|row| ids.contains(&row.id)).collect();
        rows.sort_unstable_by(|a, b| a.distance.total_cmp(&b.distance).then_with(|| a.id.cmp(&b.id)));
        self.selected_beacons = rows.into_iter().map(|row| (row.id, row.name.clone())).collect();
        self.object_beacons = false;
    }

    fn selected_beacons_match(&self) -> bool {
        !self.selected_beacons.is_empty()
            && self.selected_beacons.len() == self.selection.ids.len()
            && self.selected_beacons.iter().map(|(id, _)| *id).collect::<HashSet<_>>()
                == self.selection.ids.iter().copied().collect::<HashSet<_>>()
    }

    /// Resolve live, displayable targets before counting them towards the cap.
    /// Search mode visits the closest filtered rows first; explicit selections
    /// are never capped. An ineligible row (e.g. a HUD) consumes no slot.
    pub(crate) fn beacon_targets<'a, T>(&'a self, mut resolve: impl FnMut(Uuid, &'a str) -> Option<T>) -> Vec<T> {
        const MOST: usize = 64;
        if self.object_beacons {
            let mut cache = self.beacon_order.borrow_mut();
            if cache.as_ref().is_none_or(|(generation, _)| *generation != self.table.generation) {
                let mut ordered = self.table.visible.clone();
                ordered.retain(|&i| i < self.table.rows.len());
                ordered.sort_unstable_by(|&a, &b| {
                    let (a, b) = (&self.table.rows[a], &self.table.rows[b]);
                    a.distance.total_cmp(&b.distance).then_with(|| a.id.cmp(&b.id))
                });
                *cache = Some((self.table.generation, ordered));
            }
            // Only row order is cached: the resolver still checks current
            // visibility and transforms before counting each marker.
            let (_, ordered) = cache.as_ref().expect("the current generation has a cached order");
            ordered
                .iter()
                .filter_map(|&i| self.table.rows.get(i))
                .filter_map(|row| resolve(row.id, row.name.as_str()))
                .take(MOST)
                .collect()
        } else {
            self.selected_beacons
                .iter()
                .filter_map(|(id, name)| resolve(*id, name.as_str()))
                .collect()
        }
    }

    /// The objects the 3D view shows: the selected ones, a few at most.
    pub(crate) fn staged(&self) -> &[Uuid] {
        const MOST: usize = 12;
        &self.selection.ids[..self.selection.ids.len().min(MOST)]
    }

    pub(crate) fn show(&mut self, ctx: &egui::Context, p: &Palette, open: &mut bool, env: &Env<'_>) -> Option<Action> {
        let mut action = None;
        if !env.beacons_allowed {
            self.clear_beacons();
        }
        self.scopes = model::Scope::here(env.parcel_part, env.neighbours);
        let mut window = Floater::new(
            WINDOW,
            aurora_i18n::tr!("toolbar-command-area-search"),
            egui::pos2(250.0, 60.0),
            SIZE.min(super::layout::work_area(ctx).size() - Vec2::splat(2.0 * super::layout::GAP)),
        );
        window.min_size = MIN_SIZE;
        window.show(ctx, p, open, |ui| {
            let pointer = ui.ctx().pointer_latest_pos();
            self.pointed = pointer.and_then(|at| ui.ctx().layer_id_at(at)) == Some(ui.layer_id());
            (self.busy, self.now) = ui.input(|i| {
                let keys = i.events.iter().any(|e| matches!(e, egui::Event::Key { .. } | egui::Event::Text(_)));
                (keys || i.pointer.any_down() || i.pointer.any_released(), i.time)
            });
            let d = self.digest();
            let (mut body, footer) = widgets::above_footer(ui);
            action = wide::show(self, &mut body, p, env, &d);
            footer.show(ui, |ui| {
                if let Some(asked) = self.footer(ui, p, env) {
                    action = Some(asked);
                }
            });
            self.table.filters.normalize();
            if let Some(pos) = self.menu_at {
                let mut chosen = None;
                menu::context_menu_at(ui, menu_id(), pos, p, |ui| {
                    chosen = self.menu(ui, p, env.draw_distance, env.beacons_allowed)
                });
                if !egui::Popup::is_id_open(ui.ctx(), menu_id()) {
                    self.menu_at = None;
                }
                if chosen.is_some() {
                    action = chosen;
                }
            }
        });
        action
    }

    /// What the results come to, made again with each new list.
    fn digest(&mut self) -> Arc<Digest> {
        self.table.prepare();
        // an owner who has nothing left here holds nothing back
        if let Some(owner) = self.table.owner
            && !self.table.rows.iter().any(|r| r.owner_id == owner)
            && !self.table.rows.is_empty()
        {
            self.table.owner = None;
            self.table.prepare();
        }
        if self.demo_select && self.table.visible.len() > 2 && self.table.pending == 0 {
            self.demo_select = false;
            self.selection
                .click(self.table.rows[self.table.visible[2]].id, false, false, Vec::new);
        }
        if self.demo_selected_beacons && !self.table.visible.is_empty() && self.table.pending == 0 {
            self.demo_selected_beacons = false;
            self.selection
                .select_all(self.table.visible.iter().map(|&i| self.table.rows[i].id).collect());
            self.show_selected_beacons();
        }
        self.check_selection();
        let generation = self.table.generation;
        if let Some((made, digest)) = &self.digest
            && *made == generation
        {
            return digest.clone();
        }
        let digest = Arc::new(Digest::of(&self.table));
        self.digest = Some((generation, digest.clone()));
        digest
    }

    /// The count, the notices and the buttons of what is selected.
    fn footer(&mut self, ui: &mut egui::Ui, p: &Palette, env: &Env<'_>) -> Option<Action> {
        let mut action = None;
        let count = aurora_i18n::tr!(
            "area-search-count",
            shown = self.table.visible.len() as i64,
            total = self.table.rows.len() as i64,
            pending = self.table.pending as i64
        );
        let notice = if let Some(error) = &self.table.regex_error {
            Some((
                aurora_i18n::tr!("area-search-regex-invalid").to_owned(),
                aurora_i18n::tr!("area-search-regex-error", error = error.as_str()),
            ))
        } else if self.table.filters.parcel_only && !env.parcel_known {
            let text = aurora_i18n::tr!("area-search-parcel-pending").to_owned();
            Some((text.clone(), text))
        } else {
            None
        };
        let any = !self.selection.is_empty();
        let single = self.selection.single();
        let size = Vec2::new(0.0, 26.0);
        let kind = |on: bool| {
            if on {
                widgets::ActionKind::Primary
            } else {
                widgets::ActionKind::Flat
            }
        };
        ui.horizontal(|ui| {
            ui.set_min_height(28.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if any {
                    let b = widgets::action_button(ui, p, "", aurora_i18n::tr!("area-search-actions"), kind(false), size);
                    if b.clicked() {
                        let at = b.rect.left_top();
                        self.open_menu(ui, env, at);
                    }
                }
                let label = aurora_i18n::tr!("area-search-several");
                if widgets::action_button(ui, p, "", label, kind(self.several), size)
                    .on_hover_text(aurora_i18n::tr!("area-search-several-tip"))
                    .clicked()
                {
                    self.several = !self.several;
                }
                if any {
                    if widgets::action_button(ui, p, "", aurora_i18n::tr!("area-search-copy"), kind(false), size).clicked() {
                        let ids: Vec<_> = self.selection.ids.iter().map(Uuid::to_string).collect();
                        ui.ctx().copy_text(ids.join("\n"));
                    }
                    let zoom = aurora_i18n::tr!("area-search-zoom");
                    if widgets::action_button_if(ui, p, "", zoom, kind(false), size, single.is_some()).clicked()
                        && let Some(id) = single
                    {
                        action = Some(Action::Zoom(id));
                    }
                    if widgets::action_button(ui, p, "", aurora_i18n::tr!("area-search-inspect"), kind(false), size).clicked() {
                        action = Some(Action::Inspect(self.selection.ids.clone()));
                    }
                }
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    widgets::status_dot(ui, p.violet);
                    let text = match &notice {
                        Some((short, _)) => RichText::new(short).size(11.5).color(p.warn),
                        None => RichText::new(&count).size(11.5).color(p.muted),
                    };
                    let tip = match &notice {
                        Some((_, long)) => format!("{long}\n{count}"),
                        None => format!("{count}\n{}", aurora_i18n::tr!("area-search-scope")),
                    };
                    if ui.available_width() > 40.0 {
                        ui.add(egui::Label::new(text).truncate()).on_hover_text(tip);
                    }
                });
            });
        });
        action
    }

    /// AURORA_DEMO_AREA_SEARCH's options, separated by commas.
    pub(crate) fn demo_controls(&mut self, mode: &str) {
        for option in mode.split(',') {
            match option {
                "filters" | "scope" | "ranges" | "fields" => self.grown = Some(wide::Tile::Filters),
                "regex" => {
                    self.table.filters.regex = true;
                    self.table.filters.name = "(".into();
                }
                "owners" => self.grown = Some(wide::Tile::Owners),
                "table" | "columns" => self.grown = Some(wide::Tile::Objects),
                "distance" => self.grown = Some(wide::Tile::Distance),
                "sale-list" => self.grown = Some(wide::Tile::Sale),
                "3d" => self.grown = Some(wide::Tile::Stage),
                "card" => self.card_open = true,
                "beacons" => self.object_beacons = true,
                "selected-beacons" => self.demo_selected_beacons = true,
                "all-columns" => {
                    self.grown = Some(wide::Tile::Objects);
                    self.visible_columns = Some([true; 10]);
                }
                "link" => {
                    let f = Filters {
                        name: aurora_i18n::tr!("demo-fountain").into(),
                        ..Default::default()
                    };
                    if let Some(crate::slapp::AppLink::AreaSearch(filters)) = crate::slapp::parse(&f.link()) {
                        self.open_filters(*filters);
                    }
                }
                _ => {}
            }
        }
    }

    pub(crate) fn from_saved(saved: &AreaSearch) -> Self {
        let mut saved = saved.clone();
        saved.normalize();
        let mut ui = Self::default();
        ui.table.filters = saved.filters;
        ui.visible_columns = Some(saved.columns);
        ui.table.sort = Column::ALL[usize::from(saved.sort)];
        ui.table.descending = saved.descending;
        ui
    }

    /// What "Save as default" writes: the filters, the columns and the order.
    pub(crate) fn defaults(&self) -> AreaSearch {
        AreaSearch {
            filters: self.table.filters.for_defaults(),
            columns: self.saved_columns(),
            sort: u8::try_from(self.table.sort.index()).unwrap_or(0),
            descending: self.table.descending,
        }
    }

    pub(crate) fn saved_columns(&self) -> [bool; 10] {
        self.visible_columns.unwrap_or(DEFAULT_COLUMNS)
    }

    pub(crate) fn open_filters(&mut self, filters: Filters) {
        self.table.filters = filters;
        self.table.filters.normalize();
        self.table.owner = None;
        self.refresh = true;
    }

    /// "Filter my objects" fills a field: the filters show it.
    pub(crate) fn reveal_search(&mut self) {
        self.grown = Some(wide::Tile::Filters);
    }

    fn reset_section(&mut self, section: Section) {
        let defaults = Filters::default();
        let f = &mut self.table.filters;
        match section {
            Section::All => {
                *f = defaults;
                self.table.owner = None;
                // the order too: "Save as default" keeps it (#6095)
                self.table.sort = Column::default();
                self.table.descending = false;
                self.table.dirty = true;
            }
            Section::Search => *f = f.without_search(),
            // everything but the search texts and the ranges
            Section::Filters => {
                let kept = f.clone();
                *f = Filters {
                    query: kept.query,
                    name: kept.name,
                    description: kept.description,
                    owner: kept.owner,
                    creator: kept.creator,
                    group: kept.group,
                    last_owner: kept.last_owner,
                    regex: kept.regex,
                    sale: kept.sale,
                    min_price: kept.min_price,
                    max_price: kept.max_price,
                    distance_on: kept.distance_on,
                    min_distance: kept.min_distance,
                    max_distance: kept.max_distance,
                    ..defaults
                };
                self.table.owner = None;
            }
            Section::Ranges => {
                f.sale = defaults.sale;
                f.min_price = defaults.min_price;
                f.max_price = defaults.max_price;
                f.distance_on = defaults.distance_on;
                f.min_distance = defaults.min_distance;
                f.max_distance = defaults.max_distance;
            }
            Section::Columns => {
                self.visible_columns = Some(DEFAULT_COLUMNS);
                return;
            }
        }
        self.table.filters.normalize();
        self.table.prepare();
        self.check_selection();
    }

    /// Selected rows that were filtered out or left the list cannot be
    /// acted on (checked once per new result list), and the top row is
    /// picked while the user chose none.
    fn check_selection(&mut self) {
        if self.checked != self.table.generation {
            self.checked = self.table.generation;
            if !self.selection.is_empty() {
                let visible: HashSet<_> = self.table.visible.iter().map(|i| self.table.rows[*i].id).collect();
                self.selection.retain(&visible);
            }
            self.due = true;
        }
        // never under a click or a key, nor an open menu: waits for a frame
        // with neither
        if !self.due || self.busy || self.menu_at.is_some() {
            return;
        }
        self.due = false;
        let t = &self.table;
        let asked = self.asked.as_ref().is_none_or(|(filters, sort, descending, owner)| {
            *filters != t.filters || *sort != t.sort || *descending != t.descending || *owner != t.owner
        });
        if asked {
            self.asked = Some((t.filters.clone(), t.sort, t.descending, t.owner));
            self.asked_at = self.now;
            // a selection cleared by hand stays so until then
            if self.selection.is_empty() {
                self.selection.reset();
            }
        }
        // Kept while the list only moves (walking, a pet passing by): the top
        // row is taken again for another search or order, and while the list
        // fills in the first seconds, never under the pointer.
        let filling = t.pending > 0 && self.now - self.asked_at < FILLING && !self.pointed;
        let again = self.selection.is_empty() || asked || filling;
        if self.selection.automatic()
            && again
            && let Some(top) = t.visible.first()
        {
            self.selection.pick(t.rows[*top].id);
        }
    }

    /// menu_fs_area_search.xml with its enable rules (onContextMenuItemEnable):
    /// "one" for Sit, Teleport to and Buy, "in_dd" for Zoom. Buy also needs
    /// the object to be for sale; the Legacy Viewer only says it is not
    /// after the click. The third field of an entry: RLVa hides it
    /// (`MenuLocks`, the `on_visible` parameter of each).
    fn menu(&mut self, ui: &mut egui::Ui, p: &Palette, draw_distance: f32, beacons_allowed: bool) -> Option<Action> {
        let l = self.menu_locks;
        let ids = &self.selection.ids;
        let any = !ids.is_empty();
        let one = self.selection.single();
        let row = one.and_then(|id| self.table.rows.iter().find(|r| r.id == id));
        let in_dd = row.is_some_and(|r| r.distance < draw_distance);
        let for_sale = row.is_some_and(|r| r.price.is_some());
        // built on click: the selection can hold thousands of rows
        enum Make {
            Each(fn(Vec<Uuid>) -> Action),
            One(fn(Uuid) -> Action),
        }
        let entries = [
            (
                "code",
                aurora_i18n::tr!("ui-context-script-information"),
                any,
                l.edit,
                Make::Each(Action::ScriptInfo),
            ),
            (
                "click-filled",
                aurora_i18n::tr!("ui-context-touch"),
                any,
                l.touch,
                Make::Each(Action::Touch),
            ),
            (
                "armchair",
                aurora_i18n::tr!("area-search-sit"),
                one.is_some(),
                l.sit,
                Make::One(Action::Sit),
            ),
            (
                "location-filled",
                aurora_i18n::tr!("common-teleport-to"),
                one.is_some(),
                l.teleport,
                Make::One(Action::Teleport),
            ),
            (
                "zoom-in-filled",
                aurora_i18n::tr!("common-zoom-2"),
                in_dd,
                false,
                Make::One(Action::Zoom),
            ),
            (
                "zoom-scan-filled",
                aurora_i18n::tr!("ui-context-inspect-2"),
                any,
                l.edit,
                Make::Each(Action::Inspect),
            ),
            (
                "pencil-filled",
                aurora_i18n::tr!("common-edit"),
                any,
                l.edit,
                Make::Each(Action::Edit),
            ),
            (
                "arrow-back-up",
                aurora_i18n::tr!("ui-context-return"),
                any,
                l.delete || l.touch,
                Make::Each(Action::Return),
            ),
            (
                "trash-filled",
                aurora_i18n::tr!("common-delete"),
                any,
                l.delete || l.touch,
                Make::Each(Action::Delete),
            ),
            (
                "eye-closed",
                aurora_i18n::tr!("ui-context-derender-blacklist"),
                any,
                l.delete,
                Make::Each(Action::Blacklist),
            ),
            (
                "shopping-cart-filled",
                aurora_i18n::tr!("common-buy-object"),
                for_sale,
                l.edit || l.buy || l.touch,
                Make::One(Action::Buy),
            ),
        ];
        let mut action = None;
        for (icon, label, enabled, hidden, make) in entries {
            if !hidden && menu::item_if(ui, p, icon, label, enabled) {
                action = Some(match make {
                    Make::Each(make) => make(ids.clone()),
                    Make::One(make) => make(one.unwrap_or_default()),
                });
            }
        }
        menu::separator(ui, p);
        if beacons_allowed {
            let active = self.selected_beacons_match();
            if menu::check(ui, p, "crosshair", aurora_i18n::tr!("area-search-selected-beacons"), active, any) {
                if active {
                    self.clear_beacons();
                } else {
                    self.show_selected_beacons();
                }
                ui.ctx().request_repaint();
            }
        }
        if menu::item(ui, p, "filter-filled", aurora_i18n::tr!("area-search-filter-mine")) {
            action = Some(Action::FilterMine);
        }
        menu::separator(ui, p);
        if menu::item(ui, p, "select-all", aurora_i18n::tr!("common-select-all")) {
            let all = self.table.visible.iter().map(|i| self.table.rows[*i].id).collect();
            self.selection.select_all(all);
        }
        if menu::item_if(ui, p, "deselect", aurora_i18n::tr!("area-search-clear-selection"), any) {
            self.selection.clear();
        }
        action
    }
}

fn menu_id() -> egui::Id {
    egui::Id::unique("area_search_menu")
}
