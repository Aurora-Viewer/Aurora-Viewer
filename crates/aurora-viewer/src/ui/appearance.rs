// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llagentwearables.cpp, newview/llagentwearables.h,
//   newview/llappearancemgr.cpp, newview/llappearancemgr.h,
//   newview/llcofwearables.cpp, newview/llcofwearables.h,
//   newview/llinventoryfunctions.cpp, newview/lloutfitgallery.cpp,
//   newview/lloutfitgallery.h, newview/lloutfitslist.cpp,
//   newview/lloutfitslist.h, newview/llpaneloutfitedit.cpp,
//   newview/llpaneloutfitedit.h, newview/llpaneloutfitsinventory.cpp,
//   newview/llpaneloutfitsinventory.h, newview/llpanelwearing.cpp,
//   newview/llpanelwearing.h, newview/llselectmgr.cpp, newview/llselectmgr.h,
//   newview/llsidepanelappearance.cpp, newview/llsidepanelappearance.h,
//   llui/lltabcontainer.cpp, llui/lltabcontainer.h,
//   newview/llwearableitemslist.cpp, newview/llwearableitemslist.h
//     Copyright (C) 2010-2015, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvactions.cpp, newview/rlvactions.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   newview/rlvhandler.cpp
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Appearance floater, following LLSidepanelAppearance, LLPanelOutfitsInventory,
//! LLOutfitGallery and LLPanelOutfitEdit (Firestorm indra/newview, LGPL 2.1).

use super::widgets::{self, ChoiceList as _};
use super::{icons, menu};
use crate::{
    theme::Palette,
    world::{World, appearance as model, outfit_folders::Entry},
};
use aurora_net::inventory::InvItem;
use egui::{RichText, Vec2};
use model::Action;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;
pub(crate) mod batch;
mod clipboard;
mod folders;
mod gallery;
pub(crate) mod items;
pub(crate) mod json;
mod layers;
#[cfg(test)]
mod perf_tests;
pub(crate) mod portrait;
mod selection;
mod showcase;
mod stamp;
pub(crate) mod wearable_favorites;
pub use clipboard::{PasteTo, Request as ClipboardRequest};

/// The list on screen. The Legacy Viewer outfit editor can be opened from
/// any browsing tab, and Add more shows the same inventory on every editor tab.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
enum ListView {
    Browse(usize),
    Showcase,
    Edit(usize),
    Add,
}

#[derive(Default)]
pub struct AppearanceUi {
    /// The account whose outfit pictures were read this session.
    pictures_read: Option<Uuid>,
    /// The pictures found inside the outfits that have no thumbnail
    /// (`outfit_picture`), and the inventory generation they were found at.
    fallback_pictures: (u64, HashMap<Uuid, (Option<u64>, Uuid)>),
    pub(crate) json: json::State,
    pub tab: usize,
    pub fill_previews: bool,
    /// The gallery tab as Aurora's showcase (`showcase.rs`) rather than the
    /// Legacy Viewer's tiles: the app sets it from Preferences › Aurora.
    pub showcase: bool,
    pub editing: bool,
    edit_tab: usize,
    search: String,
    /// The window was open (and expanded) at the last frame, and its
    /// outfit filter is to take the keyboard (`show`).
    was_open: bool,
    focus_search: bool,
    outfit_selection: selection::Selection,
    reveal_outfit: Option<Uuid>,
    /// The current outfit to bring into view in the gallery or the list
    /// once its row is laid out (`locate_current`).
    locate: Option<Uuid>,
    /// The frames left to keep `locate` in view (`reveal_located`).
    locate_frames: u8,
    /// The located outfit and the time it came into view, for its flash.
    flash: Option<(Uuid, f64)>,
    /// The single row picked in the outfit editor, its Add more list and the
    /// temporary attachments.
    selected_item: Option<Uuid>,
    /// The items picked with Ctrl / Shift in one list: an outfit of My
    /// Outfits, or the worn items (`WORN_SCOPE`), as LLWearableItemsList
    /// and LLPanelWearing allow a multiple selection.
    item_selection: selection::Selection,
    item_scope: Option<Uuid>,
    /// Ctrl+C, Ctrl+X or Ctrl+V of this frame, for the app (`take_clipboard`).
    clipboard: Option<ClipboardRequest>,
    /// The drag of a worn clothing layer in the outfit editor.
    layers: layers::Drag,
    /// The temporary attachments counted last frame: one more opens their
    /// section (`temporary_attachments`).
    temporary_seen: usize,
    pub save_as: Option<String>,
    /// The folder of My Outfits Save as puts the new outfit in.
    save_in: Option<Uuid>,
    select_name: bool,
    adding: bool,
    /// @showinv as `follow_showinv` last saw it, and the tab shown then: the
    /// restriction's start is an event, and a tab it disables keeps the
    /// window on the one it was showing.
    showinv: bool,
    showinv_tab: usize,
    add_search: String,
    /// The order of the outfits, kept in the settings (`app.rs`).
    pub sort: crate::world::outfit_folders::Sort,
    pub pending: Option<(Uuid, bool)>,
    /// `pending` leaves the Current Outfit as it was: it renames or trashes
    /// an outfit, ticks its favourite, changes its picture, or edits only a
    /// saved outfit's own links. Its answer does not supersede the outfit
    /// batch's wear.
    pub pending_keeps_worn: bool,
    /// The last outfit change was refused by RLVa before anything was sent,
    /// with no message (read right after `apply_appearance_action`).
    pub rlva_refused: bool,
    pub pending_actor: Uuid,
    pub saved_new: bool,
    pub attachments: Vec<aurora_net::AttachRequest>,
    /// Only objects already worn when this COF write began may be detached
    /// by its readback; later arrivals still need registration.
    pub worn_before: HashSet<Uuid>,
    pub favorite_pending: HashSet<Uuid>,
    profile_item: Option<Uuid>,
    pub message: String,
    requested_items: HashSet<Uuid>,
    gallery: gallery::State,
    showcase_state: showcase::State,
    folders: folders::State,
    /// The groups of My Outfits closed in the list and the gallery, and a
    /// count of their changes for `shown`.
    closed_groups: HashSet<Uuid>,
    closed_version: u64,
    pub wanted_images: HashSet<Uuid>,
    pub wanted_outfit_portrait: Option<Uuid>,
    /// What `prepare` walked at the last inventory change.
    prepared: Option<Prepared>,
    /// The outfits shown, filtered and sorted, and what they came from.
    shown: Option<Shown>,
    /// The list's outfits whose header was open at the last frame, `None`
    /// until the list has been drawn whole once (see `outfit_list`).
    list_open: Option<HashSet<Uuid>>,
    /// The heights of the rows last drawn, for those left out.
    rows: RowHeights,
    selection_info: Option<SelectionInfo>,
    /// When the outfits and the Current Outfit changed, for the caches
    /// above (`stamp.rs`).
    stamps: stamp::Stamps,
    /// The Favorite Wearables window, which shares the rows and their menu.
    pub(crate) wearable_favorites: wearable_favorites::State,
}

struct SelectionInfo {
    stamp: u64,
    ids: Vec<Uuid>,
    items: usize,
    ready: bool,
}

/// The measured heights of the rows of the list and the gallery, spacing
/// included, for the rows out of sight that are not drawn. A name drawn
/// with a taller fallback font (emoji, symbols) makes a taller row; using
/// one height for all would move the rows when such a row leaves the view.
#[derive(Default)]
struct RowHeights {
    /// Zoom and text sizes the heights were measured at.
    key: (f32, f32, f32),
    /// A closed header of the list, by outfit, and the last one measured.
    list: HashMap<Uuid, f32>,
    list_typical: Option<f32>,
    /// A gallery row, by its first outfit, minus the height of the first row.
    gallery: HashMap<Uuid, f32>,
}

impl RowHeights {
    /// Forgets the heights when the zoom or a text size changed; `true`
    /// then, when the list must be drawn whole again.
    fn check(&mut self, ui: &egui::Ui) -> bool {
        let key = (
            ui.ctx().pixels_per_point(),
            ui.text_style_height(&egui::TextStyle::Body),
            ui.text_style_height(&egui::TextStyle::Button),
        );
        if key == self.key {
            return false;
        }
        *self = RowHeights { key, ..Default::default() };
        true
    }
}

/// The folders `prepare` keeps loaded, and per folder the link targets it
/// found missing, with when the folder last changed (`Stamps::folder`).
struct Prepared {
    stamp: (u64, u64),
    filtering_contents: bool,
    folders: Vec<Uuid>,
    missing: HashMap<Uuid, ((Option<u64>, Option<u64>), Vec<Uuid>)>,
}

/// The groups and outfits of My Outfits that match the filter, in display
/// order, without what closed groups hide.
struct Shown {
    stamp: u64,
    search: String,
    sort: crate::world::outfit_folders::Sort,
    closed: u64,
    order: crate::world::outfit_folders::Order,
    /// The showcase lists the outfits of closed groups too: it has no
    /// group headers to open them by.
    showcase: bool,
    entries: Vec<crate::world::outfit_folders::Entry>,
    outfits: Vec<Uuid>,
    /// The outfits matching the filter, those of closed groups included.
    total: usize,
}

impl AppearanceUi {
    fn list_view(&self) -> ListView {
        if self.editing {
            if self.adding {
                ListView::Add
            } else {
                ListView::Edit(self.edit_tab)
            }
        } else if self.tab == 0 && self.showcase {
            ListView::Showcase
        } else {
            ListView::Browse(self.tab)
        }
    }

    pub fn open_outfit(&mut self, id: Uuid) {
        self.open(1, false);
        self.outfit_selection.single(id);
        self.reveal_outfit = Some(id);
        self.clear_items();
        self.search.clear();
    }
    pub fn open(&mut self, tab: usize, editing: bool) {
        self.tab = tab.min(2);
        self.editing = editing;
        self.adding = false;
    }
    /// The window on the tab shown at the last exit (`Settings::appearance_tab`),
    /// as LLPanelOutfitsInventory::onOpen selects `LastAppearanceTab`.
    pub fn restored(tab: u8) -> Self {
        Self {
            tab: usize::from(tab).min(2),
            ..Default::default()
        }
    }
    /// "Change outfit": the outfit view in use, the gallery or the list;
    /// from the worn tab, the gallery.
    pub fn open_outfits(&mut self) {
        self.open(if self.tab < 2 { self.tab } else { 0 }, false);
    }

    /// @showinv, once per frame, as
    /// RlvBehaviourToggleHandler<RLV_BHVR_SHOWINV>::onCommandToggle
    /// (indra/newview/rlvhandler.cpp) and
    /// LLPanelOutfitEdit::showAddWearablesPanel
    /// (indra/newview/llpaneloutfitedit.cpp).
    ///
    /// When the restriction starts, and only then: the "My Outfits" list is
    /// left for the worn tab if it is the one shown, and an open outfit
    /// editor closes (LLSidepanelAppearance::showOutfitsInventoryPanel). The
    /// gallery is not touched, and the editor may be opened again.
    ///
    /// While it lasts: the list's tab button is disabled, and a disabled
    /// button refuses a selection made by the viewer too
    /// (LLTabContainer::setTab, indra/llui/lltabcontainer.cpp), so a request
    /// for the list keeps the tab shown before; the editor's list of items
    /// to add never opens.
    fn follow_showinv(&mut self, hidden: bool) {
        let started = hidden && !self.showinv;
        self.showinv = hidden;
        if hidden {
            if started {
                self.editing = false;
            }
            if self.tab == 1 {
                self.tab = if started || self.showinv_tab == 1 { 2 } else { self.showinv_tab };
            }
            self.adding = false;
        }
        self.showinv_tab = self.tab;
    }

    /// Scrolls the gallery or the list to the current outfit and selects
    /// it, after clearing a filter that hides it; from the worn tab, in the
    /// gallery. An Aurora addition (#971): the Legacy Viewer only marks the
    /// current outfit in bold (LLOutfitsList::onHighlightBaseOutfit), which a
    /// wardrobe of thousands of outfits leaves to be scrolled to by hand.
    pub fn locate_current(&mut self, inv: &crate::world::inventory::Inventory) {
        let Some(id) = locatable(inv) else {
            return;
        };
        if self.tab >= 2 {
            self.tab = 0;
        }
        self.editing = false;
        self.adding = false;
        self.open_groups_of(inv, id);
        if !self.shown_outfits(inv).contains(&id) {
            self.search.clear();
        }
        self.outfit_selection.single(id);
        self.clear_items();
        self.locate = Some(id);
        self.locate_frames = LOCATE_FRAMES;
        self.flash = None;
    }

    /// Scrolls to `rect` when it is the outfit to locate, and starts its
    /// flash. The rows out of sight are not laid out but given a measured
    /// height: while a window opens, its scroll bar narrows the tiles by a
    /// point, which over hundreds of rows moves the outfit by a whole row.
    /// It is brought back for `LOCATE_FRAMES` frames, at once (a jump to the
    /// same place is idempotent), until the layout has settled; the sizing
    /// pass of an opening window is skipped.
    fn reveal_located(&mut self, ui: &egui::Ui, id: Uuid, rect: egui::Rect, align: egui::Align) {
        if self.locate != Some(id) || ui.is_sizing_pass() {
            return;
        }
        ui.scroll_to_rect_animation(rect, Some(align), egui::style::ScrollAnimation::none());
        self.locate_frames = self.locate_frames.saturating_sub(1);
        if self.locate_frames == 0 {
            self.locate = None;
        }
        // "Reduce animations" keeps the selection alone
        if self.flash.is_none() && ui.style().animation_time > 0.0 {
            self.flash = Some((id, ui.input(|i| i.time)));
        }
    }

    /// How lit the located outfit `id` still is: 1 when it came into view,
    /// down to 0 after `FLASH_SECONDS`.
    fn flash(&mut self, ui: &egui::Ui, id: Uuid) -> f32 {
        let Some((flashed, start)) = self.flash else {
            return 0.0;
        };
        if flashed != id {
            return 0.0;
        }
        let t = ((ui.input(|i| i.time) - start) / FLASH_SECONDS) as f32;
        if t >= 1.0 {
            self.flash = None;
            return 0.0;
        }
        ui.ctx().request_repaint();
        1.0 - t.max(0.0)
    }

    fn select_outfit(&mut self, response: &egui::Response, id: Uuid, outfits: &[Uuid]) {
        if response.clicked() || response.secondary_clicked() {
            clipboard::request_focus(&response.ctx);
            self.outfit_selection
                .click(id, outfits, response.ctx.input(|i| i.modifiers), response.secondary_clicked());
            self.clear_items();
        }
    }

    fn clear_items(&mut self) {
        self.selected_item = None;
        self.item_scope = None;
    }

    /// A click on the item `id` of the list `scope`, its rows in `order`: a
    /// click in another list starts a new selection there.
    fn select_item(&mut self, response: &egui::Response, scope: Uuid, id: Uuid, order: &[Uuid]) {
        if !(response.clicked() || response.secondary_clicked()) {
            return;
        }
        clipboard::request_focus(&response.ctx);
        if self.item_scope != Some(scope) {
            self.item_selection = selection::Selection::default();
            self.item_scope = Some(scope);
        }
        self.selected_item = None;
        self.item_selection
            .click(id, order, response.ctx.input(|i| i.modifiers), response.secondary_clicked());
    }

    fn item_selected(&self, scope: Uuid, id: Uuid) -> bool {
        self.item_scope == Some(scope) && self.item_selection.contains(id)
    }

    /// What a menu opened on `id` acts on: the selection of its list in
    /// `order` when the row is part of it, the row alone otherwise.
    fn selected_items(&self, scope: Uuid, id: Uuid, order: &[Uuid]) -> Vec<Uuid> {
        if self.item_selected(scope, id) {
            self.item_selection.ordered(order)
        } else {
            vec![id]
        }
    }

    /// Drops from the selection of `scope` the rows no longer listed.
    fn retain_items(&mut self, scope: Uuid, order: &[Uuid]) {
        if self.item_scope == Some(scope) {
            self.item_selection.retain(order);
        }
    }

    fn wear_selection(&self, outfits: &[Uuid], append: bool) -> Action {
        let folders = self.outfit_selection.ordered(outfits);
        if let [id] = folders.as_slice() {
            Action::Wear(*id, append)
        } else {
            Action::WearOutfits { folders, append }
        }
    }

    fn selection_info(&mut self, inv: &crate::world::inventory::Inventory, ids: Vec<Uuid>) -> (usize, bool) {
        self.stamps.update(inv);
        let stamp = self.stamps.outfits();
        if let Some(info) = &self.selection_info
            && info.stamp == stamp
            && info.ids == ids
        {
            return (info.items, info.ready);
        }
        let mut items = HashSet::new();
        let mut ready = !ids.is_empty();
        let mut skipped = false;
        for id in &ids {
            ready &= model::loaded(inv, *id);
            for link in model::folder_links(inv, *id).into_iter().filter(|link| !link.folder) {
                if inv.broken(&link.target) {
                    continue;
                }
                if inv.can_skip_wear_original(&link.target) {
                    skipped = true;
                    continue;
                }
                ready &= inv.items.contains_key(&link.target);
                items.insert(link.target);
            }
        }
        let count = items.len();
        ready &= !skipped || count > 0;
        self.selection_info = Some(SelectionInfo {
            stamp,
            ids,
            items: count,
            ready,
        });
        (count, ready)
    }

    pub fn demo_multiselection(&mut self) {
        let outfits = [Uuid::from_u128(703), Uuid::from_u128(704)];
        self.outfit_selection.single(outfits[0]);
        self.outfit_selection.click(outfits[1], &outfits, egui::Modifiers::CTRL, false);
    }

    /// `AURORA_DEMO_APPEARANCE=multi-items|multi-worn`: two items of the
    /// second outfit, or two worn items, selected together.
    pub fn demo_item_selection(&mut self, inv: &crate::world::inventory::Inventory, worn: bool) {
        let scope = if worn { WORN_SCOPE } else { Uuid::from_u128(704) };
        let folder = if worn { model::cof(inv) } else { Some(scope) };
        let ids: Vec<_> = folder
            .map(|id| model::folder_links(inv, id))
            .unwrap_or_default()
            .into_iter()
            .filter(|l| !l.folder && inv.items.get(&l.target).is_some_and(|it| matches!(it.asset_type, 5 | 6)))
            .map(|l| l.target)
            .take(2)
            .collect();
        self.item_selection = selection::Selection::default();
        self.item_scope = Some(scope);
        for (n, id) in ids.iter().enumerate() {
            let modifiers = if n == 0 { egui::Modifiers::NONE } else { egui::Modifiers::CTRL };
            self.item_selection.click(*id, &ids, modifiers, false);
        }
    }

    pub fn begin_save_as(&mut self, inv: &crate::world::inventory::Inventory) {
        let name = model::base(inv)
            .and_then(|id| inv.folders.get(&id))
            .map(|f| crate::text_validation::new_variant_name_in(aurora_i18n::language(), &f.info.name))
            .unwrap_or_else(|| crate::text_validation::default_name("ui-appearance-new-outfit").into());
        self.save_as = Some(crate::text_validation::generated_name(&name, 63));
        self.select_name = true;
        // beside the outfit it comes from: a variant goes in the same group
        self.save_in = model::base(inv)
            .and_then(|id| inv.folders.get(&id))
            .map(|f| f.info.parent)
            .filter(|parent| crate::world::outfit_folders::container(inv, *parent));
    }

    /// Keeps the outfits loaded and asks for the originals their links
    /// point to. The folders are asked for at every frame (a cheap check of
    /// their state, which a refresh resets); their links are walked again
    /// only when the inventory changed, and then only those of the folders
    /// whose version or item count moved: a wardrobe of thousands of outfits
    /// cost tens of milliseconds a frame when it was walked whole each time.
    pub fn prepare(
        &mut self,
        inv: &mut crate::world::inventory::Inventory,
        agent: Uuid,
        worn: &HashSet<Uuid>,
    ) -> Vec<aurora_net::NetCommand> {
        let filtering_contents = self.tab < 2 && !self.search.trim().is_empty();
        let scope_changed = self.prepared.as_ref().is_none_or(|p| p.filtering_contents != filtering_contents);
        self.stamps.update(inv);
        let stamp = self.stamps.all();
        let changed = scope_changed || self.prepared.as_ref().is_none_or(|p| p.stamp != stamp);
        if changed {
            let folders = model::prepare_folders(inv);
            let mut nested = HashSet::new();
            if filtering_contents {
                for &id in &folders {
                    if inv
                        .folders
                        .get(&id)
                        .is_some_and(|f| f.info.type_default == model::FT_OUTFIT && !f.children.is_empty())
                    {
                        nested.extend(crate::world::outfit_folders::contents_folders(inv, id).skip(1).map(|f| f.info.id));
                    }
                }
                // Newly discovered descendants are queued once. A failed read can be retried
                // when the user starts another search or refreshes the inventory.
                use crate::world::inventory::FetchState;
                for id in &nested {
                    if inv
                        .folders
                        .get(id)
                        .is_some_and(|f| f.state == FetchState::Unknown || (scope_changed && f.state == FetchState::Failed))
                    {
                        inv.request(*id);
                    }
                }
            }
            // a folder whose links and their originals did not change keeps
            // its targets: wearing one item no longer walks every outfit
            let mut known = self.prepared.take().map(|p| p.missing).unwrap_or_default();
            let mut missing = HashMap::with_capacity(folders.len() + nested.len());
            for id in folders.iter().chain(&nested) {
                let key = self.stamps.folder(*id);
                let targets = match known.remove(id) {
                    Some((was, targets)) if was == key && key != (None, None) => targets,
                    _ => model::missing_targets(inv, *id).collect(),
                };
                missing.insert(*id, (key, targets));
            }
            self.prepared = Some(Prepared {
                stamp,
                filtering_contents,
                folders,
                missing,
            });
        }
        let Some(prepared) = &self.prepared else {
            return Vec::new();
        };
        for id in &prepared.folders {
            inv.request(*id);
        }
        let mut missing: HashSet<_> = worn.iter().filter(|id| !inv.items.contains_key(id)).copied().collect();
        // links walked at an earlier change were asked for then
        // (`requested_items`), unless a refresh forgot them
        if changed {
            missing.extend(
                prepared
                    .missing
                    .values()
                    .flat_map(|(_, targets)| targets)
                    .filter(|id| !inv.items.contains_key(id)),
            );
        }
        missing.retain(|id| !inv.broken(id) && !inv.read_exhausted(id));
        for id in &missing {
            if inv.take_item_retry(id) {
                self.requested_items.remove(id);
            }
        }
        self.filter_requests(model::fetch_items(missing, agent))
    }

    /// The outfits shown, in display order: those of My Outfits and of its
    /// groups matching the filter, without those of closed groups.
    fn shown_outfits(&mut self, inv: &crate::world::inventory::Inventory) -> Vec<Uuid> {
        self.shown(inv).outfits.clone()
    }

    /// The groups and outfits shown (`world/outfit_folders.rs::tree`),
    /// built again only when the inventory, the filter, the order or a
    /// group's open state changed. A filter shows every group open.
    fn shown(&mut self, inv: &crate::world::inventory::Inventory) -> &Shown {
        use crate::world::outfit_folders::{Order, tree};
        // the gallery shows a group's section before its subgroups'
        let order = if self.tab == 0 { Order::Gallery } else { Order::List };
        let showcase = self.showcase && self.tab == 0;
        self.stamps.update(inv);
        let stamp = self.stamps.outfits();
        let fresh = self.shown.as_ref().is_some_and(|shown| {
            shown.stamp == stamp
                && shown.search == self.search
                && shown.sort == self.sort
                && shown.closed == self.closed_version
                && shown.order == order
                && shown.showcase == showcase
        });
        if !fresh {
            let needle = self.search.trim().to_lowercase();
            let tree = tree(inv, &needle, self.sort, order);
            let total = tree.iter().filter(|e| !e.group).count();
            let mut entries = Vec::with_capacity(tree.len());
            let mut hidden_below = None;
            for entry in tree {
                if hidden_below.is_some_and(|depth| entry.depth > depth) {
                    continue;
                }
                hidden_below =
                    (entry.group && !showcase && needle.is_empty() && self.closed_groups.contains(&entry.id)).then_some(entry.depth);
                entries.push(entry);
            }
            let outfits: Vec<_> = entries.iter().filter(|e| !e.group).map(|e| e.id).collect();
            self.outfit_selection.retain(&outfits);
            self.shown = Some(Shown {
                stamp,
                search: self.search.clone(),
                sort: self.sort,
                closed: self.closed_version,
                order,
                showcase,
                entries,
                outfits,
                total,
            });
        }
        self.shown.as_ref().expect("built above")
    }

    /// Whether a group shows open: always while filtering.
    fn group_open(&self, id: Uuid) -> bool {
        !self.search.trim().is_empty() || !self.closed_groups.contains(&id)
    }

    pub fn prepare_contents(
        &mut self,
        inv: &mut crate::world::inventory::Inventory,
        agent: Uuid,
        folder: Uuid,
    ) -> Vec<aurora_net::NetCommand> {
        self.filter_requests(model::prepare_contents(inv, agent, folder))
    }

    fn filter_requests(&mut self, commands: Vec<aurora_net::NetCommand>) -> Vec<aurora_net::NetCommand> {
        commands
            .into_iter()
            .filter_map(|cmd| {
                if let aurora_net::NetCommand::FetchItems { items, owner } = cmd {
                    let items: Vec<_> = items.into_iter().filter(|id| self.requested_items.insert(*id)).collect();
                    (!items.is_empty()).then_some(aurora_net::NetCommand::FetchItems { items, owner })
                } else {
                    Some(cmd)
                }
            })
            .collect()
    }

    /// A cached folder is current while its version is: a picture set from
    /// another viewer can leave it without one. My Outfits and its groups
    /// are read again once per session, one AIS read each that gives the
    /// pictures of the outfits it holds (#2716). A read under way will do,
    /// and one held for the cache would find the folder restored: wait for it.
    fn read_pictures(&mut self, world: &mut World) {
        use crate::world::inventory::FetchState;
        if self.pictures_read == Some(world.agent_id) || world.inventory.requests_held() {
            return;
        }
        let Some(my) = model::system_folder(&world.inventory, model::FT_MY_OUTFITS) else {
            return;
        };
        self.pictures_read = Some(world.agent_id);
        let inv = &mut world.inventory;
        let groups: Vec<Uuid> = crate::world::outfit_folders::folders(inv)
            .into_iter()
            .filter(|id| crate::world::outfit_folders::is_group(inv, *id))
            .collect();
        for id in std::iter::once(my).chain(groups) {
            if let Some(folder) = inv.folders.get_mut(&id)
                && folder.state == FetchState::Fetched
            {
                folder.state = FetchState::Unknown;
                inv.request(id);
            }
        }
    }

    /// The picture of an outfit in the gallery: its thumbnail, else the one
    /// `outfit_image` finds inside, which walks the outfit's folders: kept
    /// until the inventory changes, so that a frame only looks it up.
    fn outfit_picture(&mut self, inv: &crate::world::inventory::Inventory, outfit: Uuid) -> Uuid {
        let Some(folder) = inv.folders.get(&outfit) else {
            return Uuid::nil();
        };
        if !folder.info.thumbnail.is_nil() {
            return folder.info.thumbnail;
        }
        self.stamps.update(inv);
        let stamp = self.stamps.outfits();
        let (seen, found) = &mut self.fallback_pictures;
        if *seen != stamp {
            *seen = stamp;
            found.clear();
        }
        // an outfit outside My Outfits is not followed by the stamps: it is
        // walked again at every change of the inventory
        let key = (self.stamps.folder(outfit) == (None, None)).then_some(inv.generation);
        match found.get(&outfit) {
            Some((was, picture)) if *was == key => *picture,
            _ => {
                let picture = model::outfit_image(inv, outfit);
                found.insert(outfit, (key, picture));
                picture
            }
        }
    }

    pub fn refresh(&mut self, inv: &mut crate::world::inventory::Inventory) {
        self.requested_items.clear();
        self.prepared = None;
        self.selection_info = None;
        use crate::world::inventory::FetchState;
        let folders = [model::cof(inv), model::system_folder(inv, model::FT_MY_OUTFITS), model::base(inv)];
        // (a read in flight, or a failure the background retry owns, keeps
        // its owner; the three folders below are read back instead)
        let retrying = &inv.retrying_folders;
        for f in inv.folders.values_mut().filter(|f| {
            matches!(f.info.type_default, 46..=48)
                && (f.state == FetchState::Fetched || (f.state == FetchState::Failed && !retrying.contains(&f.info.id)))
                && !folders.contains(&Some(f.info.id))
        }) {
            f.state = FetchState::Unknown;
        }
        // asked again right away: with this window closed nothing else
        // would, and every outfit change would wait for them
        let now = std::time::Instant::now();
        for id in folders.into_iter().flatten() {
            inv.request_readback(id, now);
        }
    }

    /// An outfit change refused because the outfit is not loaded (a fetch
    /// lost while the agent changed region): what it needs is asked again,
    /// the link targets included, so that the next try goes through even
    /// with this window closed.
    pub fn reload(
        &mut self,
        inv: &mut crate::world::inventory::Inventory,
        agent: Uuid,
        worn: &HashSet<Uuid>,
    ) -> Vec<aurora_net::NetCommand> {
        self.requested_items.clear();
        self.prepared = None;
        for id in model::prepare_folders(inv) {
            inv.retry(id);
        }
        self.prepare(inv, agent, worn)
    }
}

/// How long the outfit brought into view by `locate_current` stays lit.
const FLASH_SECONDS: f64 = 1.6;

/// How many frames `locate_current` keeps the outfit in view while the
/// layout settles (`AppearanceUi::reveal_located`).
const LOCATE_FRAMES: u8 = 12;

/// The `item_scope` of the worn items' list; an outfit's is its folder.
const WORN_SCOPE: Uuid = Uuid::nil();

/// The current outfit when the gallery and the list can show it: an
/// outfit of My Outfits or of one of its groups, as `shown_outfits` lists them.
fn locatable(inv: &crate::world::inventory::Inventory) -> Option<Uuid> {
    model::base(inv).filter(|id| crate::world::outfit_folders::in_my_outfits(inv, *id))
}

fn icon(ui: &mut egui::Ui, name: &str, size: f32, color: egui::Color32) {
    if let Some(t) = icons::global(name) {
        ui.add(egui::Image::new(&t).fit_to_exact_size(Vec2::splat(size)).tint(color));
    } else {
        ui.add_space(size);
    }
}

fn icon_button(ui: &mut egui::Ui, p: &Palette, name: &str, tip: &str) -> egui::Response {
    let button = if let Some(t) = icons::global(name) {
        egui::Button::image(egui::Image::new(&t).fit_to_exact_size(Vec2::splat(16.0)).tint(p.ink))
    } else {
        egui::Button::new("·")
    };
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = Vec2::splat(4.0);
        ui.add_sized(Vec2::splat(28.0), button.fill(p.raised))
    })
    .inner
    .on_hover_text(tip)
}

fn icon_menu(ui: &mut egui::Ui, p: &Palette, name: &str, tip: &str, body: impl FnOnce(&mut egui::Ui)) {
    let response = icon_button(ui, p, name, tip);
    if name == "settings-filled"
        && ui
            .ctx()
            .data_mut(|data| data.remove_temp::<bool>(egui::Id::unique("appearance_xml_demo")))
            .unwrap_or(false)
    {
        egui::Popup::open_id(ui.ctx(), egui::Popup::default_response_id(&response));
    }

    menu::dropdown(&response, p, egui::PopupCloseBehavior::CloseOnClick, body);
}

/// Pulls what follows a row (an item, a closed outfit header) up to the
/// inventory's row pitch. The list's spacing itself stays: the rows'
/// context menus inherit it.
fn row_gap(ui: &mut egui::Ui) {
    ui.add_space(1.0 - ui.spacing().item_spacing.y);
}

fn row(ui: &mut egui::Ui, p: &Palette, it: &InvItem, desc: &str, selected: bool, worn: Option<&str>) -> egui::Response {
    sensed_row(ui, p, it, desc, selected, worn, egui::Sense::click(), None)
}

/// `row`, dragged as well with `Sense::click_and_drag` (a clothing layer),
/// its tooltip ending with `hint`.
#[allow(clippy::too_many_arguments)]
fn sensed_row(
    ui: &mut egui::Ui,
    p: &Palette,
    it: &InvItem,
    desc: &str,
    selected: bool,
    worn: Option<&str>,
    sense: egui::Sense,
    hint: Option<&str>,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), super::inventory::AURORA_ROW_HEIGHT), sense);
    if selected || response.hovered() {
        ui.painter().rect_filled(
            rect,
            ui.visuals().window_corner_radius,
            if selected { p.violet.gamma_multiply(0.25) } else { p.raised },
        );
    }
    let name = super::inventory::item_icon(it.asset_type, it.inv_type, it.flags);
    let color = super::inventory::item_icon_color(it.asset_type, it.inv_type, p);
    if let Some(t) = icons::global(name) {
        ui.painter().image(
            t.id(),
            egui::Rect::from_center_size(egui::pos2(rect.left() + 11.0, rect.center().y), Vec2::splat(16.0)),
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            color,
        );
    }
    let text = if desc.is_empty() {
        it.name.clone()
    } else {
        format!("{} {desc}", it.name)
    };
    // The worn tag follows the name, as in the inventory's rows.
    let tag_width = worn.map_or(0.0, |label| widgets::row_tag_width(ui, label) + 6.0);
    let font_id = egui::FontId::proportional(12.0);
    let format = if worn.is_some() {
        widgets::bold_format(ui, font_id, p.ink)
    } else {
        egui::TextFormat::simple(font_id, p.ink)
    };
    let mut job = egui::text::LayoutJob::single_section(text.clone(), format);
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - 30.0 - tag_width).max(20.0));
    let galley = ui.painter().layout_job(job);
    let name_end = rect.left() + 25.0 + galley.size().x;
    let text_rect = egui::Rect::from_min_max(egui::pos2(rect.left() + 25.0, rect.top()), rect.right_bottom());
    let painter = ui.painter().with_clip_rect(text_rect);
    let pos = egui::pos2(rect.left() + 25.0, rect.center().y - galley.size().y * 0.5);
    if worn.is_some()
        && let Some(offset) = widgets::faux_bold_offset(ui)
    {
        painter.galley(pos + offset, galley.clone(), p.ink);
    }
    painter.galley(pos, galley, p.ink);
    if let Some(label) = worn {
        widgets::paint_row_tag(ui, p, label, true, name_end + 6.0, rect.center().y);
    }
    let tip = match worn {
        Some(label) => format!("{text} ({label})"),
        None => text,
    };
    response.on_hover_text(match hint {
        Some(hint) => format!("{tip}\n{hint}"),
        None => tip,
    })
}

/// A wearable type worn by nothing, at the pitch, icon and text place of
/// `row` (the dummy items of LLCOFWearables::addClothingTypesDummies).
fn not_worn_row(ui: &mut egui::Ui, p: &Palette, icon_name: &str, text: &str) {
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), super::inventory::AURORA_ROW_HEIGHT),
        egui::Sense::hover(),
    );
    if let Some(t) = icons::global(icon_name) {
        ui.painter().image(
            t.id(),
            egui::Rect::from_center_size(egui::pos2(rect.left() + 11.0, rect.center().y), Vec2::splat(16.0)),
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
            p.muted_dim,
        );
    }
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat::simple(egui::FontId::proportional(12.0), p.muted_dim),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((rect.width() - 30.0).max(20.0));
    let galley = ui.painter().layout_job(job);
    let pos = egui::pos2(rect.left() + 25.0, rect.center().y - galley.size().y * 0.5);
    ui.painter().galley(pos, galley, p.muted_dim);
}

/// LLWearingContextMenu (llpanelwearing.cpp, menu_wearing_tab.xml) on the
/// worn `selected` items: Touch, Edit and Show original need one (Touch and
/// Edit stay greyed for several, Show original is hidden); Take off / Detach
/// and the favorites take them all. In the outfit editor (`edit`) the
/// rows keep the COF menus' entries (menu_cof_attachment.xml,
/// menu_cof_clothing.xml, menu_cof_body_part.xml): Touch / Edit and Take off
/// / Detach only.
#[allow(clippy::too_many_arguments)]
fn item_menu(
    response: &egui::Response,
    p: &Palette,
    world: &World,
    st: &mut AppearanceUi,
    locks: &crate::world::rlva::WearLocks,
    selected: &[Uuid],
    actions: &mut Vec<Action>,
    edit: bool,
) {
    let inv = &world.inventory;
    menu::context_menu(response, p, |ui| {
        let items: Vec<&InvItem> = selected.iter().filter_map(|id| inv.items.get(id)).collect();
        items::worn_touch_edit_menu(ui, p, world, &items);
        items::remove_item(ui, p, &items, locks, aurora_i18n::tr!("common-remove"), actions);
        if edit {
            return;
        }
        items::favorites_menu(ui, p, st, &items, actions);
        menu::separator(ui, p);
        // Show original: disabled by RLV.EnableIfNot(showinv)
        if let [it] = items.as_slice()
            && menu::item_if(
                ui,
                p,
                "external-link-filled",
                aurora_i18n::tr!("ui-appearance-items-show-original"),
                !world.rlva.has("showinv"),
            )
        {
            actions.push(Action::ShowOriginal(it.id));
        }
        if !st.editing && menu::item(ui, p, "pencil-filled", aurora_i18n::tr!("ui-context-edit-outfit")) {
            st.editing = true;
        }
    });
}

/// The heading of a gallery section: a group's path ("Beach › Night"),
/// or, with no `group`, the outfits outside any group.
fn gallery_heading(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    st: &mut AppearanceUi,
    group: Option<Uuid>,
    count: usize,
    actions: &mut Vec<Action>,
) {
    let inv = &world.inventory;
    let title = group.map_or_else(
        || aurora_i18n::tr!("ui-appearance-folders-other").to_string(),
        |id| crate::world::outfit_folders::path(inv, id),
    );
    let open = group.map(|id| st.group_open(id));
    let response = folders::header(ui, p, &title, count, open, 0);
    ui.add_space(4.0);
    match group {
        Some(id) => {
            if response.clicked() && st.search.trim().is_empty() {
                st.toggle_group(id);
            }
            folders::group_menu(&response, p, world, st, id, actions);
        }
        None => {
            menu::context_menu(&response, p, |ui| folders::new_folder_item(ui, p, inv, st));
        }
    }
}

/// The gallery: the outfits by section once My Outfits has groups. A
/// group's section comes when its own outfits do; a closed or empty group
/// shows its heading alone, to be opened or used.
#[allow(clippy::too_many_arguments)]
fn gallery(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    st: &mut AppearanceUi,
    entries: &[Entry],
    outfits: &[Uuid],
    current: Option<Uuid>,
    actions: &mut Vec<Action>,
    images: &HashMap<Uuid, egui::TextureHandle>,
    list_width: f32,
) {
    // the columns follow the list's width, not what its scroll bar leaves:
    // the bar's strip must not drop a column
    let columns = if list_width >= 540.0 { 3 } else { 2 };
    let width = card_width(list_width, ui.spacing().scroll.allocated_width(), ui.available_width(), columns);
    // Only the rows in sight are laid out (with their thumbnails asked
    // for); the others leave their height: that of the first row, drawn at
    // every frame to measure it, give or take what a row measured when last
    // drawn (a taller font in a name).
    st.rows.check(ui);
    let view = ui.clip_rect();
    let grouped = entries.iter().any(|e| e.group);
    let mut pitch = None;
    let mut section: Option<Option<Uuid>> = None;
    let mut at = 0;
    while at < entries.len() {
        let entry = entries[at];
        if entry.group {
            let open = st.group_open(entry.id);
            if !open || entry.outfits == 0 {
                gallery_heading(ui, p, world, st, Some(entry.id), entry.outfits, actions);
                section = Some(Some(entry.id));
                if open {
                    ui.label(
                        RichText::new(aurora_i18n::tr!("ui-appearance-folders-empty"))
                            .size(12.0)
                            .color(p.muted),
                    );
                    ui.add_space(8.0);
                }
            }
            at += 1;
            continue;
        }
        // the outfits of one folder follow one another, after its groups
        let end = at + entries[at..].iter().take_while(|e| !e.group && e.depth == entry.depth).count();
        let folder = (entry.depth > 0)
            .then(|| world.inventory.folders.get(&entry.id).map(|f| f.info.parent))
            .flatten();
        if grouped && section != Some(folder) {
            gallery_heading(ui, p, world, st, folder, end - at, actions);
            section = Some(folder);
        }
        let run: Vec<Uuid> = entries[at..end].iter().map(|e| e.id).collect();
        at = end;
        for pair in run.chunks(columns) {
            if let Some(pitch) = pitch {
                let height = pitch + st.rows.gallery.get(&pair[0]).copied().unwrap_or(0.0);
                let located = st.locate.is_some_and(|id| pair.contains(&id))
                    || (widgets::search_cleared(ui) && st.outfit_selection.focus.is_some_and(|id| pair.contains(&id)));
                if !located && !in_sight(ui.cursor().top(), height, view) {
                    skip_row(ui, height);
                    continue;
                }
            }
            let top = ui.cursor().top();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                for id in pair {
                    let Some(folder) = world.inventory.folders.get(id) else {
                        continue;
                    };
                    ui.vertical(|ui| {
                        ui.set_width(width);
                        let (rect, response) = ui.allocate_exact_size(Vec2::new(width, width * 0.88), egui::Sense::click());
                        st.select_outfit(&response, *id, outfits);
                        let selected = st.outfit_selection.contains(*id);
                        widgets::reveal_search_selection(ui, &response, st.outfit_selection.focus == Some(*id));
                        ui.painter().rect_filled(rect, ui.visuals().window_corner_radius, p.field);
                        ui.painter().rect_stroke(
                            rect,
                            ui.visuals().window_corner_radius,
                            egui::Stroke::new(1.0, if selected { p.violet } else { p.raised }),
                            egui::StrokeKind::Inside,
                        );
                        let image = st.outfit_picture(&world.inventory, *id);
                        if !image.is_nil() {
                            st.wanted_images.insert(image);
                        }
                        if let Some(t) = images.get(&image) {
                            let (image_rect, uv) = preview_rects(rect.shrink(3.0), t.size_vec2(), st.fill_previews);
                            ui.painter().image(t.id(), image_rect, uv, widgets::PICTURE_TINT);
                        } else if let Some(t) = icons::global("hanger-2-filled") {
                            ui.painter().image(
                                t.id(),
                                egui::Rect::from_center_size(rect.center(), Vec2::splat(width * 0.55)),
                                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                                p.violet_light,
                            );
                        }
                        st.reveal_located(ui, *id, rect, egui::Align::Center);
                        let flash = st.flash(ui, *id);
                        if flash > 0.0 {
                            let radius = ui.visuals().window_corner_radius;
                            ui.painter().rect_filled(rect, radius, p.violet.gamma_multiply(0.3 * flash));
                            ui.painter().rect_stroke(
                                rect,
                                radius,
                                egui::Stroke::new(2.0, p.violet_light.gamma_multiply(flash)),
                                egui::StrokeKind::Inside,
                            );
                        }
                        if response.double_clicked() && !ui.input(|i| i.modifiers.any()) {
                            st.open_outfit(*id);
                        }
                        gallery::context_menu(&response, p, world, st, *id, actions, true);
                        let current = current == Some(*id);
                        let color = if current { p.violet_light } else { p.ink };
                        let font_id = egui::FontId::proportional(12.0);
                        let galley = outfit_label(ui, &folder.info.name, current, font_id.clone(), color, width);
                        let response = ui.add(egui::Label::new(galley.clone()));
                        if current && ui.is_rect_visible(response.rect) {
                            if let Some(offset) = widgets::faux_bold_offset(ui) {
                                let name = egui::WidgetText::from(RichText::new(&folder.info.name).font(font_id).color(color)).into_galley(
                                    ui,
                                    Some(egui::TextWrapMode::Truncate),
                                    galley.size().x,
                                    egui::TextStyle::Body,
                                );
                                let clip = response.rect.intersect(ui.clip_rect());
                                ui.painter().with_clip_rect(clip).galley(response.rect.min + offset, name, color);
                            }
                            worn_tag(ui, p, response.rect.left() + galley.size().x, response.rect.center().y);
                        }
                    });
                }
            });
            ui.add_space(12.0);
            let height = ui.cursor().top() - top;
            let first = *pitch.get_or_insert(height);
            st.rows.gallery.insert(pair[0], height - first);
        }
    }
}

/// `AURORA_OUTFIT_GALLERY=classic|showcase`: the outfit gallery's style for
/// this launch, without touching the shared setting (docs/TESTING.md).
pub fn classic_gallery_override() -> Option<bool> {
    static STYLE: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *STYLE.get_or_init(|| match std::env::var("AURORA_OUTFIT_GALLERY").as_deref() {
        Ok("classic") => Some(true),
        Ok("showcase") => Some(false),
        _ => None,
    })
}

/// The width of a gallery card: the list's width less the scroll bar's
/// strip, whether the bar shows or not. Measured from what the bar leaves,
/// the cards grew when it hid and shrank when it showed, and a gallery
/// about one view tall made it hide and show at every frame, the cards
/// shaking (#6727). `available` only caps it, for a list narrower still.
fn card_width(list_width: f32, bar_strip: f32, available: f32, columns: usize) -> f32 {
    let row = (list_width - bar_strip).min(available);
    ((row - 10.0 * (columns - 1) as f32) / columns as f32).max(90.0)
}

/// Fit keeps the whole image; Fill crops its UVs around the centre, keeping
/// its aspect ratio and all geometry inside the frame. This optional crop
/// is an Aurora extension to LLOutfitGalleryItem::draw (lloutfitgallery.cpp).
fn preview_rects(frame: egui::Rect, size: Vec2, fill: bool) -> (egui::Rect, egui::Rect) {
    let scale = frame.size() / size;
    if fill {
        let visible = if scale.x < scale.y {
            Vec2::new(scale.x / scale.y, 1.0)
        } else {
            Vec2::new(1.0, scale.y / scale.x)
        };
        (frame, egui::Rect::from_center_size(egui::pos2(0.5, 0.5), visible))
    } else {
        (
            egui::Rect::from_center_size(frame.center(), size * scale.min_elem()),
            egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        )
    }
}

/// Whether a row of `pitch` points starting at `top` is in sight of the
/// list's viewport `view`, give or take a row.
fn in_sight(top: f32, pitch: f32, view: egui::Rect) -> bool {
    top + 2.0 * pitch >= view.top() && top - pitch <= view.bottom()
}

/// Leaves the room of a row that is not drawn, and the one automatic id
/// its child `Ui` would have taken, so that the rows drawn after it keep
/// the ids (hover, clicks, open menus) they have when every row is drawn.
fn skip_row(ui: &mut egui::Ui, pitch: f32) {
    ui.add_space(pitch);
    ui.skip_ahead_auto_ids(1);
}

/// The room between an outfit's name and its worn tag.
const WORN_TAG_GAP: f32 = 6.0;

/// An outfit's name on one line, cut short within `width`.
/// LLOutfitsList::onHighlightBaseOutfit marks the current title BOLD; it
/// leaves room for its worn tag (`worn_tag`), the tag of the worn items.
fn outfit_label(
    ui: &egui::Ui,
    name: &str,
    current: bool,
    font_id: egui::FontId,
    color: egui::Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::single_section(name.to_owned(), egui::TextFormat::simple(font_id, color));
    let mut room = 0.0;
    if current {
        if let Some(section) = job.sections.first_mut() {
            widgets::embolden(ui, &mut section.format);
        }
        room = WORN_TAG_GAP + widgets::row_tag_width(ui, aurora_i18n::tr!("ui-appearance-worn"));
    }
    job.wrap = egui::text::TextWrapping::truncate_at_width((width - room).max(1.0));
    ui.painter().layout_job(job)
}

/// The worn tag after the current outfit's name, which ends at `name_end`.
fn worn_tag(ui: &egui::Ui, p: &Palette, name_end: f32, center_y: f32) {
    widgets::paint_row_tag(
        ui,
        p,
        aurora_i18n::tr!("ui-appearance-worn"),
        true,
        name_end + WORN_TAG_GAP,
        center_y,
    );
}

/// A group's header in the list: a click opens or closes it, a right click
/// opens its menu.
fn list_group(ui: &mut egui::Ui, p: &Palette, world: &World, st: &mut AppearanceUi, entry: &Entry, actions: &mut Vec<Action>) {
    let Some(f) = world.inventory.folders.get(&entry.id) else {
        return;
    };
    let response = folders::header(ui, p, &f.info.name, entry.outfits, Some(st.group_open(entry.id)), entry.depth);
    row_gap(ui);
    if response.clicked() && st.search.trim().is_empty() {
        st.toggle_group(entry.id);
    }
    folders::group_menu(&response, p, world, st, entry.id, actions);
}

#[allow(clippy::too_many_arguments)]
fn outfit_list(
    ui: &mut egui::Ui,
    p: &Palette,
    world: &World,
    st: &mut AppearanceUi,
    entries: &[Entry],
    outfits: &[Uuid],
    current: Option<Uuid>,
    actions: &mut Vec<Action>,
) {
    let worn = items::worn_labels(world);
    // Only the headers in sight are laid out; a closed one out of sight
    // leaves the height it had when last drawn. An open one (known from the
    // last frame), the focused one (open by default) and the one to reveal
    // are always drawn. The first frame draws every header, to learn which
    // ones are open and their heights, again after a zoom or text size change.
    let view = ui.clip_rect();
    let remeasure = st.rows.check(ui);
    let known_open = st.list_open.take().filter(|_| !remeasure);
    let mut open_now = HashSet::new();
    for entry in entries {
        if entry.group {
            list_group(ui, p, world, st, entry, actions);
            continue;
        }
        let id = &entry.id;
        let Some(f) = world.inventory.folders.get(id) else {
            continue;
        };
        if let Some(known_open) = &known_open
            && !known_open.contains(id)
            && st.outfit_selection.focus != Some(*id)
            && st.reveal_outfit != Some(*id)
            && st.locate != Some(*id)
            && let Some(height) = st.rows.list.get(id).copied().or(st.rows.list_typical)
            && !in_sight(ui.cursor().top(), height, view)
        {
            skip_row(ui, height);
            continue;
        }
        let top = ui.cursor().top();
        // an outfit of a group stands below its header; every outfit row is
        // one child `Ui`, the one automatic id `skip_row` leaves
        let mut room = ui.available_rect_before_wrap();
        room.min.x += folders::indent(entry.depth, ui.spacing().indent, room.width());
        let open = ui
            .scope_builder(egui::UiBuilder::new().max_rect(room), |ui| {
                let is_current = current == Some(*id);
                let font_id = egui::TextStyle::Button.resolve(ui.style());
                // the header's own room for its title: past the caret, 4 px short of the end
                let width = ui.available_width() - ui.spacing().indent - 4.0;
                let galley = outfit_label(ui, &f.info.name, is_current, font_id.clone(), p.ink, width);
                let reveal = st.reveal_outfit == Some(*id);
                let default_open = st.outfit_selection.focus == Some(*id);
                let forced = reveal.then_some(true).or_else(|| {
                    // Modifier selection must leave the accordion's open state alone.
                    ui.input(|i| i.modifiers.shift || i.modifiers.ctrl || i.modifiers.command)
                        .then(|| known_open.as_ref().is_some_and(|open| open.contains(id)))
                });
                let highlight = ui.painter().add(egui::Shape::Noop);
                // The headers take the inventory's row height; their body keeps the
                // window's own sizes (buttons, labels).
                let interact = ui.spacing().interact_size.y;
                ui.spacing_mut().interact_size.y = super::inventory::AURORA_ROW_HEIGHT;
                let response = widgets::collapsing_forced(ui, p, ("outfit", id), galley.clone(), default_open, forced, |ui| {
                    ui.spacing_mut().interact_size.y = interact;
                    // The header selects, like the Legacy Viewer's accordion tab
                    // (LLOutfitsList); the body opens on what to do with the
                    // outfit, replacing first, as its Wear button does
                    // (LLPanelOutfitsInventory::onWearButtonClick, "replaceoutfit").
                    ui.horizontal_wrapped(|ui| {
                        use widgets::{ActionKind, action_button};
                        let size = Vec2::new(0.0, 24.0);
                        for (icon, label, kind, append) in [
                            (
                                "shirt-filled",
                                aurora_i18n::tr!("ui-appearance-gallery-replace-your-outfit"),
                                ActionKind::Primary,
                                false,
                            ),
                            ("plus", aurora_i18n::tr!("common-add"), ActionKind::Flat, true),
                        ] {
                            if action_button(ui, p, icon, label, kind, size).clicked() {
                                actions.push(if st.outfit_selection.contains(*id) {
                                    st.wear_selection(outfits, append)
                                } else {
                                    Action::Wear(*id, append)
                                });
                            }
                        }
                    });
                    ui.add_space(2.0);
                    let mut links = model::folder_links(&world.inventory, *id);
                    items::sort_links(&world.inventory, &mut links);
                    let order: Vec<_> = links
                        .iter()
                        .filter(|l| !l.folder && world.inventory.items.contains_key(&l.target))
                        .map(|l| l.target)
                        .collect();
                    st.retain_items(*id, &order);
                    for link in links.iter().filter(|l| !l.folder) {
                        if let Some(it) = world.inventory.items.get(&link.target) {
                            ui.push_id(("outfit_item", id, it.id), |ui| {
                                let response = row(
                                    ui,
                                    p,
                                    it,
                                    "",
                                    st.item_selected(*id, it.id) && st.outfit_selection.focus == Some(*id),
                                    worn.get(&it.id).map(String::as_str),
                                );
                                widgets::reveal_search_selection(
                                    ui,
                                    &response,
                                    st.item_scope == Some(*id) && st.item_selection.focus == Some(it.id),
                                );
                                if response.clicked() || response.secondary_clicked() {
                                    st.outfit_selection.single(*id);
                                }
                                st.select_item(&response, *id, it.id, &order);
                                items::double_click(&response, world, it, worn.contains_key(&it.id), Some(*id), actions);
                                let selected = st.selected_items(*id, it.id, &order);
                                items::context_menu(&response, p, world, st, items::List::Outfit(*id), it, &selected, actions);
                            });
                            row_gap(ui);
                        } else {
                            ui.label(RichText::new(&link.name).size(12.0).color(p.muted));
                        }
                    }
                    if links.is_empty() {
                        ui.label(
                            RichText::new(if model::loaded(&world.inventory, *id) {
                                aurora_i18n::tr!("ui-appearance-empty-outfit")
                            } else {
                                aurora_i18n::tr!("common-loading-2")
                            })
                            .color(p.muted),
                        );
                    }
                });
                ui.spacing_mut().interact_size.y = interact;
                st.select_outfit(&response.header, *id, outfits);
                widgets::reveal_search_selection(
                    ui,
                    &response.header,
                    st.outfit_selection.focus == Some(*id) && !(st.item_scope == Some(*id) && st.item_selection.focus.is_some()),
                );
                st.reveal_located(ui, *id, response.header.rect, egui::Align::Min);
                let flash = st.flash(ui, *id);
                if st.outfit_selection.contains(*id) || flash > 0.0 {
                    ui.painter().set(
                        highlight,
                        egui::Shape::rect_filled(
                            response.header.rect,
                            ui.visuals().window_corner_radius,
                            p.violet.gamma_multiply(0.25 + 0.45 * flash),
                        ),
                    );
                }
                gallery::context_menu(&response.header, p, world, st, *id, actions, false);
                if is_current && ui.is_rect_visible(response.header.rect) {
                    let rect = response.header.rect;
                    let left = rect.left() + ui.spacing().indent;
                    if let Some(offset) = widgets::faux_bold_offset(ui) {
                        let pos = widgets::row_text_origin(ui.painter(), &galley, left, rect.center().y);
                        ui.painter().galley(pos + offset, galley.clone(), p.ink);
                    }
                    worn_tag(ui, p, left + galley.size().x, rect.center().y);
                }
                if reveal && response.body.is_some() {
                    if !widgets::search_cleared(ui) || st.item_scope != Some(*id) || st.item_selection.focus.is_none() {
                        response.header.scroll_to_me(Some(egui::Align::Min));
                    }
                    st.reveal_outfit = None;
                }
                response.body.is_some()
            })
            .inner;
        // closed headers follow one another at the inventory's row pitch
        if !open {
            row_gap(ui);
        }
        if open {
            open_now.insert(*id);
        } else {
            let height = ui.cursor().top() - top;
            st.rows.list.insert(*id, height);
            st.rows.list_typical = Some(height);
        }
    }
    st.list_open = Some(open_now);
}

fn worn_list(ui: &mut egui::Ui, p: &Palette, world: &World, st: &mut AppearanceUi, actions: &mut Vec<Action>, edit: bool) {
    let inv = &world.inventory;
    let mut links = model::cof(inv).map(|id| model::folder_links(inv, id)).unwrap_or_default();
    let worn = world.worn_attachment_items();
    let labels = items::worn_labels(world);
    // LLPanelWearing / LLWearableItemsList: an RLVa-locked item's Take off
    // and Detach are greyed (llpanelwearing.cpp, llwearableitemslist.cpp).
    let locks = world.rlva_wear_locks();
    for id in &worn {
        if !links.iter().any(|l| l.target == *id)
            && let Some(it) = inv.items.get(id)
        {
            links.push(aurora_net::outfits::OutfitLink {
                target: *id,
                name: it.name.clone(),
                desc: it.desc.clone(),
                folder: false,
                inv_type: it.inv_type,
            });
        }
    }
    items::sort_links(inv, &mut links);
    // each clothing type's layers as shown, furthest from the body first
    let mut groups: HashMap<u32, Vec<Uuid>> = HashMap::new();
    for link in &links {
        if let Some(kind) = layers::clothing_kind(inv, link) {
            groups.entry(kind).or_default().push(link.target);
        }
    }
    if edit {
        st.layers.begin(ui.ctx());
    }
    let q = st.search.trim().to_lowercase();
    let listed = |l: &&aurora_net::outfits::OutfitLink| !l.folder && (edit || q.is_empty() || l.name.to_lowercase().contains(&q));
    // the worn tab's rows, for its multiple selection; the editor's rows
    // keep one selected row, which its buttons and layer drag act on
    let order: Vec<_> = if edit {
        Vec::new()
    } else {
        links
            .iter()
            .filter(listed)
            .filter(|l| inv.items.contains_key(&l.target))
            .map(|l| l.target)
            .collect()
    };
    if !edit {
        st.retain_items(WORN_SCOPE, &order);
    }
    let mut present = HashSet::new();
    for link in links.iter().filter(listed) {
        let Some(it) = inv.items.get(&link.target) else {
            ui.label(
                RichText::new(aurora_i18n::tr!("status-loading", value0 = link.name.to_string()))
                    .size(12.0)
                    .color(p.muted),
            );
            continue;
        };
        if edit
            && !match st.edit_tab {
                0 => it.asset_type == 5,
                1 => it.asset_type == 6,
                _ => it.asset_type == 13,
            }
        {
            continue;
        }
        present.insert(it.flags & 0xff);
        // the layers of its type, when it is clothing: the editor moves them
        let group = (it.asset_type == 5).then(|| groups.get(&(it.flags & 0xff))).flatten();
        let draggable = edit && group.is_some_and(|g| g.len() > 1);
        ui.push_id(it.id, |ui| {
            let resp = sensed_row(
                ui,
                p,
                it,
                if it.asset_type == 6 && !worn.contains(&it.id) {
                    aurora_i18n::tr!("ui-appearance-attaching")
                } else {
                    ""
                },
                if edit {
                    st.selected_item == Some(it.id)
                } else {
                    st.item_selected(WORN_SCOPE, it.id)
                },
                labels.get(&it.id).map(String::as_str),
                if draggable {
                    egui::Sense::click_and_drag()
                } else {
                    egui::Sense::click()
                },
                draggable.then(|| aurora_i18n::tr!("ui-appearance-drag-layer-hint")),
            );
            widgets::reveal_search_selection(
                ui,
                &resp,
                if edit {
                    st.selected_item == Some(it.id)
                } else {
                    st.item_scope == Some(WORN_SCOPE) && st.item_selection.focus == Some(it.id)
                },
            );
            if draggable {
                st.layers.row(it.id, it.flags & 0xff, &resp);
            }
            let removable = locks.can_remove(it.id);
            items::double_click(&resp, world, it, true, None, actions);
            if edit {
                if resp.clicked() {
                    clipboard::request_focus(ui.ctx());
                    st.selected_item = Some(it.id);
                }
                item_menu(&resp, p, world, st, &locks, &[it.id], actions, true);
            } else {
                st.select_item(&resp, WORN_SCOPE, it.id, &order);
                let selected = st.selected_items(WORN_SCOPE, it.id, &order);
                item_menu(&resp, p, world, st, &locks, &selected, actions, false);
            }
            // a body part has none of these buttons: no empty row under it
            if edit && st.selected_item == Some(it.id) && it.asset_type != 13 {
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled_ui(removable, |ui| {
                            icon_button(
                                ui,
                                p,
                                "circle-x-filled",
                                if it.asset_type == 6 {
                                    aurora_i18n::tr!("common-detach")
                                } else {
                                    aurora_i18n::tr!("common-remove")
                                },
                            )
                        })
                        .inner
                        .clicked()
                    {
                        actions.push(Action::Remove(it.id));
                    }
                    // up goes over the others, away from the body; no arrow
                    // past either end (LLCOFWearables::buildClothingListItem)
                    if let Some(group) = group {
                        let at = group.iter().position(|id| *id == it.id);
                        if at.is_some_and(|at| at > 0)
                            && icon_button(ui, p, "caret-up-filled", aurora_i18n::tr!("ui-appearance-move-layer-up")).clicked()
                        {
                            actions.push(Action::MoveLayer(it.id, false));
                        }
                        if at.is_some_and(|at| at + 1 < group.len())
                            && icon_button(ui, p, "caret-down-filled", aurora_i18n::tr!("ui-appearance-move-layer-down")).clicked()
                        {
                            actions.push(Action::MoveLayer(it.id, true));
                        }
                    }
                });
            }
        });
        row_gap(ui);
    }
    if edit && let Some((id, body)) = st.layers.finish(ui, p) {
        actions.push(Action::PlaceLayer(id, body));
    }
    if edit && st.edit_tab != 1 {
        for (kind, name) in model::wearables()
            .iter()
            .enumerate()
            .filter(|(k, _)| if st.edit_tab == 0 { *k >= 4 } else { *k < 4 })
        {
            if !present.contains(&(kind as u32)) {
                let ending = match kind {
                    0 | 1 | 4 | 8 | 12 => "e",
                    6 | 7 | 15 => "es",
                    2 | 3 | 9 => "s",
                    _ => "",
                };
                not_worn_row(
                    ui,
                    p,
                    super::inventory::item_icon(if kind < 4 { 13 } else { 5 }, 18, kind as u32),
                    &aurora_i18n::tr!("ui-appearance-not-worn", name = name.to_string(), ending = ending.to_string()),
                );
                row_gap(ui);
            }
        }
    }
}

/// LLPanelWearing's "Temporary attachments" (tab_temp_attachments): what an
/// experience or a script attached with no item of ours, named by
/// AttachmentResources, with LLTempAttachmentsContextMenu (Touch, Edit,
/// Detach). The section opens by itself when one more arrives, so that it is
/// not missed under the worn items.
fn temporary_attachments(ui: &mut egui::Ui, p: &Palette, world: &World, st: &mut AppearanceUi) {
    let temporary = world.temp_attachments();
    let reveal = (temporary.len() > st.temporary_seen).then_some(true);
    st.temporary_seen = temporary.len();
    let title = aurora_i18n::tr!("ui-appearance-temporary-items", count = temporary.len());
    widgets::collapsing_forced(ui, p, "temporary_attachments", title, false, reveal, |ui| {
        if temporary.is_empty() {
            ui.label(
                RichText::new(aurora_i18n::tr!("ui-appearance-no-temporary-items"))
                    .size(12.0)
                    .color(p.muted_dim),
            );
            return;
        }
        let labels = items::worn_labels(world);
        for t in &temporary {
            // a row like the worn items': the object icon, its name, its point
            let it = InvItem {
                id: t.id,
                name: world
                    .temp_attachment_names
                    .get(&t.id)
                    .map_or_else(|| aurora_i18n::tr!("ui-appearance-temporary-object").into(), str::to_owned),
                asset_type: 6,
                inv_type: 6,
                ..Default::default()
            };
            ui.push_id(t.id, |ui| {
                let resp = row(
                    ui,
                    p,
                    &it,
                    "",
                    st.selected_item == Some(t.id),
                    labels.get(&t.id).map(String::as_str),
                )
                .on_hover_text(aurora_i18n::tr!("ui-appearance-temporary-tip"));
                if resp.clicked() || resp.secondary_clicked() {
                    st.clear_items();
                    st.selected_item = Some(t.id);
                }
                // LLPanelWearing wires its temporary list to onRemoveAttachment:
                // no inventory item exists, so detach the simulator object.
                if items::double_clicked(&resp) && world.rlva_wear_locks().can_remove(t.id) {
                    super::context::request(ui.ctx(), super::context::CtxAction::Detach(t.key));
                }
                temporary_menu(&resp, p, t);
            });
            row_gap(ui);
        }
    });
}

/// LLTempAttachmentsContextMenu::updateMenuItemsVisibility: Touch, Edit and
/// Detach; the inventory entries (Take off, Show original, favorites) do not
/// apply to an object with no item.
fn temporary_menu(response: &egui::Response, p: &Palette, t: &crate::world::temp_attachments::TempAttachment) {
    use crate::ui::context::{CtxAction, request};
    menu::context_menu(response, p, |ui| {
        if menu::item_if(ui, p, "click-filled", aurora_i18n::tr!("ui-context-touch"), t.touch) {
            request(ui.ctx(), CtxAction::Touch(t.key));
        }
        if menu::item(ui, p, "pencil-filled", aurora_i18n::tr!("common-edit")) {
            request(ui.ctx(), CtxAction::EditAttachment(t.key));
        }
        // ObjectDetach, as LLSelectMgr::sendDetach: there is no COF link
        if menu::item(ui, p, "circle-x-filled", aurora_i18n::tr!("common-detach")) {
            request(ui.ctx(), CtxAction::Detach(t.key));
        }
    });
}

fn add_list(ui: &mut egui::Ui, p: &Palette, world: &mut World, st: &mut AppearanceUi, actions: &mut Vec<Action>) {
    widgets::search_field(
        ui,
        p,
        &mut st.add_search,
        aurora_i18n::tr!("ui-appearance-filter-wearable-items"),
        ui.available_width(),
    );
    // RLVa: a double click adds only what a lock lets be added.
    let locks = world.rlva_wear_locks();
    let folders: Vec<_> = world
        .inventory
        .folders
        .values()
        .filter(|f| !f.library && matches!(f.info.type_default, 5 | 6 | 13))
        .map(|f| f.info.id)
        .collect();
    for id in folders {
        if st.add_search.trim().is_empty() {
            add_folder(ui, p, &mut world.inventory, &locks, id, st, actions, 0);
        } else {
            world.inventory.request(id);
        }
    }
    let q = st.add_search.trim().to_lowercase();
    let worn: HashSet<_> = model::cof(&world.inventory)
        .map(|id| model::folder_links(&world.inventory, id))
        .unwrap_or_default()
        .into_iter()
        .map(|l| l.target)
        .collect();
    let mut items: Vec<_> = world
        .inventory
        .items
        .values()
        .filter(|it| {
            matches!(it.asset_type, 5 | 6 | 13)
                && !worn.contains(&it.id)
                && it.name.to_lowercase().contains(&q)
                && (!q.is_empty() || it.parent == world.inventory.root)
                && world.inventory.folders.get(&it.parent).is_some_and(|f| !f.library)
        })
        .collect();
    items.sort_by_key(|it| crate::natural_order::key(&it.name));
    for it in items {
        let response = row(ui, p, it, "", st.selected_item == Some(it.id), None);
        widgets::reveal_search_selection(ui, &response, st.selected_item == Some(it.id));
        row_gap(ui);
        if response.clicked() {
            st.selected_item = Some(it.id);
        }
        if response.double_clicked() && locks.wear(&world.inventory, it.id, 0).add {
            actions.push(Action::Add(it.id));
            st.adding = false;
        }
    }
}

/// Lazy folder traversal keeps nested inventory available without fetching it all.
#[allow(clippy::too_many_arguments)]
fn add_folder(
    ui: &mut egui::Ui,
    p: &Palette,
    inv: &mut crate::world::inventory::Inventory,
    locks: &crate::world::rlva::WearLocks,
    id: Uuid,
    st: &mut AppearanceUi,
    actions: &mut Vec<Action>,
    depth: usize,
) {
    if depth > 24 {
        return;
    }
    let Some(f) = inv.folders.get(&id) else {
        return;
    };
    let (name, children, items) = (f.info.name.clone(), f.children.clone(), f.items.clone());
    let reveal = (widgets::search_cleared(ui)
        && st
            .selected_item
            .is_some_and(|item| crate::world::inventory::actions::under(inv, item, id)))
    .then_some(true);
    widgets::collapsing_forced(ui, p, ("add_outfit_folder", id), name, depth == 0, reveal, |ui| {
        inv.request(id);
        for child in children {
            add_folder(ui, p, inv, locks, child, st, actions, depth + 1);
        }
        let worn: HashSet<_> = model::cof(inv)
            .map(|id| model::folder_links(inv, id))
            .unwrap_or_default()
            .into_iter()
            .map(|l| l.target)
            .collect();
        for id in items {
            let Some(it) = inv.items.get(&id) else {
                continue;
            };
            let it = if it.asset_type == 24 {
                inv.items.get(&it.asset_id).unwrap_or(it)
            } else {
                it
            };
            if !matches!(it.asset_type, 5 | 6 | 13) || worn.contains(&it.id) {
                continue;
            }
            let entry = model::wear_entry(inv, id, it.id);
            let response = row(ui, p, it, "", st.selected_item == Some(entry), None);
            widgets::reveal_search_selection(ui, &response, st.selected_item == Some(entry));
            row_gap(ui);
            if response.clicked() {
                st.selected_item = Some(entry);
            }
            if response.double_clicked() && locks.wear(inv, entry, 0).add {
                actions.push(Action::Add(entry));
                st.adding = false;
            }
        }
    });
}

pub fn show(
    ctx: &egui::Context,
    p: &Palette,
    world: &mut World,
    st: &mut AppearanceUi,
    open: &mut bool,
    complexity: u32,
    images: &HashMap<Uuid, egui::TextureHandle>,
) -> Vec<Action> {
    let mut actions = Vec::new();
    let mut floater = widgets::Floater::new(
        "appearance",
        aurora_i18n::tr!("common-appearance"),
        egui::pos2(18.0, 60.0),
        Vec2::new(580.0, 650.0),
    )
    .help(aurora_i18n::tr!("ui-appearance-choose-an-outfit-manage-worn-items-or-save-your"));
    floater.min_size = Vec2::new(390.0, 520.0);
    let inventory_hidden = world.rlva.has("showinv");
    st.follow_showinv(inventory_hidden);
    // A window that opens (or is expanded) on the filter it kept hands it
    // the keyboard, its text selected (`widgets::select_on_focus`), as the
    // Inventory and Preferences focus their search on opening
    // (`focus_search`, inventory/controls.rs and options.rs). An Aurora
    // addition: the Legacy Viewer's outfit filter takes the keyboard on
    // Ctrl+F only (LLSidepanelAppearance::handleKeyHere). The window shown
    // again after mouselook or with the interface hidden is still open: it
    // does not take it again.
    st.focus_search = *open && !st.editing && (st.focus_search || (!st.was_open && !st.search.is_empty()));
    if *open {
        st.read_pictures(world);
    }
    if *open && st.showcase && !st.editing && st.tab == 0 {
        showcase::widen_once(ctx);
    }
    if *open && !st.editing && st.tab == 2 {
        let temporary = world.temp_attachments();
        world.request_temp_attachment_names(&temporary, std::time::Instant::now());
    }
    // what the window shows is gathered only when it is drawn
    floater.show(ctx, p, open, |ui| {
        let inv = &world.inventory;
        let base = model::base(inv);
        let name = base
            .and_then(|id| inv.folders.get(&id))
            .map(|f| f.info.name.clone())
            .unwrap_or_else(|| aurora_i18n::tr!("common-current-outfit").into());
        let dirty = model::dirty(inv);
        let count = world.worn_attachment_items().len();
        if widgets::search_cleared(ui)
            && let Some(id) = st.outfit_selection.focus
        {
            st.open_groups_of(inv, id);
            if !st.editing && st.tab == 1 {
                st.reveal_outfit = Some(id);
            }
        }
        if let Some(id) = st.reveal_outfit {
            st.open_groups_of(inv, id);
        }
        let (entries, outfits, total) = {
            let shown = st.shown(inv);
            (shown.entries.clone(), shown.outfits.clone(), shown.total)
        };
        ui.set_width(ui.available_width());
        if st.editing {
            ui.horizontal(|ui| {
                if icon_button(ui, p, "arrow-left", aurora_i18n::tr!("ui-appearance-back-to-outfits")).clicked() {
                    st.editing = false;
                    st.adding = false;
                }
                ui.label(
                    RichText::new(aurora_i18n::tr!("ui-appearance-edit-clothing"))
                        .size(20.0)
                        .strong()
                        .color(p.ink),
                );
            });
        }
        let shape = crate::shape_editor::worn_shape(world);
        widgets::surface(ui, p, |ui| {
            // Fill the card without raising its min width: `set_min_width`
            // on `available_width()` ratcheted the Appearance floater so it
            // could grow but never shrink again (#3035).
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                // locate and edit outfit while browsing outfits, edit shape when one is worn
                let buttons = if st.editing { 0.0 } else { 2.0 } + if shape.is_some() { 1.0 } else { 0.0 };
                let spacing = ui.spacing().item_spacing.x;
                let name_width = (ui.available_width() - 30.0 - buttons * (28.0 + spacing) - spacing).max(100.0);
                icon(ui, "shirt-filled", 30.0, p.muted);
                ui.vertical(|ui| {
                    ui.set_width(name_width);
                    ui.label(
                        RichText::new(if st.pending.is_some() {
                            aurora_i18n::tr!("ui-appearance-updating-outfit")
                        } else if dirty {
                            aurora_i18n::tr!("ui-appearance-unsaved-changes")
                        } else {
                            aurora_i18n::tr!("common-current-outfit")
                        })
                        .size(11.0)
                        .color(if dirty { p.warn } else { p.muted }),
                    );
                    ui.add(egui::Label::new(RichText::new(&name).size(16.0).strong().color(p.ink)).truncate());
                });
                // right to left: edit outfit, edit shape, then locate next to the name
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !st.editing && icon_button(ui, p, "edit-filled", aurora_i18n::tr!("ui-appearance-edit-this-outfit")).clicked() {
                        st.editing = true;
                    }
                    if let Some(shape) = shape
                        && icon_button(ui, p, "man-filled", aurora_i18n::tr!("shape-edit-worn")).clicked()
                    {
                        super::context::request(ui.ctx(), super::context::CtxAction::EditWorn(shape));
                    }
                    if !st.editing {
                        // It stays on the list only from the list, which
                        // @showinv leaves: under it, it shows the gallery.
                        let can_locate = locatable(inv).is_some();
                        let locate = ui
                            .add_enabled_ui(can_locate, |ui| {
                                icon_button(
                                    ui,
                                    p,
                                    "current-location-filled",
                                    aurora_i18n::tr!("ui-appearance-show-current-outfit"),
                                )
                            })
                            .inner
                            .on_disabled_hover_text(aurora_i18n::tr!("ui-appearance-current-outfit-not-in-my-outfits"));
                        if locate.clicked() {
                            st.locate_current(inv);
                        }
                    }
                });
            });
        });
        ui.add_space(8.0);
        if !st.editing {
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 28.0 - ui.spacing().item_spacing.x).max(100.0);
                let field = widgets::search_text_edit(ui, p, &mut st.search, |edit| {
                    edit.hint_text(aurora_i18n::tr!("ui-appearance-filter-outfits"))
                        .align(egui::Align2::LEFT_CENTER)
                        .desired_width(width)
                        .min_size(Vec2::new(width, 28.0))
                });
                if st.focus_search && !ui.is_sizing_pass() && ui.is_enabled() {
                    st.focus_search = false;
                    field.request_focus();
                }
                icon_menu(
                    ui,
                    p,
                    "sort-ascending-2-filled",
                    aurora_i18n::tr!("ui-appearance-sort-outfits"),
                    |ui| {
                        use crate::world::outfit_folders::SortBy;
                        for (by, icon, label) in [
                            (
                                SortBy::NameAscending,
                                "sort-ascending-letters",
                                aurora_i18n::tr!("ui-appearance-name-a-z"),
                            ),
                            (
                                SortBy::NameDescending,
                                "sort-descending-letters",
                                aurora_i18n::tr!("ui-appearance-name-z-a"),
                            ),
                            (SortBy::Newest, "clock-filled", aurora_i18n::tr!("ui-appearance-date-newest-first")),
                            (SortBy::Oldest, "clock-filled", aurora_i18n::tr!("ui-appearance-date-oldest-first")),
                        ] {
                            if menu::check(ui, p, icon, label, st.sort.by == by, true) {
                                st.sort.by = by;
                            }
                        }
                        menu::separator(ui, p);
                        menu::toggle(
                            ui,
                            p,
                            "star-filled",
                            aurora_i18n::tr!("ui-appearance-favorites-to-top"),
                            &mut st.sort.favorites_first,
                        );
                        menu::toggle(
                            ui,
                            p,
                            "photo-filled",
                            aurora_i18n::tr!("ui-appearance-images-to-top"),
                            &mut st.sort.images_first,
                        );
                    },
                );
            });
            let worn = aurora_i18n::tr!(
                "ui-appearance-worn-attachments",
                count = format!("{}", count),
                limit = world.attachment_limit()
            );
            widgets::tabs(
                ui,
                p,
                &mut st.tab,
                &[
                    // @showinv disables the "My Outfits" list alone
                    // (RlvBehaviourToggleHandler<RLV_BHVR_SHOWINV>,
                    // indra/newview/rlvhandler.cpp: enableTabButton on the
                    // index of getMyOutfitsPanel); the gallery stays.
                    (aurora_i18n::tr!("ui-appearance-outfit-gallery"), true),
                    (aurora_i18n::tr!("ui-appearance-outfits"), !inventory_hidden),
                    (&worn, true),
                ],
            );
        } else {
            widgets::tabs(
                ui,
                p,
                &mut st.edit_tab,
                &[
                    (aurora_i18n::tr!("common-clothing"), true),
                    (aurora_i18n::tr!("ui-appearance-attached-items"), true),
                    (aurora_i18n::tr!("common-body"), true),
                ],
            );
        }
        ui.add_space(5.0);
        // The list fills what the rows beneath it leave, measured last pass:
        // a guess too small (buttons wrapped in a narrow window, a long
        // message) made the window grow to fit them, the list take the new
        // room, and the window grow again at every frame.
        let view = st.list_view();
        let below_id = ui.scope_id().with(("appearance_below_list", view));
        let estimate = if st.editing || st.tab == 2 { 130.0 } else { 154.0 };
        let reserved = ui.ctx().data(|d| d.get_temp::<f32>(below_id)).unwrap_or(estimate);
        // The list and its rows are laid out in the room the window has, and
        // only that room is taken from it: the window follows its content,
        // so a frame whose rows outgrew the measure (a section opening, its
        // height growing at every frame of its animation) made the window
        // that much taller for good, the list taking the new room (#6027).
        // That frame is clipped and discarded instead. Only rows the list
        // cannot make room for, at its least height, grow the window, from
        // the frame that measured them (many temporary attachments, a large
        // text scale).
        let room = ui.available_rect_before_wrap();
        let height = (room.height() - reserved).max(100.0);
        let room = room.with_max_y(room.max.y.max(room.min.y + height + reserved));
        let outer = ui;
        let mut rows = outer.new_child(egui::UiBuilder::new().id_salt("appearance_list_rows").max_rect(room));
        rows.shrink_clip_rect(room);
        let ui = &mut rows;
        let list_top = ui.cursor().top();
        let showcase = view == ListView::Showcase;
        if showcase {
            // the framed list's height: its own and its margins
            showcase::show(ui, p, world, st, &entries, &outfits, base, &mut actions, images, height + 16.0);
        } else {
            egui::Frame::new()
                .fill(p.field.gamma_multiply(0.65))
                .corner_radius(ui.visuals().window_corner_radius)
                .inner_margin(8)
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let list_width = ui.available_width();
                    clipboard::list_focus(ui, egui::Rect::from_min_size(ui.cursor().min, Vec2::new(list_width, height)));
                    crate::ui::scroll_area::ScrollArea::vertical()
                        .id_salt(("appearance_list", view))
                        .max_height(height)
                        .min_scrolled_height(height)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.add_enabled_ui(st.pending.is_none(), |ui| {
                                if st.editing && st.adding {
                                    add_list(ui, p, world, st, &mut actions);
                                } else if st.editing {
                                    worn_list(ui, p, world, st, &mut actions, true);
                                } else {
                                    match st.tab {
                                        0 => gallery(ui, p, world, st, &entries, &outfits, base, &mut actions, images, list_width),
                                        1 => outfit_list(ui, p, world, st, &entries, &outfits, base, &mut actions),
                                        _ => {
                                            ui.label(RichText::new(aurora_i18n::tr!("ui-appearance-items-to-wear")).color(p.muted));
                                            worn_list(ui, p, world, st, &mut actions, false);
                                        }
                                    }
                                }
                                if !st.editing && st.tab < 2 && entries.is_empty() {
                                    ui.label(RichText::new(aurora_i18n::tr!("ui-appearance-no-outfits-to-display")).color(p.muted));
                                }
                            });
                        });
                });
        }
        st.clipboard_shortcuts(ui, &world.inventory, &outfits);
        if !st.editing && st.tab == 2 {
            temporary_attachments(ui, p, world, st);
        }
        if st.editing {
            ui.horizontal(|ui| {
                let label = if st.adding {
                    aurora_i18n::tr!("ui-appearance-back-to-worn-items")
                } else {
                    aurora_i18n::tr!("ui-appearance-add-more")
                };
                // LLPanelOutfitEdit::showAddWearablesPanel
                // (indra/newview/llpaneloutfitedit.cpp): under @showinv the
                // button stays enabled and its click opens nothing.
                if widgets::flat_button(ui, p, label).clicked() && !inventory_hidden {
                    st.adding = !st.adding;
                    st.selected_item = None;
                }
                // It adds the selection (Action::Add): RLVa's add mask.
                let addable = st
                    .selected_item
                    .is_some_and(|id| world.rlva_wear_locks().wear(&world.inventory, id, 0).add);
                if st.adding
                    && ui
                        .add_enabled(addable && st.pending.is_none(), egui::Button::new(aurora_i18n::tr!("common-wear")))
                        .clicked()
                    && let Some(id) = st.selected_item
                {
                    actions.push(Action::Add(id));
                    st.adding = false;
                }
            });
        }
        // the showcase's preview stands for the selection's card
        if !st.editing && st.tab < 2 && !(showcase && showcase::previews(ui.available_width())) {
            widgets::surface(ui, p, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    icon(ui, "hanger-2-filled", 28.0, p.violet_light);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width());
                        let selection = st.outfit_selection.ordered(&outfits);
                        let selected = st.outfit_selection.focus.and_then(|id| world.inventory.folders.get(&id));
                        let multiple = aurora_i18n::tr!("ui-appearance-selected-outfits", count = selection.len());
                        let name = if selection.len() > 1 {
                            &multiple
                        } else {
                            selected.map_or(aurora_i18n::tr!("workspace-outfit-selection"), |f| f.info.name.as_str())
                        };
                        ui.add(egui::Label::new(RichText::new(name).size(13.0).strong().color(p.ink)).truncate())
                            .on_hover_text(name);
                        if !selection.is_empty() {
                            ui.label(
                                RichText::new(aurora_i18n::tr!(
                                    "workspace-outfit-items",
                                    count = st.selection_info(&world.inventory, selection).0
                                ))
                                .size(11.0)
                                .color(p.muted),
                            );
                        }
                    });
                });
            });
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            icon_menu(ui, p, "settings-filled", aurora_i18n::tr!("ui-appearance-outfit-options"), |ui| {
                if !st.editing && st.tab == 0 {
                    menu::toggle(
                        ui,
                        p,
                        "photo-filled",
                        aurora_i18n::tr!("ui-appearance-fill-previews"),
                        &mut st.fill_previews,
                    );
                    menu::separator(ui, p);
                }
                if !st.editing && st.tab < 2 {
                    folders::new_folder_item(ui, p, &world.inventory, st);
                }
                if menu::item(ui, p, "refresh", aurora_i18n::tr!("ui-appearance-refresh")) {
                    st.refresh(&mut world.inventory);
                }
                let restore = aurora_i18n::tr!("ui-appearance-restore-saved-outfit");
                if menu::item_if(ui, p, "restore", restore, base.is_some() && st.pending.is_none()) {
                    actions.push(Action::Revert);
                }
                let selected = st.outfit_selection.ordered(&outfits);
                let export = if !st.editing && st.tab < 2 && !selected.is_empty() {
                    (selected.len() == 1).then(|| selected[0])
                } else {
                    model::cof(&world.inventory)
                };
                let idle = !st.json.busy() && st.pending.is_none();
                if menu::item_if(
                    ui,
                    p,
                    "file-export",
                    aurora_i18n::tr!("appearance-xml-export-mine"),
                    idle && crate::world::appearance_xml::ready(world),
                ) {
                    st.json.export_appearance(ui.ctx(), world);
                }

                if menu::item_if(
                    ui,
                    p,
                    "file-export",
                    aurora_i18n::tr!("outfit-json-export"),
                    idle && export.is_some_and(|id| model::complete(&world.inventory, id)),
                ) && let Some(folder) = export
                {
                    actions.push(Action::ExportJson(folder));
                }
                if menu::item_if(ui, p, "file-import", aurora_i18n::tr!("outfit-json-import"), idle) {
                    actions.push(Action::PickJson);
                }
            });
            if !st.editing && st.tab < 2 {
                ui.label(
                    RichText::new(aurora_i18n::tr!("outfit-count", count = total))
                        .size(11.0)
                        .color(p.muted),
                );
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(aurora_i18n::tr!(
                        "common-complexity",
                        value0 = super::hud::group_digits(complexity).to_string()
                    ))
                    .size(11.0)
                    .color(p.muted),
                );
            });
        });
        if !st.message.is_empty() {
            ui.add(egui::Label::new(RichText::new(&st.message).size(11.0).color(p.warn)).wrap());
        }
        if gallery::preparing_copy(st) {
            ui.label(
                RichText::new(aurora_i18n::tr!("appearance-outfit-copy-preparing"))
                    .size(11.0)
                    .color(p.muted),
            );
        }
        widgets::divider(ui, p);
        let buttons = ui.horizontal_wrapped(|ui| {
            let available = st.pending.is_none() && model::cof(&world.inventory).is_some_and(|id| model::complete(&world.inventory, id));
            use widgets::{ActionKind, action_button, action_button_if};
            let size = Vec2::new(0.0, 26.0);
            let (save, can_save) = (aurora_i18n::tr!("common-save"), available && base.is_some() && dirty);
            if action_button_if(ui, p, "device-floppy-filled", save, ActionKind::Flat, size, can_save).clicked() {
                actions.push(Action::Save(None));
            }
            let save_as = aurora_i18n::tr!("ui-appearance-save-as");
            if action_button_if(ui, p, "device-floppy-filled", save_as, ActionKind::Flat, size, available).clicked() {
                st.begin_save_as(&world.inventory);
            }
            if st.editing {
                if action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                    if dirty && base.is_some() {
                        actions.push(Action::Revert);
                    }
                    st.editing = false;
                    st.adding = false;
                }
            } else if st.tab < 2 {
                let selection = st.outfit_selection.ordered(&outfits);
                // getCanAddToCOF / getCanReplaceCOF: no outfit under an RLVa
                // add lock on its folder.
                let locks = world.rlva_wear_locks();
                let unlocked = selection.iter().all(|id| locks.folder_allows(*id, true));
                let wear_ready =
                    st.pending.is_none() && model::cof(&world.inventory).is_some_and(|cof| model::complete_for_wear(&world.inventory, cof));
                let ready = wear_ready && unlocked && st.selection_info(&world.inventory, selection).1;
                for (icon, label, kind, append) in [
                    ("plus", aurora_i18n::tr!("common-add"), ActionKind::Flat, true),
                    ("shirt-filled", aurora_i18n::tr!("common-wear"), ActionKind::Primary, false),
                ] {
                    if action_button_if(ui, p, icon, label, kind, size, ready).clicked() {
                        actions.push(st.wear_selection(&outfits, append));
                    }
                }
            }
        });
        let below = buttons.response.rect.bottom() - list_top - height;
        // egui's sizing pass of a new window measures them 2 points short.
        // Rows a fraction taller than reserved are taken at once, or their
        // last fraction of a point stays clipped; rows shorter by less than
        // half a point only leave a sliver.
        if !ui.is_sizing_pass() && (below > reserved + 0.01 || below < reserved - 0.5) {
            ui.ctx().data_mut(|d| d.insert_temp(below_id, below));
            ui.ctx().request_discard("appearance rows below the list changed height");
        }
        let used = rows.min_rect().intersect(room);
        outer.advance_cursor_after_rect(used);
    });
    st.was_open = *open && !widgets::floater_minimized(ctx, "appearance");
    if let Some(mut name) = st.save_as.clone() {
        let mut close = false;
        let response = crate::ui::widgets::Modal::new(egui::Id::unique("outfit_save_as")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.label(RichText::new(aurora_i18n::tr!("common-save-as")).size(17.0).strong().color(p.ink));
            ui.add_space(6.0);
            ui.label(aurora_i18n::tr!("ui-appearance-save-what-i-am-wearing-as-a-new-outfit"));
            ui.add_space(8.0);
            let r = widgets::restricted_text_field(ui, true, &mut name, widgets::TextPolicy::Ascii, |b, _| {
                egui::TextEdit::singleline(b).desired_width(f32::INFINITY).char_limit(63)
            });
            if st.select_name {
                r.request_focus();
                if let Some(mut state) = egui::TextEdit::load_state(ctx, r.id) {
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                        egui::text::CCursor::new(0),
                        egui::text::CCursor::new(name.chars().count()),
                    )));
                    state.store(ctx, r.id);
                }
                st.select_name = false;
            }
            save_in(ui, &world.inventory, st);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let enter = widgets::enter_pressed(ui);
                let valid = !name.trim().is_empty() && st.pending.is_none();
                use widgets::{ActionKind, action_button, action_button_if};
                let size = Vec2::new(0.0, 26.0);
                if action_button_if(ui, p, "check", aurora_i18n::tr!("common-ok"), ActionKind::Primary, size, valid).clicked()
                    || (valid && enter)
                {
                    actions.push(
                        match st
                            .save_in
                            .filter(|id| crate::world::outfit_folders::is_group(&world.inventory, *id))
                        {
                            Some(parent) => Action::SaveIn(name.trim().into(), parent),
                            None => Action::Save(Some(name.trim().into())),
                        },
                    );
                    close = true;
                }
                if action_button(ui, p, "x", aurora_i18n::tr!("common-cancel"), ActionKind::Flat, size).clicked() {
                    close = true;
                }
            });
        });
        st.save_as = if close || response.should_close() { None } else { Some(name) };
    }
    json::confirmation(ctx, p, world, st, &mut actions);
    items::profile(ctx, p, world, st, &mut actions);
    gallery::dialogs(ctx, p, world, st, &mut actions);
    folders::dialogs(ctx, p, world, st, &mut actions);
    gallery::finish_copy(ctx, world, st);
    actions
}

/// "Save in": the folder of My Outfits that takes the new outfit, offered
/// once My Outfits has groups. An Aurora addition: the Legacy Viewer saves
/// every new outfit at the top of My Outfits (LLAppearanceMgr::makeNewOutfitLinks).
fn save_in(ui: &mut egui::Ui, inv: &crate::world::inventory::Inventory, st: &mut AppearanceUi) {
    let targets = crate::world::outfit_folders::targets(inv);
    if targets.len() < 2 {
        return;
    }
    let name = |id: Uuid, depth: usize| {
        if depth == 0 {
            aurora_i18n::tr!("common-my-outfits").to_string()
        } else {
            inv.folders.get(&id).map(|f| f.info.name.clone()).unwrap_or_default()
        }
    };
    let chosen = targets.iter().find(|(id, _)| Some(*id) == st.save_in).or(targets.first()).copied();
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(aurora_i18n::tr!("ui-appearance-folders-save-in"));
        egui::ComboBox::from_id_salt("outfit_save_in")
            .width(ui.available_width())
            .selected_text(chosen.map(|(id, depth)| name(id, depth)).unwrap_or_default())
            .show_choices(ui, |ui| {
                for (id, depth) in &targets {
                    let label = format!("{}{}", folders::menu_indent(*depth), name(*id, *depth));
                    if widgets::choice_label(ui, chosen.is_some_and(|(c, _)| c == *id), label).clicked() {
                        st.save_in = Some(*id);
                    }
                }
            });
    });
}

/// `AURORA_DEMO_OUTFITS=<count>,scroll`: from frame 700 the wheel scrolls
/// the outfit list or gallery of the default window, down then up every 300
/// frames, to measure the frames of a scrolled wardrobe.
pub fn demo_events(frame: u64) -> Vec<egui::Event> {
    if frame < 700 || !model::demo_outfit_mode("scroll") {
        return Vec::new();
    }
    let down = ((frame - 700) / 300).is_multiple_of(2);
    vec![
        egui::Event::PointerMoved(egui::pos2(300.0, 450.0)),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, if down { -120.0 } else { 120.0 }),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        },
    ]
}

/// The synthetic drag of `AURORA_DEMO_APPEARANCE=layers-drag|layers-hold`.
pub fn layer_demo_events(ctx: &egui::Context, frame: u64) -> Vec<egui::Event> {
    layers::demo_events(ctx, frame)
}

/// Local test cards: portrait, landscape and square, with a central disc
/// and edge marks that make cropping and distortion visible without assets.
pub fn demo_previews(ctx: &egui::Context, inv: &mut crate::world::inventory::Inventory, images: &mut HashMap<Uuid, egui::TextureHandle>) {
    let p = crate::theme::Theme::default().palette();
    for (folder, size, color) in [(703, [240, 400], p.rose), (704, [400, 180], p.teal), (705, [256, 256], p.amber)] {
        let id = Uuid::from_u128(80_000 + folder);
        let mut image = egui::ColorImage::filled(size, p.field);
        let centre = egui::vec2(size[0] as f32, size[1] as f32) * 0.5;
        let radius = centre.min_elem() * 0.6;
        for y in 0..size[1] {
            for x in 0..size[0] {
                let point = egui::vec2(x as f32, y as f32);
                let edge = x < 10 || y < 10 || x + 10 >= size[0] || y + 10 >= size[1];
                image[(x, y)] = if edge || (point - centre).length_sq() < radius * radius {
                    color
                } else if x % 40 < 2 || y % 40 < 2 {
                    p.muted
                } else {
                    p.field
                };
            }
        }
        if let Some(folder) = inv.folders.get_mut(&Uuid::from_u128(folder)) {
            folder.info.thumbnail = id;
        }
        images.insert(
            id,
            ctx.load_texture(format!("demo-outfit-{folder}"), image, egui::TextureOptions::LINEAR),
        );
    }
}

/// `AURORA_DEMO_APPEARANCE=showcase`: two favorites, and the Cop outfit
/// picked for the preview.
pub fn demo_showcase(inv: &mut crate::world::inventory::Inventory, st: &mut AppearanceUi) {
    for id in [703, 744] {
        if let Some(folder) = inv.folders.get_mut(&Uuid::from_u128(id)) {
            folder.info.favorite = true;
        }
    }
    inv.generation += 1;
    st.outfit_selection.single(Uuid::from_u128(703));
}

/// `AURORA_DEMO_APPEARANCE_SIZE=<width>,<height>`: the Appearance window's
/// size for the run, in points, the showcase's widening skipped (#4633: a
/// height where the preview just overflows).
pub fn demo_size(ctx: &egui::Context) {
    let Ok(value) = std::env::var("AURORA_DEMO_APPEARANCE_SIZE") else {
        return;
    };
    let Some(size) = parse_demo_size(&value) else {
        log::warn!("AURORA_DEMO_APPEARANCE_SIZE: expected <width>,<height>, got {value:?}");
        return;
    };
    widgets::size_floater(ctx, "appearance", size);
    ctx.data_mut(|d| d.insert_persisted(egui::Id::unique("appearance_showcase_widened"), true));
}

fn parse_demo_size(value: &str) -> Option<Vec2> {
    let (width, height) = value.split_once(',')?;
    let size = Vec2::new(width.trim().parse().ok()?, height.trim().parse().ok()?);
    (size.x.is_finite() && size.y.is_finite() && size.x > 0.0 && size.y > 0.0).then_some(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_demo_size_reads_width_and_height() {
        assert_eq!(parse_demo_size("1080, 1134"), Some(Vec2::new(1080.0, 1134.0)));
        for bad in ["1080", "a,b", "0,500", "1080,-1", "inf,500"] {
            assert_eq!(parse_demo_size(bad), None, "{bad}");
        }
    }

    /// One frame of the window, `open` or not, beside another text field.
    fn frame_beside(
        ctx: &egui::Context,
        world: &mut World,
        st: &mut AppearanceUi,
        other: &mut String,
        mut open: bool,
        events: Vec<egui::Event>,
    ) {
        let mut output = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                events,
                ..Default::default()
            },
            |ui| {
                ui.add(egui::TextEdit::singleline(other).id(egui::Id::unique("beside_appearance")));
                show(
                    ui.ctx(),
                    &crate::theme::Theme::default().palette(),
                    world,
                    st,
                    &mut open,
                    41_748,
                    &HashMap::new(),
                );
            },
        );
        // Headless tests do not submit texture uploads to a renderer.
        output.textures_delta.clear();
    }

    #[test]
    fn outfits_reopened_on_a_kept_filter_take_the_keyboard_but_not_when_shown_again() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut world = wardrobe(0);
        let mut st = AppearanceUi::default();
        let mut other = String::new();
        let typed = |text: &str| vec![egui::Event::Text(text.into())];
        for _ in 0..3 {
            frame_beside(&ctx, &mut world, &mut st, &mut other, true, Vec::new());
        }
        frame_beside(&ctx, &mut world, &mut st, &mut other, true, typed("w"));
        assert!(st.search.is_empty(), "an empty filter does not take the keyboard");
        // closed, then opened again on the filter it kept
        st.search = "beach".into();
        for open in [false, false, true, true, true] {
            frame_beside(&ctx, &mut world, &mut st, &mut other, open, Vec::new());
        }
        let search = ctx.memory(|m| m.focused()).expect("the reopened filter has the keyboard");
        frame_beside(&ctx, &mut world, &mut st, &mut other, true, typed("n"));
        assert_eq!(st.search, "n", "its text was selected: the first character replaces it");
        // the keyboard goes elsewhere, then nowhere (a click on the world)
        st.search = "beach".into();
        let beside = egui::Id::unique("beside_appearance");
        ctx.memory_mut(|m| m.request_focus(beside));
        frame_beside(&ctx, &mut world, &mut st, &mut other, true, typed("x"));
        ctx.memory_mut(|m| m.surrender_focus(beside));
        frame_beside(&ctx, &mut world, &mut st, &mut other, true, Vec::new());
        // mouselook, or Alt+Shift+U twice: the window was open all along
        widgets::hide_windows(&ctx, true, widgets::HideKeep::None);
        for _ in 0..3 {
            frame_beside(&ctx, &mut world, &mut st, &mut other, true, Vec::new());
        }
        widgets::hide_windows(&ctx, false, widgets::HideKeep::None);
        for _ in 0..3 {
            frame_beside(&ctx, &mut world, &mut st, &mut other, true, Vec::new());
        }
        assert!(
            !ctx.memory(|m| m.has_focus(search)),
            "shown again, the filter does not take the keyboard"
        );
        frame_beside(&ctx, &mut world, &mut st, &mut other, true, typed("w"));
        assert_eq!(st.search, "beach", "a movement key does not type into the filter");
        assert_eq!(other, "x");
    }

    /// RlvBehaviourToggleHandler<RLV_BHVR_SHOWINV>::onCommandToggle
    /// (indra/newview/rlvhandler.cpp): when the restriction starts, the list
    /// tab alone is left for the worn one and the outfit editor closes.
    #[test]
    fn rlva_showinv_start_leaves_the_list_tab_and_the_editor() {
        for (tab, left_on) in [(0, 0), (1, 2), (2, 2)] {
            let mut st = AppearanceUi {
                tab,
                editing: true,
                adding: true,
                ..Default::default()
            };
            st.follow_showinv(false);
            assert_eq!((st.tab, st.editing, st.adding), (tab, true, true), "no restriction");
            st.follow_showinv(true);
            assert_eq!((st.tab, st.editing, st.adding), (left_on, false, false), "from tab {tab}");
        }
    }

    /// What lasts with @showinv: the list tab refuses a selection
    /// (LLTabContainer::setTab on a disabled button) and the list of items
    /// to add stays closed (LLPanelOutfitEdit::showAddWearablesPanel); the
    /// gallery and the editor open as before.
    #[test]
    fn rlva_showinv_keeps_the_gallery_and_the_editor_reachable() {
        let mut st = AppearanceUi::restored(1);
        st.follow_showinv(true);
        assert_eq!(st.tab, 2);
        // the gallery is selected and stays
        st.tab = 0;
        st.follow_showinv(true);
        assert_eq!(st.tab, 0);
        // a request for the list keeps the tab shown
        st.open_outfit(Uuid::from_u128(7));
        st.follow_showinv(true);
        assert_eq!(st.tab, 0);
        st.open(2, false);
        st.follow_showinv(true);
        st.open(1, false);
        st.follow_showinv(true);
        assert_eq!(st.tab, 2);
        // the editor opens again, without its list of items to add
        st.open(2, true);
        st.adding = true;
        st.follow_showinv(true);
        assert_eq!((st.editing, st.adding), (true, false));
        // the release changes nothing by itself, and the list is back
        st.follow_showinv(false);
        assert_eq!((st.tab, st.editing), (2, true));
        st.open(1, false);
        st.follow_showinv(false);
        assert_eq!(st.tab, 1);
        // a second start is an event again
        st.editing = true;
        st.follow_showinv(true);
        assert_eq!((st.tab, st.editing), (2, false));
    }

    #[test]
    fn outfit_previews_fit_or_fill_without_distortion_or_overflow() {
        let frame = egui::Rect::from_min_size(egui::pos2(20.0, 30.0), egui::vec2(240.0, 210.0));
        for size in [egui::vec2(240.0, 400.0), egui::vec2(400.0, 180.0), Vec2::splat(256.0), frame.size()] {
            for fill in [false, true] {
                let (rect, uv) = preview_rects(frame, size, fill);
                assert!(frame.expand(1e-4).contains_rect(rect), "{size:?}, fill={fill}: {rect:?}");
                assert_eq!(rect.center(), frame.center());
                assert_eq!(uv.center(), egui::pos2(0.5, 0.5));
                assert!(uv.min.x >= 0.0 && uv.min.y >= 0.0 && uv.max.x <= 1.0 && uv.max.y <= 1.0);
                let source = size * uv.size();
                assert!((source.x / source.y - rect.width() / rect.height()).abs() < 1e-5);
                if fill {
                    assert_eq!(rect, frame);
                    assert!((uv.width().max(uv.height()) - 1.0).abs() < 1e-5);
                } else {
                    assert_eq!(uv.min, egui::Pos2::ZERO);
                    assert_eq!(uv.max, egui::pos2(1.0, 1.0));
                    assert!((rect.width() - frame.width()).abs() < 1e-4 || (rect.height() - frame.height()).abs() < 1e-4);
                }
            }
        }
        let (_, portrait) = preview_rects(frame, egui::vec2(240.0, 400.0), true);
        assert_eq!(portrait.min.x, 0.0);
        assert!(portrait.min.y > 0.0);
        let (_, landscape) = preview_rects(frame, egui::vec2(400.0, 180.0), true);
        assert!(landscape.min.x > 0.0);
        assert_eq!(landscape.min.y, 0.0);
    }

    #[test]
    fn the_outfit_sort_defaults_to_name_and_is_saved() {
        use crate::settings::Settings;
        use crate::world::outfit_folders::{Sort, SortBy};
        let old: Settings = serde_json::from_str("{}").expect("old settings");
        assert_eq!(old.appearance_outfit_sort, Sort::default());
        let sort = Sort {
            by: SortBy::Newest,
            favorites_first: true,
            images_first: false,
        };
        let settings = Settings {
            appearance_outfit_sort: sort,
            ..Default::default()
        };
        let saved = serde_json::to_vec(&settings).expect("save settings");
        let restored: Settings = serde_json::from_slice(&saved).expect("restore settings");
        assert_eq!(restored.appearance_outfit_sort, sort);
    }

    #[test]
    fn outfit_previews_default_to_fit_and_remember_the_saved_choice() {
        use crate::settings::Settings;
        let old: Settings = serde_json::from_str("{}").expect("old settings");
        assert!(!old.appearance_fill_previews);
        for fill in [true, false] {
            let settings = Settings {
                appearance_fill_previews: fill,
                ..Default::default()
            };
            let saved = serde_json::to_vec(&settings).expect("save settings");
            let restored: Settings = serde_json::from_slice(&saved).expect("restore settings");
            assert_eq!(restored.appearance_fill_previews, fill);
        }
    }

    #[test]
    fn appearance_xml_menu_disables_export_until_own_appearance_is_available() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(1);
        model::seed_demo(&mut world.inventory, world.agent_id);
        let mut state = AppearanceUi::default();
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut state, None);
        }
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique("appearance_xml_demo"), true));
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut state, None);
        }
        assert!(!crate::world::appearance_xml::ready(&world));
        assert!(click_menu(&ctx, &mut world, &mut state, aurora_i18n::tr!("appearance-xml-export-mine")).is_empty());
        assert!(!state.json.busy());
    }

    #[test]
    fn appearance_reopens_on_the_tab_shown_at_exit() {
        use crate::settings::Settings;
        let old: Settings = serde_json::from_str("{}").expect("old settings");
        assert_eq!(AppearanceUi::restored(old.appearance_tab).tab, 0, "the gallery by default");
        for tab in 0..3usize {
            let settings = Settings {
                appearance_tab: u8::try_from(tab).expect("tab"),
                ..Default::default()
            };
            let saved = serde_json::to_vec(&settings).expect("save settings");
            let restored: Settings = serde_json::from_slice(&saved).expect("restore settings");
            assert_eq!(AppearanceUi::restored(restored.appearance_tab).tab, tab);
        }
        assert_eq!(AppearanceUi::restored(9).tab, 2, "an unknown tab falls back to the last one");
    }

    #[test]
    fn change_outfit_keeps_the_outfit_view_in_use() {
        for (from, to) in [(0, 0), (1, 1), (2, 0)] {
            let mut st = AppearanceUi::restored(from);
            st.editing = true;
            st.open_outfits();
            assert_eq!((st.tab, st.editing), (to, false), "from tab {from}");
        }
    }

    #[test]
    fn the_sort_menu_sets_each_order_and_both_toggles() {
        use crate::world::outfit_folders::SortBy;
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        let mut st = AppearanceUi::default();
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        let rect = ctx.memory(|m| m.area_rect(egui::Id::unique("appearance"))).expect("appearance");
        // the sort button ends the row of the filter
        let filter = label_position(&ctx, &mut world, &mut st, aurora_i18n::tr!("ui-appearance-filter-outfits"));
        let button = egui::pos2(rect.right() - 28.0, filter.y);
        let open = |ctx: &egui::Context, world: &mut World, st: &mut AppearanceUi| {
            let none = egui::Modifiers::NONE;
            modified_click(ctx, world, st, button, none, egui::PointerButton::Primary);
            for _ in 0..4 {
                draw(ctx, world, st, None);
            }
        };
        for (label, by) in [
            (aurora_i18n::tr!("ui-appearance-date-newest-first"), SortBy::Newest),
            (aurora_i18n::tr!("ui-appearance-date-oldest-first"), SortBy::Oldest),
            (aurora_i18n::tr!("ui-appearance-name-z-a"), SortBy::NameDescending),
            (aurora_i18n::tr!("ui-appearance-name-a-z"), SortBy::NameAscending),
        ] {
            open(&ctx, &mut world, &mut st);
            click_menu(&ctx, &mut world, &mut st, label);
            assert_eq!(st.sort.by, by, "{label}");
        }
        for expected in [true, false] {
            open(&ctx, &mut world, &mut st);
            click_menu(&ctx, &mut world, &mut st, aurora_i18n::tr!("ui-appearance-favorites-to-top"));
            assert_eq!(st.sort.favorites_first, expected);
            open(&ctx, &mut world, &mut st);
            click_menu(&ctx, &mut world, &mut st, aurora_i18n::tr!("ui-appearance-images-to-top"));
            assert_eq!(st.sort.images_first, expected);
            assert_eq!(st.sort.by, SortBy::NameAscending, "the toggles keep the order");
        }
    }

    #[test]
    fn outfit_preview_option_toggles_both_ways_in_the_gallery_menu() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        let mut st = AppearanceUi::default();
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        let click = |st: &mut AppearanceUi, world: &mut World, pos| {
            for pressed in [true, false] {
                draw_input(
                    &ctx,
                    world,
                    st,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                        events: vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: Default::default(),
                            },
                        ],
                        ..Default::default()
                    },
                );
            }
        };
        let rect = ctx.memory(|m| m.area_rect(egui::Id::unique("appearance"))).expect("appearance");
        // The options button is left of the count, in the row above the footer.
        let count = aurora_i18n::tr!("outfit-count", count = 4usize);
        let pos = label_position(&ctx, &mut world, &mut st, &count);
        let label = aurora_i18n::tr!("ui-appearance-fill-previews");
        for fill in [true, false] {
            click(&mut st, &mut world, egui::pos2(rect.left() + 20.0, pos.y));
            let pos = menu_label_position(&ctx, &mut world, &mut st, label);
            click(&mut st, &mut world, pos);
            assert_eq!(st.fill_previews, fill);
        }
    }

    /// A refused outfit change (no capabilities in the region just entered)
    /// used to leave the current outfit unloaded: "still loading" for every
    /// later change while the Appearance window stayed closed.
    #[test]
    fn a_refused_outfit_change_loads_the_outfit_again() {
        use crate::world::inventory::FetchState;
        let mut inv = crate::world::inventory::Inventory::default();
        let agent = crate::demo::DEMO_AGENT;
        model::seed_demo(&mut inv, agent);
        let cof = model::cof(&inv).expect("current outfit");
        let mut st = AppearanceUi::default();
        st.refresh(&mut inv);
        assert_eq!(inv.folders[&cof].state, FetchState::Fetching);
        assert!(inv.queue.contains(&(cof, false)));
        assert!(model::plan(&inv, Action::Add(Uuid::from_u128(723)), &HashMap::new()).is_err());
        // the fetch failed too, and a link target is missing: the next
        // refused change asks for both
        inv.queue.clear();
        inv.failed(&[cof]);
        let target = model::folder_links(&inv, cof)
            .into_iter()
            .find(|l| !l.folder)
            .expect("COF link")
            .target;
        inv.items.remove(&target);
        let commands = st.reload(&mut inv, agent, &HashSet::new());
        assert!(inv.queue.contains(&(cof, false)));
        assert!(
            commands
                .iter()
                .any(|c| matches!(c, aurora_net::NetCommand::FetchItems { items, .. } if items.contains(&target)))
        );
    }

    /// A refused outfit change reads the outfit folders again: one that
    /// failed is asked for again, unless the background retry owns it.
    #[test]
    fn a_refused_outfit_change_rearms_failed_outfits_but_not_owned_retries() {
        use crate::world::inventory::FetchState;
        let mut inv = crate::world::inventory::Inventory::default();
        model::seed_demo(&mut inv, crate::demo::DEMO_AGENT);
        let kept = [
            model::cof(&inv),
            model::system_folder(&inv, model::FT_MY_OUTFITS),
            model::base(&inv),
        ];
        let mut outfits: Vec<Uuid> = inv
            .folders
            .values()
            .filter(|f| matches!(f.info.type_default, 46..=48) && !kept.contains(&Some(f.info.id)))
            .map(|f| f.info.id)
            .collect();
        outfits.sort_unstable();
        let [failed, owned, ..] = outfits[..] else {
            panic!("the demo inventory has two outfits besides the base one");
        };
        for id in [failed, owned] {
            inv.folders.get_mut(&id).expect("outfit").state = FetchState::Failed;
        }
        inv.retrying_folders.insert(owned);
        AppearanceUi::default().refresh(&mut inv);
        assert_eq!(inv.folders[&failed].state, FetchState::Unknown);
        assert_eq!(inv.folders[&owned].state, FetchState::Failed);
    }

    #[test]
    fn wearable_rows_precede_attachments_in_outfits_worn_and_editor() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let palette = crate::theme::Theme::default().palette();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = crate::demo::DEMO_AGENT;
        model::seed_demo(&mut world.inventory, world.agent_id);
        model::seed_demo_wearables(&mut world.inventory, world.agent_id);
        // Polish names these boots as it does the shoes, a system wearable
        let boots = world.inventory.items.get_mut(&Uuid::from_u128(720)).expect("the boots");
        boots.name = "Attached boots".into();
        let folder = Uuid::from_u128(705);
        for view in 0..3 {
            let mut st = AppearanceUi::default();
            st.open_outfit(folder);
            let mut render = || {
                let mut output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 1600.0))),
                        ..Default::default()
                    },
                    |ui| {
                        ui.set_width(600.0);
                        if view == 0 {
                            let entry = Entry {
                                id: folder,
                                depth: 0,
                                group: false,
                                outfits: 0,
                            };
                            outfit_list(
                                ui,
                                &palette,
                                &world,
                                &mut st,
                                &[entry],
                                &[folder],
                                model::base(&world.inventory),
                                &mut vec![],
                            );
                        } else {
                            worn_list(ui, &palette, &world, &mut st, &mut vec![], view == 2);
                        }
                    },
                );
                output.textures_delta.clear();
                output
            };
            for _ in 0..3 {
                render();
            }
            let output = render();
            let y = |id| {
                let name = &world.inventory.items[&Uuid::from_u128(id)].name;
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text().starts_with(name) => Some(text.pos.y),
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing {name} in view {view}"))
            };
            // The real row painter must show every system wearable above every attachment.
            for link in model::folder_links(&world.inventory, folder) {
                let item = &world.inventory.items[&link.target];
                if matches!(item.asset_type, 5 | 13) && view != 2 {
                    for attachment in [717, 718, 719, 720, 721] {
                        assert!(
                            y(item.id.as_u128()) < y(attachment),
                            "{} below attachment in view {view}",
                            item.name
                        );
                    }
                }
            }
            if view != 0 {
                assert!(y(725) < y(724) && y(724) < y(714), "tattoo layers reversed in view {view}");
            }
        }
    }

    #[test]
    fn outfits_worn_and_editor_show_actual_attachment_points() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let palette = crate::theme::Theme::default().palette();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = crate::demo::DEMO_AGENT;
        model::seed_demo(&mut world.inventory, world.agent_id);
        let folder = model::cof(&world.inventory).expect("current outfit");
        world.objects.upsert(1, crate::demo::action_avatar(false));
        for (item, point) in [(717, 2), (721, 32)] {
            let mut object = crate::demo::hud::object(point, false);
            object.full_id = Uuid::from_u128(item);
            object.name_values = format!("AttachItemID STRING RW SV {}", object.full_id);
            world.objects.upsert(1, object);
        }
        for view in 0..3 {
            let mut st = AppearanceUi::default();
            st.open_outfit(folder);
            st.edit_tab = 1;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(430.0);
                if view == 0 {
                    let entry = Entry {
                        id: folder,
                        depth: 0,
                        group: false,
                        outfits: 0,
                    };
                    outfit_list(
                        ui,
                        &palette,
                        &world,
                        &mut st,
                        &[entry],
                        &[folder],
                        model::base(&world.inventory),
                        &mut vec![],
                    );
                } else {
                    worn_list(ui, &palette, &world, &mut st, &mut vec![], view == 2);
                }
            });
            output.textures_delta.clear();
            for label in [
                aurora_i18n::tr!(
                    "ui-appearance-items-worn-on",
                    value0 = "",
                    name = aurora_i18n::tr!("ui-appearance-items-skull")
                ),
                aurora_i18n::tr!(
                    "ui-appearance-items-worn-on",
                    value0 = "HUD : ",
                    name = aurora_i18n::tr!("ui-appearance-items-top-right")
                ),
            ] {
                assert!(
                    output
                        .shapes
                        .iter()
                        .any(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == label)),
                    "missing attachment label in view {view}: {label}"
                );
            }
        }
    }

    pub(super) fn draw(ctx: &egui::Context, world: &mut World, st: &mut AppearanceUi, key: Option<egui::Key>) -> Vec<Action> {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
            ..Default::default()
        };
        if let Some(key) = key {
            input.events.push(egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            });
        }
        draw_input(ctx, world, st, input)
    }

    fn draw_input(ctx: &egui::Context, world: &mut World, st: &mut AppearanceUi, input: egui::RawInput) -> Vec<Action> {
        draw_output(ctx, world, st, input).0
    }

    fn modified_click(
        ctx: &egui::Context,
        world: &mut World,
        st: &mut AppearanceUi,
        pos: egui::Pos2,
        modifiers: egui::Modifiers,
        button: egui::PointerButton,
    ) -> Vec<Action> {
        let mut actions = Vec::new();
        for pressed in [true, false] {
            actions.extend(draw_input(
                ctx,
                world,
                st,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                    time: Some(ctx.input(|i| i.time) + 0.4),
                    events: vec![
                        egui::Event::ModifiersChanged(modifiers),
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button,
                            pressed,
                            modifiers,
                        },
                    ],
                    ..Default::default()
                },
            ));
        }
        actions
    }

    fn outfit_position(ctx: &egui::Context, world: &mut World, st: &mut AppearanceUi, id: Uuid) -> egui::Pos2 {
        let name = world.inventory.folders[&id].info.name.clone();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
            ..Default::default()
        };
        // The current outfit also names the banner above the scroll area.
        // The row/tile has the smaller, scrolling clip rectangle.
        let pos = draw_output(ctx, world, st, input)
            .1
            .iter()
            .filter_map(|s| text_position(&s.shape, &name).map(|pos| (s.clip_rect.height(), pos)))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .expect("outfit row/tile")
            .1;
        pos + if st.tab == 0 { egui::vec2(10.0, -50.0) } else { Vec2::ZERO }
    }

    #[test]
    fn appearance_multiselection_pointer_events_and_bulk_buttons_in_both_views() {
        for tab in [0, 1] {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let _icons = icons::Icons::load(&ctx, None);
            let mut world = wardrobe(0);
            for (id, name) in [(702, "00 Empty"), (703, "01 Base"), (704, "02 Accessories"), (705, "03 Current")] {
                world
                    .inventory
                    .folders
                    .get_mut(&Uuid::from_u128(id))
                    .expect("fixture outfit")
                    .info
                    .name = name.into();
            }
            world.inventory.generation += 1;
            let mut st = AppearanceUi { tab, ..Default::default() };
            for _ in 0..5 {
                draw(&ctx, &mut world, &mut st, None);
            }
            let order = st.shown_outfits(&world.inventory);
            let first = order.iter().position(|id| *id == Uuid::from_u128(702)).expect("empty outfit");
            for (step, (index, modifiers)) in [
                (first, egui::Modifiers::NONE),
                (2, egui::Modifiers::CTRL),
                (1, egui::Modifiers::SHIFT),
            ]
            .into_iter()
            .enumerate()
            {
                let pos = outfit_position(&ctx, &mut world, &mut st, order[index]);
                assert!(modified_click(&ctx, &mut world, &mut st, pos, modifiers, egui::PointerButton::Primary).is_empty());
                let expected = match step {
                    0 => vec![order[first]],
                    1 => vec![order[first], order[2]],
                    _ => order[1..=2].to_vec(),
                };
                assert_eq!(st.outfit_selection.ordered(&order), expected, "view {tab}, click {index}");
                for _ in 0..4 {
                    draw(&ctx, &mut world, &mut st, None);
                }
            }
            for (label, append) in [(aurora_i18n::tr!("common-add"), true), (aurora_i18n::tr!("common-wear"), false)] {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                    ..Default::default()
                };
                let pos = draw_output(&ctx, &mut world, &mut st, input)
                    .1
                    .iter()
                    .filter_map(|s| text_position(&s.shape, label))
                    .max_by(|a, b| a.y.total_cmp(&b.y))
                    .expect("footer button");
                let actions = modified_click(&ctx, &mut world, &mut st, pos, egui::Modifiers::NONE, egui::PointerButton::Primary);
                assert!(
                    matches!(actions.as_slice(), [Action::WearOutfits { folders, append: actual }]
                    if *actual == append && folders == &order[1..=2]),
                    "view {tab}: {actions:?}"
                );
                assert!(model::plan(&world.inventory, actions[0].clone(), &HashMap::new()).is_ok());
            }
            let pos = outfit_position(&ctx, &mut world, &mut st, order[1]);
            modified_click(
                &ctx,
                &mut world,
                &mut st,
                pos,
                egui::Modifiers::NONE,
                egui::PointerButton::Secondary,
            );
            assert_eq!(st.outfit_selection.ordered(&order), order[1..=2]);
            for _ in 0..4 {
                draw(&ctx, &mut world, &mut st, None);
            }
            let pos = menu_label_position(
                &ctx,
                &mut world,
                &mut st,
                aurora_i18n::tr!("ui-appearance-gallery-add-to-your-outfit"),
            );
            let actions = modified_click(&ctx, &mut world, &mut st, pos, egui::Modifiers::NONE, egui::PointerButton::Primary);
            assert!(
                matches!(actions.as_slice(), [Action::WearOutfits { folders, append: true }] if folders == &order[1..=2]),
                "{actions:?}"
            );
        }
    }

    #[test]
    fn appearance_multiselection_filtering_clears_hidden_actions_and_rechecks_loading() {
        let mut world = wardrobe(0);
        let mut st = AppearanceUi::default();
        st.demo_multiselection();
        let order = st.shown_outfits(&world.inventory);
        let ids = st.outfit_selection.ordered(&order);
        assert!(st.selection_info(&world.inventory, ids.clone()).1);
        st.refresh(&mut world.inventory);
        assert!(!st.selection_info(&world.inventory, ids.clone()).1);
        world.inventory.folders.get_mut(&ids[0]).expect("folder").state = crate::world::inventory::FetchState::Fetching;
        world.inventory.generation += 1;
        assert!(!st.selection_info(&world.inventory, ids).1);
        st.search = "no matching outfit".into();
        assert!(st.shown_outfits(&world.inventory).is_empty());
        assert!(st.outfit_selection.ordered(&order).is_empty());
        assert!(!st.selection_info(&world.inventory, vec![]).1);
    }

    fn text_position(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(text) if text.galley.text().starts_with(label) => Some(text.pos + egui::vec2(3.0, 5.0)),
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| text_position(s, label)),
            _ => None,
        }
    }

    fn label_position(ctx: &egui::Context, world: &mut World, st: &mut AppearanceUi, label: &str) -> egui::Pos2 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
            ..Default::default()
        };
        let shapes = draw_output(ctx, world, st, input).1;
        // the whole text before a longer one, and the lower of two: the title
        // names the worn outfit, which can have the name of an item
        shapes
            .iter()
            .filter_map(|s| menu_text_position(&s.shape, label))
            .max_by(|a, b| a.y.total_cmp(&b.y))
            .or_else(|| shapes.iter().find_map(|s| text_position(&s.shape, label)))
            .expect(label)
    }

    /// `label_position` in an open menu: its row rather than a button of the
    /// same name that the menu covers. A menu is clipped to the screen, the
    /// window's widgets to the window. The label must be the row's whole
    /// text.
    fn menu_label_position(ctx: &egui::Context, world: &mut World, st: &mut AppearanceUi, label: &str) -> egui::Pos2 {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0));
        let input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        draw_output(ctx, world, st, input)
            .1
            .iter()
            .filter(|s| s.clip_rect.contains_rect(screen))
            .find_map(|s| menu_text_position(&s.shape, label))
            .expect(label)
    }

    /// `text_position` on the whole text of a menu row, so that "Edit" does
    /// not find "Edit outfit" whichever is drawn first.
    fn menu_text_position(shape: &egui::Shape, label: &str) -> Option<egui::Pos2> {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos + egui::vec2(3.0, 5.0)),
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|s| menu_text_position(s, label)),
            _ => None,
        }
    }

    pub(super) fn draw_output(
        ctx: &egui::Context,
        world: &mut World,
        st: &mut AppearanceUi,
        input: egui::RawInput,
    ) -> (Vec<Action>, Vec<egui::epaint::ClippedShape>) {
        let mut actions = Vec::new();
        let mut output = ctx.run_ui(input, |ui| {
            actions = show(
                ui.ctx(),
                &crate::theme::Theme::default().palette(),
                world,
                st,
                &mut true,
                41_748,
                &HashMap::new(),
            );
        });
        // Headless tests do not submit texture uploads to a renderer.
        output.textures_delta.clear();
        (actions, output.shapes)
    }

    #[test]
    fn a_current_outfit_header_faux_bold_uses_the_same_pixel_aligned_origin() {
        fn collect(shape: &egui::Shape, name: &str, positions: &mut Vec<egui::Pos2>) {
            match shape {
                egui::Shape::Text(text) if text.galley.text() == name => positions.push(text.pos),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, name, positions)),
                _ => {}
            }
        }

        for ppp in [0.75, 0.9, 1.0, 1.25, 1.5, 2.0] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(ppp);
            crate::theme::Theme::default().apply(&ctx, ppp);
            assert!(!crate::ui::fonts::has_semibold(&ctx), "fresh context uses faux bold at {ppp}");
            let _icons = icons::Icons::load(&ctx, None);
            let mut world = wardrobe(0);
            let current = model::base(&world.inventory).expect("current outfit");
            let name = "Faux bold alignment outfit";
            world.inventory.folders.get_mut(&current).expect("outfit").info.name = name.into();
            world.inventory.generation += 1;
            let entry = Entry {
                id: current,
                depth: 0,
                group: false,
                outfits: 0,
            };
            let mut st = AppearanceUi::default();
            let p = crate::theme::Theme::default().palette();
            let mut expected_offset = 0.0;
            let mut output = egui::FullOutput::default();
            for _ in 0..2 {
                output = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(800.0, 500.0))),
                        ..Default::default()
                    },
                    |ui| {
                        ui.set_width(600.0);
                        expected_offset = widgets::faux_bold_offset(ui).expect("faux bold").x;
                        outfit_list(
                            ui,
                            &p,
                            &world,
                            &mut st,
                            std::slice::from_ref(&entry),
                            &[current],
                            Some(current),
                            &mut vec![],
                        );
                    },
                );
                // Headless tests do not submit texture uploads to a renderer.
                output.textures_delta.clear();
            }
            let mut positions = Vec::new();
            for shape in &output.shapes {
                collect(&shape.shape, name, &mut positions);
            }
            positions.sort_by(|a, b| a.x.total_cmp(&b.x));
            assert_eq!(positions.len(), 2, "two header text shapes at {ppp}: {positions:?}");
            assert!(
                (positions[0].y - positions[1].y).abs() < 0.01,
                "same baseline at {ppp}: {positions:?}"
            );
            assert!(
                ((positions[1].x - positions[0].x) - expected_offset).abs() < 0.01,
                "one faux-bold pixel at {ppp}: {positions:?}, offset {expected_offset}"
            );
        }
    }

    #[test]
    fn save_as_suggests_an_editable_name_for_an_existing_unicode_outfit() {
        let mut inv = crate::world::inventory::Inventory::default();
        model::seed_demo(&mut inv, Uuid::from_u128(1));
        let id = model::base(&inv).expect("saved outfit");
        inv.folders.get_mut(&id).expect("outfit folder").info.name = "花見コーデ".into();

        let mut st = AppearanceUi::default();
        st.begin_save_as(&inv);

        let name = st.save_as.expect("Save as dialog");
        assert!(!name.is_empty() && !name.contains('?'));
        assert!(crate::text_validation::Policy::Ascii.accepts(&name));
        assert_eq!(inv.folders[&id].info.name, "花見コーデ");
    }

    #[test]
    fn floater_stays_compact_and_save_as_rejects_empty_names() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        let mut st = AppearanceUi::default();
        for _ in 0..80 {
            draw(&ctx, &mut world, &mut st, None);
        }
        let rect = ctx.memory(|m| m.area_rect(egui::Id::unique("appearance"))).expect("floater");
        assert!(rect.width() < 620.0 && rect.height() < 720.0, "{rect:?}");
        st.save_as = Some("   ".into());
        draw(&ctx, &mut world, &mut st, None);
        assert!(draw(&ctx, &mut world, &mut st, Some(egui::Key::Enter)).is_empty());
        assert!(st.save_as.is_some());
        st.save_as = Some(" Tenue de test ".into());
        let actions = draw(&ctx, &mut world, &mut st, Some(egui::Key::Enter));
        assert!(matches!(&actions[..],[Action::Save(Some(name))] if name=="Tenue de test"));
        assert!(st.save_as.is_none());
    }

    /// The list used to take the window's height minus a fixed guess of the
    /// rows beneath it; once those rows wrapped (a narrow window, French
    /// labels) the window grew to fit them, the list took the new room, and
    /// the window grew again at every frame, while dragging and after.
    #[test]
    fn narrow_window_keeps_its_height_with_an_empty_gallery() {
        for (edge, delta) in [((1.0, 0.5), Vec2::new(-250.0, 0.0)), ((1.0, 1.0), Vec2::new(-250.0, -300.0))] {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let _icons = icons::Icons::load(&ctx, None);
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
            let mut st = AppearanceUi {
                search: "no outfit has this name".into(),
                ..Default::default()
            };
            let area = || ctx.memory(|m| m.area_rect(egui::Id::unique("appearance"))).expect("floater");
            for _ in 0..10 {
                draw(&ctx, &mut world, &mut st, None);
            }
            let rect = area();
            assert_eq!(rect.height(), 650.0, "opens at its default height");
            // just inside the grabbed edge or corner
            let grab = rect.min + rect.size() * Vec2::new(edge.0, edge.1) - Vec2::new(1.0, if edge.1 == 1.0 { 1.0 } else { 0.0 });
            let input = |pos: egui::Pos2, pressed: Option<bool>| egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                events: std::iter::once(egui::Event::PointerMoved(pos))
                    .chain(pressed.map(|pressed| egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    }))
                    .collect(),
                ..Default::default()
            };
            draw_input(&ctx, &mut world, &mut st, input(grab, None));
            draw_input(&ctx, &mut world, &mut st, input(grab, Some(true)));
            for i in 1..=40 {
                draw_input(&ctx, &mut world, &mut st, input(grab + delta * (i as f32 / 20.0).min(1.0), None));
            }
            let dragged = area();
            // egui rounds each edge to 1/32 of a point
            assert!(
                (dragged.width() - 390.0).abs() <= 1.0 / 32.0,
                "down to its minimum width: {dragged:?}"
            );
            draw_input(&ctx, &mut world, &mut st, input(grab + delta, Some(false)));
            for _ in 0..20 {
                draw(&ctx, &mut world, &mut st, None);
            }
            let rest = area();
            assert_eq!(rest.size(), dragged.size(), "the window stops where it was released");
            assert!(rest.height() <= rect.height() + 0.5, "{edge:?}: {rect:?} -> {rest:?}");
        }
    }

    /// #6027: the Worn tab with Temporary attachments opened keeps its size,
    /// the list making room for the section, and the section shows.
    #[test]
    fn worn_tab_keeps_its_size_with_temporary_attachments_open() {
        for scale in [1.0, 1.1, 1.15, 1.25, 1.35] {
            let (before, sizes, shown) = worn_tab_with_temporary_attachments_open(scale);
            assert!(shown, "scale {scale}: the section's line is inside the window");
            assert!(
                sizes.windows(2).all(|w| w[0] == w[1]),
                "scale {scale}: {before:?} -> {:?} … {:?}",
                sizes[0],
                sizes[59]
            );
            assert_eq!(
                sizes[59],
                before.size(),
                "scale {scale}: opening the section leaves the window as it was"
            );
        }
    }

    /// The window's rect before, its sizes over the 60 frames after the
    /// section is opened, and whether its empty line is then inside it.
    fn worn_tab_with_temporary_attachments_open(scale: f32) -> (egui::Rect, Vec<Vec2>, bool) {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, scale);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        let mut st = AppearanceUi {
            tab: 2,
            ..Default::default()
        };
        let area = |ctx: &egui::Context| ctx.memory(|m| m.area_rect(egui::Id::unique("appearance"))).expect("floater");
        for _ in 0..10 {
            draw(&ctx, &mut world, &mut st, None);
        }
        let before = area(&ctx);
        let title = aurora_i18n::tr!("ui-appearance-temporary-items", count = 0).to_string();
        let pos = label_position(&ctx, &mut world, &mut st, &title);
        for pressed in [true, false] {
            draw_input(
                &ctx,
                &mut world,
                &mut st,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                    events: vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                    ..Default::default()
                },
            );
        }
        let mut sizes = Vec::new();
        for _ in 0..60 {
            draw(&ctx, &mut world, &mut st, None);
            sizes.push(area(&ctx).size());
        }
        let label = aurora_i18n::tr!("ui-appearance-no-temporary-items").to_string();
        let line = label_position(&ctx, &mut world, &mut st, &label);
        let shown = area(&ctx).contains(line);
        (before, sizes, shown)
    }

    #[test]
    fn right_click_outfit_item_opens_a_persistent_menu() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        let target = Uuid::from_u128(723);
        let links: Vec<_> = world.inventory.folders[&Uuid::from_u128(704)]
            .items
            .iter()
            .copied()
            .filter(|id| world.inventory.items[id].asset_id == target)
            .collect();
        world.inventory.folders.get_mut(&Uuid::from_u128(704)).expect("outfit").items = links;
        let mut st = AppearanceUi::default();
        st.open_outfit(Uuid::from_u128(704));
        st.reveal_outfit = None; // keep preceding headings visible for these item clicks
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        let label = world.inventory.items[&Uuid::from_u128(723)].name.clone();
        let pos = label_position(&ctx, &mut world, &mut st, &label);
        for pressed in [true, false] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                events: vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Secondary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
                ..Default::default()
            };
            draw_input(&ctx, &mut world, &mut st, input);
        }
        assert!(st.item_selected(Uuid::from_u128(704), Uuid::from_u128(723)), "clicked outfit item");
        assert!(egui::Popup::is_any_open(&ctx), "right-click menu");
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        assert!(egui::Popup::is_any_open(&ctx), "menu must remain open");
    }

    #[test]
    fn worn_attachment_context_menu_offers_touch_edit_favorite_and_edit_outfit() {
        let item = Uuid::from_u128(717);
        for (label, expected) in [
            (aurora_i18n::tr!("ui-context-touch").to_string(), "touch"),
            (aurora_i18n::tr!("common-edit").to_string(), "edit"),
            (aurora_i18n::tr!("common-add-to-favorites").to_string(), "favorite"),
            (aurora_i18n::tr!("ui-context-edit-outfit").to_string(), "edit-outfit"),
        ] {
            let (ctx, mut world, mut st) = worn_objects(&[item]);
            let _icons = icons::Icons::load(&ctx, None);
            for _ in 0..4 {
                draw(&ctx, &mut world, &mut st, None);
            }
            let name = world.inventory.items[&item].name.clone();
            click_row(
                &ctx,
                &mut world,
                &mut st,
                &name,
                egui::Modifiers::NONE,
                egui::PointerButton::Secondary,
            );
            let actions = click_menu(&ctx, &mut world, &mut st, &label);
            match expected {
                "touch" => assert!(
                    matches!(crate::ui::context::take_requests(&ctx).as_slice(), [crate::ui::context::CtxAction::TouchWorn(id)] if *id == item),
                    "touch requests"
                ),
                "edit" => assert!(
                    matches!(crate::ui::context::take_requests(&ctx).as_slice(), [crate::ui::context::CtxAction::EditWorn(id)] if *id == item),
                    "edit requests"
                ),
                "favorite" => assert!(matches!(actions.as_slice(), [Action::Favorite(id)] if *id == item), "{actions:?}"),
                "edit-outfit" => assert!(st.editing, "Edit outfit opens the editor"),
                _ => unreachable!(),
            }
        }
    }

    /// The window tall enough for every worn item: which one is the last
    /// follows the language.
    fn tall_window(ctx: &egui::Context) {
        widgets::place_floater(ctx, "appearance", egui::pos2(18.0, 60.0), Vec2::new(580.0, 800.0));
    }

    /// A world where our avatar wears an object from each of `items`, with
    /// the Worn tab drawn.
    fn worn_objects(items: &[Uuid]) -> (egui::Context, World, AppearanceUi) {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = crate::demo::DEMO_AGENT;
        model::seed_demo(&mut world.inventory, world.agent_id);
        world.objects.upsert(1, crate::demo::action_avatar(false));
        for (n, item) in items.iter().enumerate() {
            let mut object = crate::demo::hud::object(2 + n as u8, false);
            object.full_id = Uuid::from_u128(80_000 + item.as_u128());
            object.name_values = format!("AttachItemID STRING RW SV {item}");
            object.update_flags |= crate::ui::context::flags::HANDLE_TOUCH;
            world.objects.upsert(1, object);
            assert!(items::worn_items(&world).contains(item));
        }
        tall_window(&ctx);
        let mut st = AppearanceUi::default();
        st.open(2, false);
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        (ctx, world, st)
    }

    fn rlva_command(world: &mut World, message: String) {
        let command = aurora_net::ChatMessage {
            from_name: String::new(),
            source_id: Uuid::from_u128(9000),
            owner_id: world.agent_id,
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message,
        };
        assert!(world.rlva.receive(&command), "{}", command.message);
    }

    /// Clicks Edit in the menu of the row `name` and returns what it asked.
    fn click_edit(ctx: &egui::Context, world: &mut World, st: &mut AppearanceUi, name: &str) -> Vec<crate::ui::context::CtxAction> {
        click_row(ctx, world, st, name, egui::Modifiers::NONE, egui::PointerButton::Secondary);
        click_menu(ctx, world, st, aurora_i18n::tr!("common-edit"));
        let requests = crate::ui::context::take_requests(ctx);
        if requests.is_empty() {
            assert!(egui::Popup::is_any_open(ctx), "a greyed Edit keeps the menu open");
            draw_input(
                ctx,
                world,
                st,
                egui::RawInput {
                    events: vec![egui::Event::Key {
                        key: egui::Key::Escape,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Default::default(),
                    }],
                    ..Default::default()
                },
            );
            for _ in 0..4 {
                draw(ctx, world, st, None);
            }
        }
        requests
    }

    /// get_is_item_editable (llinventoryfunctions.cpp): RlvActions::canEdit
    /// greys Edit on a worn attachment under `@edit`, `@editattach` and
    /// `@editobj:<id>`, and the release enables it again.
    #[test]
    fn worn_attachment_edit_is_greyed_under_rlva_edit_restrictions() {
        let item = Uuid::from_u128(717);
        let object = Uuid::from_u128(80_717);
        for behaviour in ["edit".to_string(), "editattach".into(), format!("editobj:{object}")] {
            let (ctx, mut world, mut st) = worn_objects(&[item]);
            let _icons = icons::Icons::load(&ctx, None);
            for _ in 0..4 {
                draw(&ctx, &mut world, &mut st, None);
            }
            world.rlva.configure(true);
            let name = world.inventory.items[&item].name.clone();
            let edit = |requests: &[crate::ui::context::CtxAction]| matches!(requests, [crate::ui::context::CtxAction::EditWorn(id)] if *id == item);
            assert!(
                edit(&click_edit(&ctx, &mut world, &mut st, &name)),
                "{behaviour}: Edit before the restriction"
            );
            rlva_command(&mut world, format!("@{behaviour}=n"));
            assert!(
                click_edit(&ctx, &mut world, &mut st, &name).is_empty(),
                "@{behaviour} must grey Edit"
            );
            rlva_command(&mut world, format!("@{behaviour}=y"));
            assert!(
                edit(&click_edit(&ctx, &mut world, &mut st, &name)),
                "{behaviour}: Edit after the release"
            );
        }
    }

    /// LLAgentWearables::isWearableModifiable: Edit is greyed on a worn
    /// clothing item without the modify right, in the Worn tab and in the
    /// outfit editor's rows.
    #[test]
    fn worn_clothing_edit_is_greyed_without_modify() {
        use crate::world::inventory::actions::MODIFY;
        let item = Uuid::from_u128(714);
        for editor in [false, true] {
            let (ctx, mut world, mut st) = worn_objects(&[]);
            let _icons = icons::Icons::load(&ctx, None);
            assert_eq!(world.inventory.items[&item].asset_type, 5, "a clothing item");
            st.open(2, editor);
            for _ in 0..4 {
                draw(&ctx, &mut world, &mut st, None);
            }
            let name = world.inventory.items[&item].name.clone();
            world.inventory.items.get_mut(&item).expect("item").owner_mask &= !MODIFY;
            assert!(
                click_edit(&ctx, &mut world, &mut st, &name).is_empty(),
                "editor={editor}: a no-modify item must grey Edit"
            );
            world.inventory.items.get_mut(&item).expect("item").owner_mask |= MODIFY;
            assert!(
                matches!(click_edit(&ctx, &mut world, &mut st, &name).as_slice(), [crate::ui::context::CtxAction::EditWorn(id)] if *id == item),
                "editor={editor}: Edit with the modify right"
            );
        }
    }

    /// LLWearingContextMenu::updateMenuItemsVisibility: with several worn
    /// items selected, Touch (attachments alone) and Edit stay in the menu,
    /// greyed.
    #[test]
    fn several_worn_items_show_touch_and_edit_greyed() {
        let objects = [Uuid::from_u128(717), Uuid::from_u128(720)];
        let clothing = [Uuid::from_u128(714), Uuid::from_u128(715)];
        for (selected, touch) in [(objects, true), (clothing, false)] {
            let (ctx, mut world, mut st) = worn_objects(&objects);
            let _icons = icons::Icons::load(&ctx, None);
            let kind = if touch { 6 } else { 5 };
            assert!(selected.iter().all(|id| world.inventory.items[id].asset_type == kind));
            for _ in 0..4 {
                draw(&ctx, &mut world, &mut st, None);
            }
            let names = selected.map(|id| world.inventory.items[&id].name.clone());
            click_row(
                &ctx,
                &mut world,
                &mut st,
                &names[0],
                egui::Modifiers::NONE,
                egui::PointerButton::Primary,
            );
            click_row(
                &ctx,
                &mut world,
                &mut st,
                &names[1],
                egui::Modifiers::CTRL,
                egui::PointerButton::Primary,
            );
            click_row(
                &ctx,
                &mut world,
                &mut st,
                &names[0],
                egui::Modifiers::NONE,
                egui::PointerButton::Secondary,
            );
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0));
            let in_menu = |world: &mut World, st: &mut AppearanceUi, label: &str| {
                let input = egui::RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                };
                draw_output(&ctx, world, st, input)
                    .1
                    .iter()
                    .any(|s| s.clip_rect.contains_rect(screen) && menu_text_position(&s.shape, label).is_some())
            };
            let touch_label = aurora_i18n::tr!("ui-context-touch");
            assert_eq!(in_menu(&mut world, &mut st, touch_label), touch, "Touch for attachments alone");
            for label in [touch_label, aurora_i18n::tr!("common-edit")] {
                if !in_menu(&mut world, &mut st, label) {
                    continue;
                }
                assert!(click_menu(&ctx, &mut world, &mut st, label).is_empty(), "{label}");
                assert!(crate::ui::context::take_requests(&ctx).is_empty(), "{label} is greyed for several");
                assert!(egui::Popup::is_any_open(&ctx), "{label}: a greyed row keeps the menu open");
            }
        }
    }

    #[test]
    fn add_from_context_menu_dispatches_one_action_for_objects_and_clothes() {
        for item in [Uuid::from_u128(722), Uuid::from_u128(723)] {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let _icons = icons::Icons::load(&ctx, None);
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
            let folder = Uuid::from_u128(704);
            let mut link = world.inventory.items[&world.inventory.folders[&folder].items[0]].clone();
            link.asset_id = item;
            link.name = world.inventory.items[&item].name.clone();
            link.id = Uuid::from_u128(990);
            let first = link.id;
            world.inventory.items.insert(first, link.clone());
            link.id = Uuid::from_u128(991);
            let second = link.id;
            world.inventory.items.insert(second, link);
            world.inventory.folders.get_mut(&folder).expect("outfit").items = vec![first, second];
            let mut st = AppearanceUi::default();
            st.open_outfit(folder);
            st.reveal_outfit = None;
            for _ in 0..4 {
                draw(&ctx, &mut world, &mut st, None);
            }
            let mut actions = Vec::new();
            let label = world.inventory.items[&item].name.clone();
            for (label, button, menu) in [
                (label.as_str(), egui::PointerButton::Secondary, false),
                (aurora_i18n::tr!("common-add"), egui::PointerButton::Primary, true),
            ] {
                let pos = if menu {
                    menu_label_position(&ctx, &mut world, &mut st, label)
                } else {
                    label_position(&ctx, &mut world, &mut st, label)
                };
                for pressed in [true, false] {
                    actions.extend(draw_input(
                        &ctx,
                        &mut world,
                        &mut st,
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                            events: vec![
                                egui::Event::PointerMoved(pos),
                                egui::Event::PointerButton {
                                    pos,
                                    button,
                                    pressed,
                                    modifiers: Default::default(),
                                },
                            ],
                            ..Default::default()
                        },
                    ));
                }
                for _ in 0..4 {
                    actions.extend(draw(&ctx, &mut world, &mut st, None));
                }
            }
            let entry = if world.inventory.items[&item].asset_type == 5 {
                second
            } else {
                item
            };
            assert!(
                matches!(&actions[..], [Action::WearItem { item: id, replace: false, point: 0 }] if *id == entry),
                "{actions:?}"
            );
        }
    }

    /// Clicks the row named `label` with `modifiers`, then lets the window settle.
    fn click_row(
        ctx: &egui::Context,
        world: &mut World,
        st: &mut AppearanceUi,
        label: &str,
        modifiers: egui::Modifiers,
        button: egui::PointerButton,
    ) {
        let pos = label_position(ctx, world, st, label);
        assert!(modified_click(ctx, world, st, pos, modifiers, button).is_empty(), "{label}");
        for _ in 0..4 {
            draw(ctx, world, st, None);
        }
    }

    /// Clicks the entry `label` of the open menu and returns what it did.
    fn click_menu(ctx: &egui::Context, world: &mut World, st: &mut AppearanceUi, label: &str) -> Vec<Action> {
        let pos = menu_label_position(ctx, world, st, label);
        let mut actions = modified_click(ctx, world, st, pos, egui::Modifiers::NONE, egui::PointerButton::Primary);
        for _ in 0..4 {
            actions.extend(draw(ctx, world, st, None));
        }
        actions
    }

    /// Real primary-button press/release pairs within egui's double-click
    /// interval. The preceding pause separates successive gestures.
    fn double_click_row(
        ctx: &egui::Context,
        world: &mut World,
        st: &mut AppearanceUi,
        label: &str,
        modifiers: egui::Modifiers,
    ) -> Vec<Action> {
        draw_input(
            ctx,
            world,
            st,
            egui::RawInput {
                time: Some(ctx.input(|i| i.time) + 1.0),
                ..Default::default()
            },
        );
        let pos = draw_output(
            ctx,
            world,
            st,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                ..Default::default()
            },
        )
        .1
        .iter()
        .find_map(|shape| text_position(&shape.shape, label).filter(|pos| shape.clip_rect.contains(*pos)))
        .unwrap_or_else(|| panic!("visible double-click row: {label}"));
        let mut actions = Vec::new();
        for n in 0..4 {
            actions.extend(draw_input(
                ctx,
                world,
                st,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                    time: Some(ctx.input(|i| i.time) + 0.04),
                    events: vec![
                        egui::Event::ModifiersChanged(modifiers),
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed: n % 2 == 0,
                            modifiers,
                        },
                    ],
                    ..Default::default()
                },
            ));
            if n == 1 {
                assert!(actions.is_empty(), "a single click only selects: {actions:?}");
            }
        }
        actions
    }

    #[test]
    fn outfits_double_click_adds_then_detaches_only_the_clicked_attachment_in_each_view() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = crate::demo::DEMO_AGENT;
        model::seed_demo(&mut world.inventory, world.agent_id);
        let folder = Uuid::from_u128(704);
        let item = Uuid::from_u128(717);
        let name = world.inventory.items[&item].name.clone();
        assert!(!items::worn_items(&world).contains(&item));
        // Keep both attachments visible without scrolling the accordion or
        // the Worn list; the gesture must target a painted, unclipped row.
        for id in [folder, model::cof(&world.inventory).expect("COF")] {
            let links = world.inventory.folders[&id]
                .items
                .iter()
                .copied()
                .filter(|link| matches!(world.inventory.items[link].asset_id.as_u128(), 717 | 718))
                .collect();
            world.inventory.folders.get_mut(&id).expect("outfit").items = links;
        }
        world.inventory.generation += 1;
        let saved = world.inventory.folders[&folder].items.clone();
        let mut st = AppearanceUi::default();
        st.open_outfit(folder);
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        let actions = double_click_row(&ctx, &mut world, &mut st, &name, egui::Modifiers::NONE);
        assert!(
            matches!(actions.as_slice(), [Action::WearItem { item: id, replace: false, point: 0 }] if *id == item),
            "{actions:?}"
        );
        world.objects.upsert(1, crate::demo::action_avatar(false));
        let mut object = crate::demo::hud::object(2, false);
        object.full_id = Uuid::from_u128(80_717);
        object.name_values = format!("AttachItemID STRING RW SV {item}");
        world.objects.upsert(1, object);
        assert!(items::worn_items(&world).contains(&item));
        for view in 0..3 {
            let mut st = AppearanceUi::default();
            if view == 0 {
                st.open_outfit(folder);
            } else {
                st.open(2, view == 2);
                st.edit_tab = 1;
            }
            for _ in 0..4 {
                draw(&ctx, &mut world, &mut st, None);
            }
            let actions = double_click_row(&ctx, &mut world, &mut st, &name, egui::Modifiers::NONE);
            assert!(
                matches!(actions.as_slice(), [Action::Remove(id)] if *id == item),
                "view {view}: {actions:?}"
            );
            assert_eq!(world.inventory.folders[&folder].items, saved, "saved outfit links stay intact");
        }
    }

    #[test]
    fn outfits_double_click_removes_clothing_but_only_replaces_body_parts() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        let mut st = AppearanceUi::default();
        st.open_outfit(Uuid::from_u128(704));
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        let clothing = Uuid::from_u128(714);
        let name = world.inventory.items[&clothing].name.clone();
        let actions = double_click_row(&ctx, &mut world, &mut st, &name, egui::Modifiers::NONE);
        assert!(matches!(actions.as_slice(), [Action::Remove(id)] if *id == clothing), "{actions:?}");
        let shape = Uuid::from_u128(710);
        let name = world.inventory.items[&shape].name.clone();
        assert!(double_click_row(&ctx, &mut world, &mut st, &name, egui::Modifiers::NONE).is_empty());
        let cof = model::cof(&world.inventory).expect("COF");
        let links = world.inventory.folders[&cof]
            .items
            .iter()
            .copied()
            .filter(|id| world.inventory.items[id].asset_id != shape)
            .collect();
        world.inventory.folders.get_mut(&cof).expect("COF").items = links;
        world.inventory.generation += 1;
        let actions = double_click_row(&ctx, &mut world, &mut st, &name, egui::Modifiers::NONE);
        assert!(
            matches!(actions.as_slice(), [Action::WearItem { item: id, replace: true, point: 0 }] if *id == shape),
            "{actions:?}"
        );
    }

    #[test]
    fn outfits_double_click_respects_rlva_and_modifier_selection() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        let folder = Uuid::from_u128(704);
        let links = world.inventory.folders[&folder]
            .items
            .iter()
            .copied()
            .filter(|link| matches!(world.inventory.items[link].asset_id.as_u128(), 714 | 717))
            .collect();
        world.inventory.folders.get_mut(&folder).expect("outfit").items = links;
        world.inventory.generation += 1;
        let mut st = AppearanceUi::default();
        st.open_outfit(folder);
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        let attachment = Uuid::from_u128(717);
        let clothing = Uuid::from_u128(714);
        let name = world.inventory.items[&attachment].name.clone();
        for modifiers in [egui::Modifiers::CTRL, egui::Modifiers::SHIFT, egui::Modifiers::COMMAND] {
            st.item_scope = Some(folder);
            st.item_selection.single(clothing);
            assert!(double_click_row(&ctx, &mut world, &mut st, &name, modifiers).is_empty());
            assert!(st.item_selected(folder, clothing), "keep the existing selection");
            if modifiers.shift {
                assert!(st.item_selected(folder, attachment), "select the visible range");
            }
        }
        world.rlva.configure(true);
        assert!(world.rlva.receive(&aurora_net::ChatMessage {
            from_name: "Test lock".into(),
            source_id: Uuid::from_u128(99),
            owner_id: Uuid::nil(),
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: "@addattach=n,remattach=n,remoutfit:tattoo=n".into(),
        }));
        assert!(double_click_row(&ctx, &mut world, &mut st, &name, egui::Modifiers::NONE).is_empty());
        world.agent_id = crate::demo::DEMO_AGENT;
        world.objects.upsert(1, crate::demo::action_avatar(false));
        let mut object = crate::demo::hud::object(2, false);
        object.full_id = Uuid::from_u128(80_717);
        object.name_values = format!("AttachItemID STRING RW SV {attachment}");
        world.objects.upsert(1, object);
        assert!(items::worn_items(&world).contains(&attachment));
        assert!(double_click_row(&ctx, &mut world, &mut st, &name, egui::Modifiers::NONE).is_empty());
        let name = world.inventory.items[&clothing].name.clone();
        assert!(double_click_row(&ctx, &mut world, &mut st, &name, egui::Modifiers::NONE).is_empty());
        world.rlva.configure(false);
        let actions = double_click_row(&ctx, &mut world, &mut st, &name, egui::Modifiers::NONE);
        assert!(matches!(actions.as_slice(), [Action::Remove(id)] if *id == clothing), "{actions:?}");
    }

    #[test]
    fn outfits_double_click_detaches_temporary_objects_without_inventory_changes() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = crate::demo::DEMO_AGENT;
        model::seed_demo(&mut world.inventory, world.agent_id);
        world.objects.upsert(1, crate::demo::action_avatar(false));
        let mut object = crate::demo::hud::object(2, false);
        object.full_id = Uuid::from_u128(90_717);
        object.name_values = format!("AttachItemID STRING RW SV {}", object.full_id);
        world.objects.upsert(1, object);
        let temporary = world.temp_attachments();
        assert_eq!(temporary.len(), 1);
        let mut st = AppearanceUi::default();
        st.open(2, false);
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        assert!(
            double_click_row(
                &ctx,
                &mut world,
                &mut st,
                aurora_i18n::tr!("ui-appearance-temporary-object"),
                egui::Modifiers::NONE
            )
            .is_empty()
        );
        let requests = super::super::context::take_requests(&ctx);
        assert!(
            matches!(requests.as_slice(), [super::super::context::CtxAction::Detach(key)] if *key == temporary[0].key),
            "{requests:?}"
        );
    }

    /// The report: items of an outfit could only be worn or removed one by
    /// one. Ctrl-clicked rows are worn, added or deleted in one action.
    #[test]
    fn outfit_items_selected_together_are_added_and_deleted_in_one_action() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        let folder = Uuid::from_u128(704);
        // an object and a clothing item, neither worn
        let targets = [Uuid::from_u128(722), Uuid::from_u128(723)];
        let mut links = Vec::new();
        for (n, target) in targets.into_iter().enumerate() {
            let mut link = world.inventory.items[&world.inventory.folders[&folder].items[0]].clone();
            link.asset_id = target;
            link.name = world.inventory.items[&target].name.clone();
            link.id = Uuid::from_u128(990 + n as u128);
            world.inventory.items.insert(link.id, link.clone());
            links.push(link.id);
        }
        world.inventory.folders.get_mut(&folder).expect("outfit").items = links;
        world.inventory.generation += 1;
        let mut st = AppearanceUi::default();
        st.open_outfit(folder);
        st.reveal_outfit = None;
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        let names = targets.map(|id| world.inventory.items[&id].name.clone());
        click_row(
            &ctx,
            &mut world,
            &mut st,
            &names[0],
            egui::Modifiers::NONE,
            egui::PointerButton::Primary,
        );
        click_row(
            &ctx,
            &mut world,
            &mut st,
            &names[1],
            egui::Modifiers::CTRL,
            egui::PointerButton::Primary,
        );
        assert!(targets.iter().all(|id| st.item_selected(folder, *id)), "both rows selected");
        // the menu opened on a selected row keeps the selection
        click_row(
            &ctx,
            &mut world,
            &mut st,
            &names[0],
            egui::Modifiers::NONE,
            egui::PointerButton::Secondary,
        );
        let actions = click_menu(&ctx, &mut world, &mut st, aurora_i18n::tr!("common-add"));
        let [
            Action::WearItems {
                items,
                replace: false,
                point: 0,
            },
        ] = actions.as_slice()
        else {
            panic!("{actions:?}");
        };
        assert_eq!(
            items.iter().copied().collect::<HashSet<_>>(),
            HashSet::from([Uuid::from_u128(990), targets[1]])
        );
        assert!(model::plan(&world.inventory, actions[0].clone(), &HashMap::new()).is_ok());
        click_row(
            &ctx,
            &mut world,
            &mut st,
            &names[1],
            egui::Modifiers::NONE,
            egui::PointerButton::Secondary,
        );
        let actions = click_menu(
            &ctx,
            &mut world,
            &mut st,
            aurora_i18n::tr!("ui-appearance-items-remove-from-outfit"),
        );
        let [Action::DeleteFromOutfit { folder: from, items }] = actions.as_slice() else {
            panic!("{actions:?}");
        };
        assert_eq!(*from, folder);
        assert_eq!(items.iter().copied().collect::<HashSet<_>>(), HashSet::from(targets));
        // a plain click on a row selects it alone again
        click_row(
            &ctx,
            &mut world,
            &mut st,
            &names[1],
            egui::Modifiers::NONE,
            egui::PointerButton::Primary,
        );
        assert!(!st.item_selected(folder, targets[0]) && st.item_selected(folder, targets[1]));
    }

    /// The worn tab takes off a Ctrl-clicked selection in one action, named
    /// by what it holds (LLWearingContextMenu's take_off / detach entries).
    #[test]
    fn worn_items_selected_together_are_taken_off_in_one_action() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        let inv = &world.inventory;
        let worn: Vec<_> = model::folder_links(inv, model::cof(inv).expect("COF"))
            .into_iter()
            .filter(|l| !l.folder && inv.items.get(&l.target).is_some_and(|it| matches!(it.asset_type, 5 | 6)))
            .map(|l| inv.items[&l.target].clone())
            .take(2)
            .collect();
        assert_eq!(worn.len(), 2, "the demo wears two removable items");
        let mut st = AppearanceUi::default();
        st.open(2, false);
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        click_row(
            &ctx,
            &mut world,
            &mut st,
            &worn[0].name,
            egui::Modifiers::NONE,
            egui::PointerButton::Primary,
        );
        click_row(
            &ctx,
            &mut world,
            &mut st,
            &worn[1].name,
            egui::Modifiers::CTRL,
            egui::PointerButton::Primary,
        );
        assert!(worn.iter().all(|it| st.item_selected(WORN_SCOPE, it.id)), "both rows selected");
        click_row(
            &ctx,
            &mut world,
            &mut st,
            &worn[1].name,
            egui::Modifiers::NONE,
            egui::PointerButton::Secondary,
        );
        let label = match (worn.iter().any(|it| it.asset_type == 6), worn.iter().any(|it| it.asset_type == 5)) {
            (true, true) => aurora_i18n::tr!("inventory-menu-editor-detach"),
            (true, false) => aurora_i18n::tr!("common-detach"),
            _ => aurora_i18n::tr!("common-remove"),
        };
        let actions = click_menu(&ctx, &mut world, &mut st, label);
        let [Action::RemoveItems(items)] = actions.as_slice() else {
            panic!("{actions:?}");
        };
        assert_eq!(
            items.iter().copied().collect::<HashSet<_>>(),
            worn.iter().map(|it| it.id).collect::<HashSet<_>>()
        );
        assert!(model::plan(&world.inventory, actions[0].clone(), &HashMap::new()).is_ok());
    }

    /// Ctrl+C, Ctrl+X and Ctrl+V, as egui-winit delivers them.
    fn clipboard_key(ctx: &egui::Context, world: &mut World, st: &mut AppearanceUi, event: egui::Event) -> Option<ClipboardRequest> {
        draw_input(
            ctx,
            world,
            st,
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                events: vec![event],
                ..Default::default()
            },
        );
        st.take_clipboard()
    }

    /// The request: Ctrl+C, Ctrl+X and Ctrl+V of the Legacy Viewer's
    /// inventory in the outfit windows too. A copy carries the outfit's
    /// links, a paste names where it goes, and the keys do nothing while
    /// the lists do not have the keyboard.
    #[test]
    fn clipboard_keys_take_the_selected_rows_of_outfits_and_worn() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        let folder = Uuid::from_u128(703);
        let mut st = AppearanceUi::default();
        st.open_outfit(folder);
        st.reveal_outfit = None;
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        assert_eq!(
            clipboard_key(&ctx, &mut world, &mut st, egui::Event::Copy),
            None,
            "no row clicked yet"
        );
        let inv = &world.inventory;
        let targets: Vec<_> = model::folder_links(inv, folder).iter().take(2).map(|l| l.target).collect();
        let names: Vec<_> = targets.iter().map(|id| inv.items[id].name.clone()).collect();
        let link = |folder: Uuid, target: Uuid| {
            inv.folders[&folder]
                .items
                .iter()
                .copied()
                .find(|id| inv.items[id].asset_id == target)
                .expect("a link")
        };
        let mut links: Vec<_> = targets.iter().map(|target| link(folder, *target)).collect();
        let cof = model::cof(inv).expect("COF");
        let worn_link = link(cof, targets[0]);
        click_row(
            &ctx,
            &mut world,
            &mut st,
            &names[0],
            egui::Modifiers::NONE,
            egui::PointerButton::Primary,
        );
        click_row(
            &ctx,
            &mut world,
            &mut st,
            &names[1],
            egui::Modifiers::CTRL,
            egui::PointerButton::Primary,
        );
        let Some(ClipboardRequest::Store { mut ids, cut: false }) = clipboard_key(&ctx, &mut world, &mut st, egui::Event::Copy) else {
            panic!("a copy of the selected items");
        };
        ids.sort();
        links.sort();
        assert_eq!(ids, links, "the outfit's links, not the originals");
        assert!(matches!(
            clipboard_key(&ctx, &mut world, &mut st, egui::Event::Cut),
            Some(ClipboardRequest::Store { cut: true, .. })
        ));
        assert_eq!(
            clipboard_key(&ctx, &mut world, &mut st, egui::Event::Paste("marker".into())),
            Some(ClipboardRequest::Paste {
                to: PasteTo::Outfit(Some(folder)),
                text: "marker".into(),
            })
        );

        // The worn tab copies the Current Outfit's links and pastes there.
        st.open(2, false);
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        click_row(
            &ctx,
            &mut world,
            &mut st,
            &names[0],
            egui::Modifiers::NONE,
            egui::PointerButton::Primary,
        );
        assert_eq!(
            clipboard_key(&ctx, &mut world, &mut st, egui::Event::Copy),
            Some(ClipboardRequest::Store {
                ids: vec![worn_link],
                cut: false
            })
        );
        assert!(matches!(
            clipboard_key(&ctx, &mut world, &mut st, egui::Event::Paste("marker".into())),
            Some(ClipboardRequest::Paste { to: PasteTo::Worn, .. })
        ));

        // The filter field keeps its own Ctrl+C.
        let field = label_position(&ctx, &mut world, &mut st, aurora_i18n::tr!("ui-appearance-filter-outfits"));
        modified_click(
            &ctx,
            &mut world,
            &mut st,
            field,
            egui::Modifiers::NONE,
            egui::PointerButton::Primary,
        );
        draw(&ctx, &mut world, &mut st, None);
        assert!(ctx.text_edit_focused());
        assert_eq!(clipboard_key(&ctx, &mut world, &mut st, egui::Event::Copy), None);
    }

    #[test]
    fn gallery_double_click_reopens_the_folder_without_wearing_it() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        let mut st = AppearanceUi::default();
        st.open(1, false);
        // Establish persisted closed headers before returning to the gallery.
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        st.open(0, false);
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        // The first tile of the gallery: the names sort in the language's
        // order, and a filter would show every list group open.
        let outfit = st.shown_outfits(&world.inventory)[0];
        let label = world.inventory.folders[&outfit].info.name.clone();
        let pos = label_position(&ctx, &mut world, &mut st, &label) + egui::vec2(10.0, -50.0);
        let mut actions = Vec::new();
        for _ in 0..2 {
            for pressed in [true, false] {
                actions.extend(draw_input(
                    &ctx,
                    &mut world,
                    &mut st,
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                        events: vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: Default::default(),
                            },
                        ],
                        ..Default::default()
                    },
                ));
            }
        }
        assert!(actions.is_empty(), "double-click must not dispatch Wear: {actions:?}");
        assert_eq!(st.tab, 1);
        assert_eq!(st.outfit_selection.focus, Some(outfit));
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        assert!(
            st.reveal_outfit.is_none(),
            "the previously closed folder has opened and been scrolled to"
        );
    }

    /// A closed group hides its outfits from the list, the selection and
    /// the ranges; a filter shows every group open; locating the worn outfit
    /// opens the groups that hold it.
    #[test]
    fn closed_groups_hide_their_outfits_until_a_filter_or_a_locate() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        crate::world::outfit_folders::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        let (beach, night, club) = (Uuid::from_u128(741), Uuid::from_u128(742), Uuid::from_u128(740));
        let mut st = AppearanceUi {
            tab: 1,
            ..Default::default()
        };
        assert_eq!(st.shown_outfits(&world.inventory).len(), 8);
        st.outfit_selection.single(Uuid::from_u128(747));
        st.toggle_group(beach);
        let shown = st.shown_outfits(&world.inventory);
        assert_eq!(shown.len(), 6);
        assert!(!shown.contains(&Uuid::from_u128(746)) && !shown.contains(&Uuid::from_u128(747)));
        assert!(
            st.outfit_selection.ordered(&shown).is_empty(),
            "the hidden outfit leaves the selection"
        );
        let entries = &st.shown(&world.inventory).entries;
        assert!(entries.iter().any(|e| e.id == beach) && !entries.iter().any(|e| e.id == night));
        assert_eq!(st.shown(&world.inventory).total, 8, "the count keeps them");
        st.search = "night".into();
        assert_eq!(st.shown_outfits(&world.inventory), vec![Uuid::from_u128(747)]);
        st.search.clear();
        // the worn outfit moves into Night, inside the closed Beach
        let worn = model::base(&world.inventory).expect("worn outfit");
        world.inventory.folders.get_mut(&worn).expect("worn").info.parent = night;
        world.inventory.folders.get_mut(&night).expect("night").children.push(worn);
        let my = model::system_folder(&world.inventory, model::FT_MY_OUTFITS).expect("My Outfits");
        world
            .inventory
            .folders
            .get_mut(&my)
            .expect("My Outfits")
            .children
            .retain(|id| *id != worn);
        world.inventory.generation += 1;
        st.toggle_group(club);
        st.locate_current(&world.inventory);
        assert!(st.group_open(beach) && st.group_open(night) && !st.group_open(club));
        assert!(st.shown_outfits(&world.inventory).contains(&worn));
    }

    pub(super) fn wardrobe(count: usize) -> World {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = crate::demo::DEMO_AGENT;
        model::seed_demo(&mut world.inventory, world.agent_id);
        model::seed_demo_many(&mut world.inventory, world.agent_id, count);
        world
    }

    fn fetched(commands: &[aurora_net::NetCommand]) -> HashSet<Uuid> {
        commands
            .iter()
            .flat_map(|c| match c {
                aurora_net::NetCommand::FetchItems { items, .. } => items.clone(),
                _ => Vec::new(),
            })
            .collect()
    }

    #[test]
    fn outfit_filter_fetches_cold_subfolders_and_matches_the_original() {
        use crate::world::inventory::FetchState;
        use aurora_net::inventory::FolderContents;
        let mut world = wardrobe(0);
        let agent = world.agent_id;
        let inv = &mut world.inventory;
        let outfit = Uuid::from_u128(704);
        let child = Uuid::from_u128(9001);
        let target = Uuid::from_u128(9002);
        let mut folder = inv.folders[&outfit].info.clone();
        folder.id = child;
        folder.parent = outfit;
        folder.type_default = -1;
        inv.server_updated(vec![folder], vec![]);
        let mut st = AppearanceUi::default();
        let worn = HashSet::new();
        st.prepare(inv, agent, &worn);
        assert!(!inv.queue.contains(&(child, false)), "no search: no subtree read");
        st.search = "renamed boots".into();
        st.prepare(inv, agent, &worn);
        assert!(inv.queue.contains(&(child, false)));
        inv.queue.clear();
        st.prepare(inv, agent, &worn);
        assert!(inv.queue.is_empty(), "an idle frame does not repeat the request");

        let mut link = inv.items[&inv.folders[&outfit].items[0]].clone();
        link.id = Uuid::from_u128(9003);
        link.parent = child;
        link.asset_type = 24;
        link.asset_id = target;
        link.inv_type = -1;
        link.name = "Original link name".into();
        inv.apply(vec![FolderContents {
            folder_id: child,
            owner_id: agent,
            version: 1,
            folders: vec![],
            items: vec![link],
        }]);
        assert_eq!(fetched(&st.prepare(inv, agent, &worn)), HashSet::from([target]));
        assert!(fetched(&st.prepare(inv, agent, &worn)).is_empty());
        assert!(st.shown_outfits(inv).is_empty(), "the target is still missing");

        let mut original = inv.items[&Uuid::from_u128(719)].clone();
        original.id = target;
        original.name = "Renamed boots".into();
        inv.add_items(vec![original]);
        assert_eq!(st.shown_outfits(inv), vec![outfit]);
        st.search = "original link name".into();
        assert!(st.shown_outfits(inv).is_empty(), "Appearance displays the original's current name");
        inv.folders.get_mut(&child).expect("child").state = FetchState::Failed;
        inv.generation += 1;
        st.prepare(inv, agent, &worn);
        assert!(!inv.queue.contains(&(child, false)), "a failed subtree is not polled");
    }

    /// A wardrobe of thousands of outfits used to have all its links walked
    /// and copied at every frame the window was open (25 ms a frame with
    /// 3,000 outfits). They are walked again only when the inventory changed.
    #[test]
    fn prepare_walks_the_outfit_links_only_after_an_inventory_change() {
        let mut world = wardrobe(50);
        let agent = world.agent_id;
        let inv = &mut world.inventory;
        let mut st = AppearanceUi::default();
        assert!(
            fetched(&st.prepare(inv, agent, &HashSet::new())).is_empty(),
            "every original is there"
        );
        let outfit = Uuid::from_u128(2_000_010);
        assert!(model::missing_targets(inv, outfit).next().is_none());
        let target = model::folder_links(inv, outfit)[0].target;
        // unchanged generation: the links are not walked again
        let original = inv.items.remove(&target).expect("original");
        assert!(
            fetched(&st.prepare(inv, agent, &HashSet::new())).is_empty(),
            "idle frame walks nothing"
        );
        // an inventory change (an item fewer): walked again and asked for once
        inv.generation += 1;
        assert!(fetched(&st.prepare(inv, agent, &HashSet::new())).contains(&target));
        assert!(fetched(&st.prepare(inv, agent, &HashSet::new())).is_empty(), "asked for once");
        // a refresh forgets what was asked for: asked for again
        st.refresh(inv);
        assert!(fetched(&st.prepare(inv, agent, &HashSet::new())).contains(&target));
        // the original arrives and the outfit is loaded again; a new link
        // to a missing original is found by its outfit's change alone
        inv.add_items(vec![original]);
        inv.folders.get_mut(&outfit).expect("outfit").state = crate::world::inventory::FetchState::Fetched;
        let ghost = Uuid::from_u128(99);
        let mut link = inv.items[&inv.folders[&outfit].items[0]].clone();
        link.id = Uuid::from_u128(98);
        link.asset_id = ghost;
        inv.add_items(vec![link]);
        assert_eq!(fetched(&st.prepare(inv, agent, &HashSet::new())), HashSet::from([ghost]));
        // the folders are asked for at every frame: a reset state is seen at once
        inv.queue.clear();
        inv.folders.get_mut(&outfit).expect("outfit").state = crate::world::inventory::FetchState::Unknown;
        st.prepare(inv, agent, &HashSet::new());
        assert!(inv.queue.contains(&(outfit, false)));
    }

    #[test]
    fn a_view_opened_during_cooldown_can_retry_without_a_new_folder_version() {
        let mut world = wardrobe(0);
        let agent = world.agent_id;
        let inv = &mut world.inventory;
        let target = Uuid::from_u128(723);
        let unrelated = Uuid::from_u128(900);
        assert!(inv.items.remove(&target).is_some());
        inv.items_failed(&[unrelated]);
        for _ in 0..crate::world::inventory::ITEM_FETCH_ATTEMPTS {
            inv.items_failed(&[target]);
        }

        let mut st = AppearanceUi::default();
        assert!(!fetched(&st.prepare(inv, agent, &HashSet::new())).contains(&target));
        inv.expire_given_up(std::time::Instant::now() + crate::world::inventory::ITEM_GIVE_UP);
        assert!(fetched(&st.prepare(inv, agent, &HashSet::new())).contains(&target));
        assert!(inv.take_item_retry(&unrelated));
    }

    /// A read that fails again changes no folder and no record: the open
    /// view still takes the retry each failure leaves, up to the last try.
    #[test]
    fn an_open_view_asks_again_after_each_failed_read() {
        let mut world = wardrobe(0);
        let agent = world.agent_id;
        let inv = &mut world.inventory;
        let target = Uuid::from_u128(723);
        assert!(inv.items.remove(&target).is_some());
        let mut st = AppearanceUi::default();
        assert!(fetched(&st.prepare(inv, agent, &HashSet::new())).contains(&target));
        for attempt in 1..crate::world::inventory::ITEM_FETCH_ATTEMPTS {
            inv.items_failed(&[target]);
            assert!(
                fetched(&st.prepare(inv, agent, &HashSet::new())).contains(&target),
                "asked again after failure {attempt}"
            );
        }
        // the last try failed: unreadable until the next round
        inv.items_failed(&[target]);
        assert!(inv.read_exhausted(&target));
        assert!(!fetched(&st.prepare(inv, agent, &HashSet::new())).contains(&target));
    }

    #[test]
    fn the_outfit_list_is_built_again_only_when_its_inputs_change() {
        let mut world = wardrobe(30);
        let inv = &mut world.inventory;
        let mut st = AppearanceUi::default();
        let first = st.shown_outfits(inv);
        assert_eq!(first.len(), 34, "4 demo outfits and 30 generated");
        let name = |inv: &crate::world::inventory::Inventory, id: &Uuid| inv.folders[id].info.name.to_lowercase();
        assert!(first.windows(2).all(|w| name(inv, &w[0]) <= name(inv, &w[1])), "sorted by name");
        // renamed without an inventory change: the list is not rebuilt
        let last = *first.last().expect("outfit");
        inv.folders.get_mut(&last).expect("outfit").info.name = "  a first outfit".into();
        assert_eq!(st.shown_outfits(inv), first, "idle frame keeps the list");
        // the inventory changed: rebuilt
        inv.generation += 1;
        assert_eq!(st.shown_outfits(inv)[0], last);
        // the filter and the order rebuild it too
        st.search = " BEACH ".into();
        let beach = st.shown_outfits(inv);
        assert_eq!(beach.len(), 3);
        assert!(beach.iter().all(|id| name(inv, id).contains("beach")));
        st.sort.by = crate::world::outfit_folders::SortBy::NameDescending;
        let reversed = st.shown_outfits(inv);
        assert_eq!(reversed.iter().rev().copied().collect::<Vec<_>>(), beach);
    }

    #[test]
    fn rows_within_a_row_of_the_view_are_in_sight() {
        let view = egui::Rect::from_min_max(egui::pos2(0.0, 100.0), egui::pos2(300.0, 400.0));
        assert!(in_sight(100.0, 30.0, view));
        assert!(in_sight(45.0, 30.0, view), "the row before the view");
        assert!(!in_sight(30.0, 30.0, view));
        assert!(in_sight(425.0, 30.0, view), "the row after the view");
        assert!(!in_sight(431.0, 30.0, view));
    }

    /// The cards keep their width whether the scroll bar shows or not, so a
    /// gallery about one view tall no longer shows and hides its bar at
    /// every frame, the cards shaking (#6727).
    #[test]
    fn gallery_cards_keep_their_width_with_or_without_the_scroll_bar() {
        let (list, strip) = (400.0, 10.0);
        for columns in [2, 3] {
            let hidden = card_width(list, strip, list, columns);
            let shown = card_width(list, strip, list - strip, columns);
            assert_eq!(hidden, shown);
            // the bar opening, egui's strip growing over a few frames
            assert_eq!(card_width(list, strip, list - strip / 2.0, columns), shown);
        }
        assert_eq!(card_width(400.0, 10.0, 400.0, 2), 190.0);
        // a list narrower than its own width (an inner margin) is the cap
        assert_eq!(card_width(400.0, 10.0, 300.0, 2), 145.0);
        assert_eq!(card_width(100.0, 10.0, 100.0, 3), 90.0, "never narrower than 90");
    }

    /// Where the outfit list or gallery shows `name` within its view: the
    /// room above and below its text, `None` out of sight. The banner names
    /// the current outfit too, clipped to the whole window; the list's clip
    /// rectangle is the smaller one.
    fn listed_in_view(ctx: &egui::Context, world: &mut World, st: &mut AppearanceUi, name: &str) -> Option<(f32, f32)> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
            ..Default::default()
        };
        let shapes = draw_output(ctx, world, st, input).1;
        let hits: Vec<_> = shapes
            .iter()
            .filter_map(|s| text_position(&s.shape, name).map(|pos| (s.clip_rect, pos)))
            .collect();
        let window = hits.iter().map(|(clip, _)| clip.height()).fold(0.0, f32::max);
        hits.iter()
            .find(|(clip, pos)| clip.height() < window && clip.contains(*pos))
            .map(|(clip, pos)| (pos.y - clip.top(), clip.bottom() - pos.y))
    }

    fn visible_list_outfit(ctx: &egui::Context, world: &mut World, st: &mut AppearanceUi) -> Option<Uuid> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
            ..Default::default()
        };
        let shapes = draw_output(ctx, world, st, input).1;
        let window_height = shapes.iter().map(|shape| shape.clip_rect.height()).fold(0.0, f32::max);
        st.shown_outfits(&world.inventory).into_iter().find_map(|id| {
            let folder = world.inventory.folders.get(&id)?;
            if model::folder_links(&world.inventory, id).is_empty() {
                return None;
            }
            shapes.iter().find_map(|shape| {
                let pos = text_position(&shape.shape, &folder.info.name)?;
                (shape.clip_rect.height() < window_height && shape.clip_rect.contains(pos)).then_some(id)
            })
        })
    }

    #[test]
    fn inactive_tabs_and_filters_do_not_split_the_displayed_appearance_list() {
        let mut st = AppearanceUi::default();
        st.open(1, false);
        let outfits = st.list_view();
        st.open(1, true);
        let clothing = st.list_view();
        st.open(2, true);
        assert_eq!(st.list_view(), clothing);
        st.edit_tab = 1;
        assert_ne!(st.list_view(), clothing);
        st.adding = true;
        let add = st.list_view();
        st.edit_tab = 2;
        st.add_search = "boots".into();
        assert_eq!(st.list_view(), add);
        st.open(1, false);
        st.search = "boots".into();
        assert_eq!(st.list_view(), outfits);
        st.open(2, false);
        assert_ne!(st.list_view(), outfits);
        st.open(0, false);
        let gallery = st.list_view();
        st.showcase = true;
        assert_ne!(st.list_view(), gallery);
    }

    #[test]
    fn outfit_list_keeps_its_position_and_window_size_after_visiting_worn() {
        outfit_list_round_trip("", false);
    }

    #[test]
    fn filtered_outfits_keep_their_position_after_changing_editor_tabs() {
        // The generated outfits match by their items, not their titles (#3350).
        outfit_list_round_trip("clothing", true);
    }

    fn outfit_list_round_trip(filter: &str, visit_editor: bool) {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = wardrobe(120);
        let mut st = AppearanceUi::default();
        st.open(1, false);
        st.search = filter.into();
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }

        for _ in 0..3 {
            draw_input(
                &ctx,
                &mut world,
                &mut st,
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
                    events: vec![
                        egui::Event::PointerMoved(egui::pos2(300.0, 450.0)),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0.0, -600.0),
                            phase: egui::TouchPhase::Move,
                            source: egui::MouseWheelSource::Unknown,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
            );
        }

        // Let the wheel's smooth delta expire before choosing a particular row.
        for _ in 0..120 {
            draw(&ctx, &mut world, &mut st, None);
        }
        let outfit = visible_list_outfit(&ctx, &mut world, &mut st).expect("scrolled outfit is in sight");
        assert!(
            st.shown_outfits(&world.inventory)
                .iter()
                .position(|id| *id == outfit)
                .unwrap_or_default()
                > 10
        );
        st.outfit_selection.single(outfit);
        st.reveal_outfit = Some(outfit);
        // The accordion opens and scroll_to_me aligns its header. Pointer coordinates
        // sampled mid-animation can hit another row by the time the button is released.
        for _ in 0..120 {
            draw(&ctx, &mut world, &mut st, None);
        }
        assert_eq!(st.outfit_selection.focus, Some(outfit), "the outfit is selected");
        assert!(
            st.list_open.as_ref().is_some_and(|open| open.contains(&outfit)),
            "the outfit is expanded"
        );
        let mut links = model::folder_links(&world.inventory, outfit);
        items::sort_links(&world.inventory, &mut links);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
            ..Default::default()
        };
        let shapes = draw_output(&ctx, &mut world, &mut st, input).1;
        let (item, pos) = links
            .iter()
            .find_map(|link| {
                let it = world.inventory.items.get(&link.target)?;
                shapes.iter().find_map(|shape| {
                    let pos = text_position(&shape.shape, &it.name)?;
                    shape.clip_rect.contains(pos).then_some((it.id, pos))
                })
            })
            .expect("a visible item in the expanded outfit");
        assert!(modified_click(&ctx, &mut world, &mut st, pos, egui::Modifiers::NONE, egui::PointerButton::Primary).is_empty());
        assert!(st.item_selected(outfit, item), "item row click selects an item");
        let first_visible = visible_list_outfit(&ctx, &mut world, &mut st).expect("outfit list remains scrolled");
        assert_eq!(first_visible, outfit, "the expanded outfit is the first visible row");
        let before_size = ctx
            .memory(|m| m.area_rect(egui::Id::unique("appearance")))
            .expect("appearance window")
            .size();

        st.open(2, false);
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        let worn_size = ctx
            .memory(|m| m.area_rect(egui::Id::unique("appearance")))
            .expect("appearance window")
            .size();
        if visit_editor {
            st.open(2, true);
            draw(&ctx, &mut world, &mut st, None);
            st.edit_tab = 1;
            draw(&ctx, &mut world, &mut st, None);
        }
        st.open(1, false);
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        assert_eq!(st.search, filter);

        let after_visible = visible_list_outfit(&ctx, &mut world, &mut st).expect("outfit list remains visible");
        let after_size = ctx
            .memory(|m| m.area_rect(egui::Id::unique("appearance")))
            .expect("appearance window")
            .size();
        assert_eq!(after_visible, first_visible, "top of the visible outfit list changed");
        assert!(
            (before_size.y - after_size.y).abs() < 1.0,
            "window height changed: outfits {before_size:?}, worn {worn_size:?}, returned {after_size:?}"
        );
    }

    /// The banner's locate button brings the current outfit into view and
    /// selects it, in the gallery and the list, through a filter that hid
    /// it and from the worn tab (#971).
    #[test]
    fn locating_the_current_outfit_scrolls_to_it_and_selects_it() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = wardrobe(400);
        let current = model::base(&world.inventory).expect("current outfit");
        // in the middle of 404 outfits, far out of sight: an outfit at the
        // end would be reached by any scroll that overshoots
        let name = "Lzz Current";
        world.inventory.folders.get_mut(&current).expect("outfit").info.name = name.into();
        world.inventory.generation += 1;
        assert_eq!(locatable(&world.inventory), Some(current));
        // last, a window opened on the outfit to locate (the demo's `locate`)
        for (tab, filter, shown_tab, opening) in [(0, "", 0, false), (1, "beach", 1, false), (2, "", 0, false), (0, "", 0, true)] {
            let ctx = if opening { egui::Context::default() } else { ctx.clone() };
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let _icons = icons::Icons::load(&ctx, None);
            let mut st = AppearanceUi::default();
            st.open(tab, false);
            st.search = filter.into();
            if !opening {
                for _ in 0..3 {
                    draw(&ctx, &mut world, &mut st, None);
                }
                assert!(
                    listed_in_view(&ctx, &mut world, &mut st, name).is_none(),
                    "out of sight first, tab {tab}"
                );
            }
            st.locate_current(&world.inventory);
            // the scroll is animated
            for _ in 0..120 {
                draw(&ctx, &mut world, &mut st, None);
            }
            assert!(st.locate.is_none(), "located, tab {tab}");
            assert_eq!(st.tab, shown_tab);
            assert!(st.search.is_empty(), "the filter that hid it is cleared");
            let shown = st.shown_outfits(&world.inventory);
            assert_eq!(st.outfit_selection.ordered(&shown), vec![current]);
            let (above, below) = listed_in_view(&ctx, &mut world, &mut st, name).expect("in sight");
            if shown_tab == 0 {
                // the tile above its name is whole, in the middle of the view
                assert!(above > 160.0 && below > 20.0, "centred, tab {tab}: {above} above, {below} below");
            } else {
                assert!(above < 40.0, "header at the top: {above} above");
            }
        }
        // an outfit worn from outside My Outfits cannot be shown there
        let my = model::system_folder(&world.inventory, model::FT_MY_OUTFITS).expect("My Outfits");
        world
            .inventory
            .folders
            .get_mut(&my)
            .expect("My Outfits")
            .children
            .retain(|id| *id != current);
        assert_eq!(locatable(&world.inventory), None);
        let mut st = AppearanceUi::default();
        st.locate_current(&world.inventory);
        assert!(st.locate.is_none());
    }

    fn outfit_names(shapes: &[egui::epaint::ClippedShape], world: &World) -> HashMap<String, egui::Pos2> {
        fn collect(shape: &egui::Shape, out: &mut Vec<(String, egui::Pos2)>) {
            match shape {
                egui::Shape::Text(t) => out.push((t.galley.text().to_owned(), t.pos)),
                egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out)),
                _ => {}
            }
        }
        let names: HashSet<_> = world.inventory.folders.values().map(|f| f.info.name.as_str()).collect();
        let mut out = Vec::new();
        shapes.iter().for_each(|s| collect(&s.shape, &mut out));
        out.into_iter().filter(|(text, _)| names.contains(text.as_str())).collect()
    }

    /// Only the outfits in sight are laid out, where the whole list puts
    /// them, and the widgets keep their ids: an item's menu stays open
    /// across frames that draw the whole list.
    #[test]
    fn a_long_outfit_list_lays_out_what_is_in_sight_where_the_whole_list_does() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = wardrobe(400);
        let mut st = AppearanceUi::default();
        let outfit = Uuid::from_u128(2_000_200);
        st.open_outfit(outfit);
        // the scroll to the open outfit is animated
        for _ in 0..120 {
            draw(&ctx, &mut world, &mut st, None);
        }
        assert!(st.reveal_outfit.is_none(), "scrolled to the open outfit");
        assert!(st.list_open.as_ref().is_some_and(|open| open.contains(&outfit)));
        let input = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0))),
            ..Default::default()
        };
        // right click an item of the open outfit, then draw the whole list
        let mut links = model::folder_links(&world.inventory, outfit);
        items::sort_links(&world.inventory, &mut links);
        let label = links
            .into_iter()
            .find_map(|l| world.inventory.items.get(&l.target).map(|it| it.name.clone()))
            .expect("item");
        let pos = label_position(&ctx, &mut world, &mut st, &label);
        for pressed in [true, false] {
            let mut input = input();
            input.events = vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed,
                    modifiers: Default::default(),
                },
            ];
            draw_input(&ctx, &mut world, &mut st, input);
        }
        assert!(egui::Popup::is_any_open(&ctx), "right-click menu");
        for _ in 0..3 {
            st.list_open = None;
            draw(&ctx, &mut world, &mut st, None);
            draw(&ctx, &mut world, &mut st, None);
        }
        assert!(egui::Popup::is_any_open(&ctx), "the menu stays open across whole-list frames");
        draw(&ctx, &mut world, &mut st, Some(egui::Key::Escape));
        // up a little: closed headers above the open outfit come into sight
        let mut wheel = input();
        wheel.events = vec![
            egui::Event::PointerMoved(egui::pos2(300.0, 400.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 200.0),
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Unknown,
                modifiers: egui::Modifiers::NONE,
            },
        ];
        draw_input(&ctx, &mut world, &mut st, wheel);
        for _ in 0..120 {
            draw(&ctx, &mut world, &mut st, None);
        }
        let settled = outfit_names(&draw_output(&ctx, &mut world, &mut st, input()).1, &world);
        st.list_open = None;
        let whole = outfit_names(&draw_output(&ctx, &mut world, &mut st, input()).1, &world);
        let in_sight = outfit_names(&draw_output(&ctx, &mut world, &mut st, input()).1, &world);
        assert!(in_sight.len() > 8, "{}", in_sight.len());
        assert_eq!(whole, settled, "the whole list puts the headers where they were");
        assert_eq!(in_sight, whole, "the headers in sight sit where the whole list puts them");
    }

    /// The gallery lays out only its rows in sight, where the whole gallery
    /// puts them, and keeps the whole gallery's height.
    #[test]
    fn the_gallery_lays_out_its_rows_in_sight_where_the_whole_gallery_does() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let palette = crate::theme::Theme::default().palette();
        let world = wardrobe(200);
        let mut st = AppearanceUi::default();
        let outfits = st.shown_outfits(&world.inventory);
        let entries = st.shown(&world.inventory).entries.clone();
        let base = model::base(&world.inventory);
        let mut run = |clip: Option<egui::Rect>| {
            let mut height = 0.0;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(560.0);
                if let Some(clip) = clip {
                    ui.set_clip_rect(clip);
                }
                let top = ui.cursor().top();
                gallery(
                    ui,
                    &palette,
                    &world,
                    &mut st,
                    &entries,
                    &outfits,
                    base,
                    &mut vec![],
                    &HashMap::new(),
                    560.0,
                );
                height = ui.cursor().top() - top;
            });
            output.textures_delta.clear();
            (outfit_names(&output.shapes, &world), height)
        };
        let (whole, whole_height) = run(Some(egui::Rect::from_min_max(egui::pos2(0.0, -1e6), egui::pos2(560.0, 1e6))));
        let (part, part_height) = run(Some(egui::Rect::from_min_max(egui::pos2(0.0, 6000.0), egui::pos2(560.0, 6600.0))));
        assert_eq!(whole.len(), outfits.len());
        assert!(part.len() < 30 && part.len() > 6, "{}", part.len());
        assert_eq!(part_height, whole_height);
        for (text, pos) in &part {
            if pos.y > 1000.0 {
                assert_eq!(whole.get(text), Some(pos), "{text} moved");
            }
        }
    }

    /// The list keeps the whole list's height and positions while it lays
    /// out only the headers in sight (an open outfit included).
    #[test]
    fn the_outfit_list_keeps_its_height_while_it_lays_out_what_is_in_sight() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let palette = crate::theme::Theme::default().palette();
        let mut world = wardrobe(300);
        // some languages give an outfit the name of this item in it
        let jacket = world.inventory.items.get_mut(&Uuid::from_u128(715)).expect("the jacket");
        jacket.name = "Item of the outfit".into();
        let mut st = AppearanceUi {
            tab: 1,
            ..Default::default()
        };
        let outfits = st.shown_outfits(&world.inventory);
        let entries = st.shown(&world.inventory).entries.clone();
        st.outfit_selection.single(outfits[150]);
        let base = model::base(&world.inventory);
        let everything = egui::Rect::from_min_max(egui::pos2(0.0, -1e6), egui::pos2(560.0, 1e6));
        let mut run = |clip: egui::Rect| {
            let mut height = 0.0;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                ui.set_width(560.0);
                ui.set_clip_rect(clip);
                let top = ui.cursor().top();
                outfit_list(ui, &palette, &world, &mut st, &entries, &outfits, base, &mut vec![]);
                height = ui.cursor().top() - top;
            });
            output.textures_delta.clear();
            (outfit_names(&output.shapes, &world), height)
        };
        // a few frames for the selected outfit to open
        for _ in 0..30 {
            run(everything);
        }
        let (whole, whole_height) = run(everything);
        assert_eq!(whole.len(), outfits.len());
        // past the open outfit, whose body is laid out above the view
        let view = egui::Rect::from_min_max(egui::pos2(0.0, 6000.0), egui::pos2(560.0, 6600.0));
        let (part, part_height) = run(view);
        assert_eq!(part_height, whole_height);
        assert!(part.len() > 10 && part.len() < 40, "{}", part.len());
        for (text, pos) in &part {
            assert_eq!(whole.get(text), Some(pos), "{text} moved");
        }
    }

    /// #2716: a cached folder is current while its version is, whatever was
    /// done to its pictures elsewhere: one read of My Outfits per session.
    #[test]
    fn the_outfit_pictures_are_read_again_once_per_session() {
        use crate::world::inventory::FetchState;
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = Uuid::from_u128(1);
        let (outfits, group, outfit) = (Uuid::from_u128(48), Uuid::from_u128(49), Uuid::from_u128(50));
        let folder = |id, parent, type_default| aurora_net::inventory::InvFolder {
            id,
            parent,
            type_default,
            ..Default::default()
        };
        world.inventory.add_folders(
            vec![
                folder(outfits, Uuid::nil(), model::FT_MY_OUTFITS),
                folder(group, outfits, -1),
                folder(outfit, group, model::FT_OUTFIT),
            ],
            false,
        );
        let state = |world: &World, id| world.inventory.folders[&id].state;
        let fetched = |world: &mut World| {
            for id in [outfits, group, outfit] {
                world.inventory.folders.get_mut(&id).expect("folder").state = FetchState::Fetched;
            }
        };
        fetched(&mut world);
        let mut st = AppearanceUi::default();
        // the cache being read would restore the folder: not yet
        world.inventory.hold_requests();
        st.read_pictures(&mut world);
        assert_eq!(state(&world, outfits), FetchState::Fetched);
        world.inventory.release_requests();
        st.read_pictures(&mut world);
        assert_eq!(state(&world, outfits), FetchState::Fetching, "asked once");
        // a group's outfits have their pictures in the group's listing
        assert_eq!(state(&world, group), FetchState::Fetching);
        assert_eq!(state(&world, outfit), FetchState::Fetched, "an outfit is not listed again");
        fetched(&mut world);
        st.read_pictures(&mut world);
        assert_eq!(state(&world, outfits), FetchState::Fetched, "not twice");
        // another account in the same run
        world.agent_id = Uuid::from_u128(2);
        st.read_pictures(&mut world);
        assert_eq!(state(&world, outfits), FetchState::Fetching);
    }

    /// The picture found inside an outfit is looked for again only once
    /// the inventory changed: the gallery draws it at every frame.
    #[test]
    fn an_outfit_s_fallback_picture_is_kept_until_the_inventory_changes() {
        let id = Uuid::from_u128;
        let mut inv = crate::world::inventory::Inventory::default();
        inv.add_folders(
            vec![aurora_net::inventory::InvFolder {
                id: id(1),
                type_default: model::FT_OUTFIT,
                ..Default::default()
            }],
            false,
        );
        let texture = |n, asset| InvItem {
            id: id(n),
            parent: id(1),
            asset_type: 0,
            asset_id: id(asset),
            ..Default::default()
        };
        inv.items.insert(id(10), texture(10, 500));
        inv.folders.get_mut(&id(1)).expect("outfit").items.push(id(10));
        let mut st = AppearanceUi::default();
        assert_eq!(st.outfit_picture(&inv, id(1)), id(500));
        // the same inventory generation: what was found
        inv.items.insert(id(10), texture(10, 501));
        assert_eq!(st.outfit_picture(&inv, id(1)), id(500));
        inv.generation += 1;
        assert_eq!(st.outfit_picture(&inv, id(1)), id(501));
        // a thumbnail comes first, with no walk
        inv.folders.get_mut(&id(1)).expect("outfit").info.thumbnail = id(502);
        assert_eq!(st.outfit_picture(&inv, id(1)), id(502));
        assert!(st.outfit_picture(&inv, id(99)).is_nil(), "unknown outfit");
    }
    #[test]
    fn review_2376_worn_show_original_dispatches_the_original_without_changing_the_outfit() {
        for target in [710, 714, 717] {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let _icons = icons::Icons::load(&ctx, None);
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
            let id = Uuid::from_u128(target);
            let name = world.inventory.items[&id].name.clone();
            tall_window(&ctx);
            let mut st = AppearanceUi::default();
            st.open(2, false);
            for _ in 0..5 {
                draw(&ctx, &mut world, &mut st, None);
            }
            click_row(
                &ctx,
                &mut world,
                &mut st,
                &name,
                egui::Modifiers::NONE,
                egui::PointerButton::Secondary,
            );
            // Read after the draws: opening the window asks for its folders,
            // and each folder read changes the generation.
            let before = world.inventory.generation;
            let actions = click_menu(&ctx, &mut world, &mut st, aurora_i18n::tr!("ui-appearance-items-show-original"));
            assert!(
                matches!(actions.as_slice(), [Action::ShowOriginal(actual)] if *actual == id),
                "{target}: {actions:?}"
            );
            assert_eq!(
                world.inventory.generation, before,
                "revealing an original does not mutate the outfit"
            );
        }
    }

    #[test]
    fn review_2376_show_original_is_absent_for_multiple_worn_items() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        // two worn clothing items (not the jacket: Japanese names it like the
        // worn outfit, whose name heads the panel)
        let names: Vec<_> = [714, 716].map(|id| world.inventory.items[&Uuid::from_u128(id)].name.clone()).into();
        let mut st = AppearanceUi::default();
        st.open(2, false);
        for _ in 0..5 {
            draw(&ctx, &mut world, &mut st, None);
        }
        click_row(
            &ctx,
            &mut world,
            &mut st,
            &names[0],
            egui::Modifiers::NONE,
            egui::PointerButton::Primary,
        );
        click_row(
            &ctx,
            &mut world,
            &mut st,
            &names[1],
            egui::Modifiers::CTRL,
            egui::PointerButton::Primary,
        );
        click_row(
            &ctx,
            &mut world,
            &mut st,
            &names[0],
            egui::Modifiers::NONE,
            egui::PointerButton::Secondary,
        );
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0));
        let shapes = draw_output(
            &ctx,
            &mut world,
            &mut st,
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
        )
        .1;
        let label = aurora_i18n::tr!("ui-appearance-items-show-original");
        assert!(
            !shapes
                .iter()
                .any(|s| s.clip_rect.contains_rect(screen) && text_position(&s.shape, label).is_some())
        );
    }

    #[test]
    fn review_2376_show_original_stays_out_of_the_outfit_editor() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        let name = world.inventory.items[&Uuid::from_u128(714)].name.clone();
        let mut st = AppearanceUi::default();
        st.open(2, true);
        for _ in 0..5 {
            draw(&ctx, &mut world, &mut st, None);
        }
        click_row(
            &ctx,
            &mut world,
            &mut st,
            &name,
            egui::Modifiers::NONE,
            egui::PointerButton::Secondary,
        );
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0));
        let shapes = draw_output(
            &ctx,
            &mut world,
            &mut st,
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
        )
        .1;
        let label = aurora_i18n::tr!("ui-appearance-items-show-original");
        assert!(
            !shapes
                .iter()
                .any(|s| s.clip_rect.contains_rect(screen) && text_position(&s.shape, label).is_some()),
            "the Worn-only command leaked into Edit outfit"
        );
    }

    #[test]
    fn outfit_editor_rows_keep_the_cof_menu_without_favorites_or_edit_outfit() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        let name = world.inventory.items[&Uuid::from_u128(714)].name.clone();
        let mut st = AppearanceUi::default();
        st.open(2, true);
        for _ in 0..5 {
            draw(&ctx, &mut world, &mut st, None);
        }
        click_row(
            &ctx,
            &mut world,
            &mut st,
            &name,
            egui::Modifiers::NONE,
            egui::PointerButton::Secondary,
        );
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1600.0, 900.0));
        let shapes = draw_output(
            &ctx,
            &mut world,
            &mut st,
            egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            },
        )
        .1;
        let in_menu = |label: &str| {
            shapes
                .iter()
                .any(|s| s.clip_rect.contains_rect(screen) && text_position(&s.shape, label).is_some())
        };
        // menu_cof_clothing.xml: Edit and Take off only
        assert!(in_menu(aurora_i18n::tr!("common-edit")), "the editor row keeps Edit");
        for label in [
            aurora_i18n::tr!("common-add-to-favorites"),
            aurora_i18n::tr!("common-remove-from-favorites"),
            aurora_i18n::tr!("ui-context-edit-outfit"),
        ] {
            assert!(!in_menu(label), "{label} leaked into Edit outfit");
        }
    }
    #[test]
    fn review_2376_show_original_obeys_showinv_and_recovers_when_released() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        world.rlva.configure(true);
        let mut command = aurora_net::ChatMessage {
            from_name: String::new(),
            source_id: Uuid::from_u128(9000),
            owner_id: Uuid::from_u128(1),
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: "@showinv=n".into(),
        };
        assert!(world.rlva.receive(&command));
        assert!(world.rlva.has("showinv"));
        let target = Uuid::from_u128(714);
        let name = world.inventory.items[&target].name.clone();
        let mut st = AppearanceUi::default();
        st.open(2, false);
        for _ in 0..5 {
            draw(&ctx, &mut world, &mut st, None);
        }
        click_row(
            &ctx,
            &mut world,
            &mut st,
            &name,
            egui::Modifiers::NONE,
            egui::PointerButton::Secondary,
        );
        let label = aurora_i18n::tr!("ui-appearance-items-show-original");
        assert!(
            click_menu(&ctx, &mut world, &mut st, label).is_empty(),
            "showinv must disable the inventory-reveal command"
        );
        assert!(egui::Popup::is_any_open(&ctx), "a disabled row keeps the menu open");
        command.message = "@showinv=y".into();
        assert!(world.rlva.receive(&command));
        assert!(!world.rlva.has("showinv"));
        let actions = click_menu(&ctx, &mut world, &mut st, label);
        assert!(
            matches!(actions.as_slice(), [Action::ShowOriginal(id)] if *id == target),
            "{actions:?}"
        );
    }

    /// RlvBehaviourToggleHandler<RLV_BHVR_SHOWINV>::onCommandToggle
    /// (indra/newview/rlvhandler.cpp) disables the "My Outfits" tab button
    /// alone: a click on the gallery tab opens the gallery, and a click on the
    /// list tab changes nothing. The tab is read on the click's own frame:
    /// the next `draw` would put a wrongly opened list back
    /// (`follow_showinv`), and the test would pass either way. Once the
    /// restriction is lifted, the same click opens the list.
    #[test]
    fn rlva_showinv_gallery_tab_is_clickable_and_outfits_tab_is_not() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let _icons = icons::Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
        world.rlva.configure(true);
        let command = aurora_net::ChatMessage {
            from_name: String::new(),
            source_id: Uuid::from_u128(9000),
            owner_id: Uuid::from_u128(1),
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: "@showinv=n".into(),
        };
        assert!(world.rlva.receive(&command));
        let mut st = AppearanceUi::default();
        st.open(2, false);
        for _ in 0..5 {
            draw(&ctx, &mut world, &mut st, None);
        }
        let gallery = aurora_i18n::tr!("ui-appearance-outfit-gallery");
        let list = aurora_i18n::tr!("ui-appearance-outfits");
        let pos = label_position(&ctx, &mut world, &mut st, gallery);
        modified_click(&ctx, &mut world, &mut st, pos, egui::Modifiers::NONE, egui::PointerButton::Primary);
        assert_eq!(st.tab, 0, "the gallery tab opens under @showinv");
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        let pos = label_position(&ctx, &mut world, &mut st, list);
        modified_click(&ctx, &mut world, &mut st, pos, egui::Modifiers::NONE, egui::PointerButton::Primary);
        assert_eq!(st.tab, 0, "the list tab refuses the click under @showinv");
        let clear = aurora_net::ChatMessage {
            message: "@clear".into(),
            ..command
        };
        assert!(world.rlva.receive(&clear));
        for _ in 0..4 {
            draw(&ctx, &mut world, &mut st, None);
        }
        let pos = label_position(&ctx, &mut world, &mut st, list);
        modified_click(&ctx, &mut world, &mut st, pos, egui::Modifiers::NONE, egui::PointerButton::Primary);
        assert_eq!(st.tab, 1, "the same click opens the list once @showinv is lifted");
    }

    #[test]
    fn outfit_original_controls_obey_showinv_and_recover_after_release_or_disable() {
        for profile in [false, true] {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let _icons = icons::Icons::load(&ctx, None);
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            model::seed_demo(&mut world.inventory, Uuid::from_u128(1));
            world.rlva.configure(true);
            let target = Uuid::from_u128(723);
            let folder = Uuid::from_u128(704);
            let name = world.inventory.items[&target].name.clone();
            let links: Vec<_> = world.inventory.folders[&folder]
                .items
                .iter()
                .copied()
                .filter(|id| world.inventory.items[id].asset_id == target)
                .collect();
            assert!(!links.is_empty());
            world.inventory.folders.get_mut(&folder).expect("outfit").items = links;
            let mut st = AppearanceUi::default();
            st.open_outfit(folder);
            st.reveal_outfit = None;
            st.profile_item = profile.then_some(target);
            let mut command = aurora_net::ChatMessage {
                from_name: String::new(),
                source_id: Uuid::from_u128(9000),
                owner_id: Uuid::from_u128(1),
                source_type: aurora_net::ChatSourceType::Object,
                chat_type: aurora_net::ChatType::OwnerSay,
                region: None,
                position: glam::Vec3::ZERO,
                message: String::new(),
            };
            for (restriction, enabled) in [("n", false), ("y", true), ("n", false), ("disabled", true)] {
                if restriction == "disabled" {
                    world.rlva.configure(false);
                } else {
                    command.message = format!("@showinv={restriction}");
                    assert!(world.rlva.receive(&command));
                }
                assert_eq!(world.rlva.has("showinv"), !enabled);
                for _ in 0..5 {
                    draw(&ctx, &mut world, &mut st, None);
                }
                let label = aurora_i18n::tr!("ui-appearance-items-show-original");
                let actions = if profile {
                    let pos = label_position(&ctx, &mut world, &mut st, label);
                    modified_click(&ctx, &mut world, &mut st, pos, egui::Modifiers::NONE, egui::PointerButton::Primary)
                } else {
                    // RlvBehaviourToggleHandler<RLV_BHVR_SHOWINV>::onCommandToggle
                    // (rlvhandler.cpp): the outfits tab is left for the worn
                    // one, and the outfit's rows go with it
                    if !enabled {
                        assert_eq!(st.tab, 2, "@showinv leaves the outfits tab");
                        continue;
                    }
                    // the release leaves the window on the worn tab
                    st.open_outfit(folder);
                    st.reveal_outfit = None;
                    for _ in 0..5 {
                        draw(&ctx, &mut world, &mut st, None);
                    }
                    click_row(
                        &ctx,
                        &mut world,
                        &mut st,
                        &name,
                        egui::Modifiers::NONE,
                        egui::PointerButton::Secondary,
                    );
                    click_menu(&ctx, &mut world, &mut st, label)
                };
                if enabled {
                    assert!(
                        matches!(actions.as_slice(), [Action::ShowOriginal(id)] if *id == target),
                        "profile={profile}, restriction={restriction}: {actions:?}"
                    );
                } else {
                    assert!(actions.is_empty(), "profile={profile}: a disabled command must not dispatch");
                }
            }
        }
    }
}
