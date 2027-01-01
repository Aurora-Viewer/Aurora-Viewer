// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llinventoryfilter.cpp, newview/llinventoryfilter.h,
//   newview/llinventorygallery.cpp, newview/llinventorygallery.h,
//   newview/llinventoryobserver.cpp, newview/llinventoryobserver.h,
//   newview/llinventorypanel.cpp, newview/llpanelmaininventory.cpp,
//   newview/llpanelmaininventory.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Aurora's inventory window (`Settings::classic_inventory` off): one
//! window that widens. At its default size, the Legacy Viewer's tree under
//! icon tabs, with the selection's card at the bottom. From ~720 px the
//! tabs become shortcuts in a column at the left above the folders, and the
//! list an explorer of one folder with its columns. From ~1040 px a
//! details pane opens at the right, the filters show as chips and a status
//! bar counts the list. Its parts: the rows (`rows`), the "CMT" choice of
//! the rights the rows show (`rights`), the column (`sidebar`), the
//! toolbars and filter chips (`toolbar`) and the cards of the selection
//! (`details`). The tree, the search, the drag and drop, the menus and the
//! dialogs are the inventory's own, shared with the Legacy window.

mod breadcrumb;
mod columns;
mod details;
pub(super) mod filter;
mod gallery;
mod history;
pub(crate) mod marquee;
mod rights;
pub(super) mod rows;
mod sidebar;
mod smart_bar;
pub(crate) use smart_bar::Draft as SmartDraft;
pub(super) mod tabs;
mod toolbar;

pub(super) use breadcrumb::{PathEdit, SEPARATOR as PATH_SEPARATOR, path_text};
pub(super) use columns::ColumnFit;
pub(super) use history::{History, Place};
pub(super) use marquee::Marquee;
pub(super) use rights::button as rights_button;
pub(super) use sidebar::Sidebar;
pub(super) use tabs::Tabs;

use super::permissions::Rights;
use super::*;
use crate::ui::{menu, widgets};
use egui::{Rect, Sense};

/// The three widths of the window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    /// The tree under its tabs (the default size).
    Compact,
    /// The column of shortcuts and folders, the explorer.
    Medium,
    /// The details pane, the filter chips, the status bar.
    Wide,
}

impl Layout {
    /// Body widths from which the window changes (its outer width is 20 px
    /// more: about 720 and 1040 px).
    pub const MEDIUM: f32 = 700.0;
    pub const WIDE: f32 = 1020.0;

    pub fn for_width(width: f32) -> Self {
        if width >= Self::WIDE {
            Self::Wide
        } else if width >= Self::MEDIUM {
            Self::Medium
        } else {
            Self::Compact
        }
    }

    /// The layout of the window `id` as it was last drawn (its title bar is
    /// laid out before its body).
    pub fn of_window(ctx: &egui::Context, id: &str) -> Self {
        widgets::floater_size(ctx, id).map_or(Self::Compact, |size| Self::for_width(size.x - 20.0))
    }
}

/// How the rows of Aurora's window draw this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub layout: Layout,
    pub rights: Rights,
    pub columns: view::ExplorerPreferences,
    /// The explorer's list is drawn: its folders go in rather than open.
    pub explorer: bool,
}

/// The wide width the "Widen" button of the title bar gives the window.
const WIDE_SIZE: f32 = 1180.0;

/// "Widen the window": the explorer with its details pane, as tall as it is.
pub fn widen(ctx: &egui::Context, id: &str) {
    let height = widgets::floater_size(ctx, id).map_or(DEFAULT_SIZE.y, |size| size.y);
    widgets::size_floater(ctx, id, egui::vec2(WIDE_SIZE, height.max(DEFAULT_SIZE.y)));
}

/// The size "Compact view" gives a window of `size`: back to the tree at
/// the default width, as tall as it is (#4465: the wider window had no way
/// back but dragging its edge).
fn narrowed(size: Option<egui::Vec2>) -> egui::Vec2 {
    egui::vec2(DEFAULT_SIZE.x, size.map_or(DEFAULT_SIZE.y, |size| size.y))
}

/// "Compact view": the tree under its tabs, as tall as the window is.
pub fn narrow(ctx: &egui::Context, id: &str) {
    let size = egui::AreaState::load(ctx, egui::Id::unique(id)).and_then(|state| state.size);
    widgets::size_floater(ctx, id, narrowed(size));
}

/// `AURORA_DEMO_INVENTORY=aurora|aurora-medium|aurora-wide|aurora-rights`,
/// each width also with `-no-details`.
fn demo_mode() -> Option<&'static str> {
    static MODE: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    MODE.get_or_init(|| {
        std::env::var("AURORA_DEMO_INVENTORY")
            .ok()
            .filter(|mode| mode.starts_with("aurora"))
    })
    .as_deref()
}

/// Whether one of Aurora's inventory scenarios runs.
pub fn demo_active() -> bool {
    demo_mode().is_some()
}

/// The folder window of `aurora-folder-window` (its id names its layout).
pub const DEMO_FOLDER_WINDOW: Uuid = Uuid::from_u128(0xA0F0);

/// The demo's window at the width of its layout, whatever size an earlier
/// run left in the layout file.
pub fn demo_place(ctx: &egui::Context, frame: u64) {
    let Some(mode) = demo_mode() else { return };
    if frame == 2 {
        // "-no-details": the same width, the details hidden
        let size = match mode.strip_suffix("-no-details").unwrap_or(mode) {
            "aurora-medium"
            | "aurora-sidebar-medium"
            | "aurora-worn-medium"
            | "aurora-delete-confirm-medium"
            | "aurora-gallery-medium"
            | "aurora-explorer-medium"
            | "aurora-explorer-enter"
            | "aurora-explorer-enter-ctrl-a"
            | "aurora-received-folder"
            | "aurora-received-folder-narrowed" => egui::vec2(800.0, 640.0),
            "aurora-wide"
            | "aurora-gallery"
            | "aurora-system-folders"
            | "aurora-gallery-system-folders"
            | "aurora-filtered"
            | "aurora-recent-date-cleared"
            | "aurora-gallery-large"
            | "aurora-explorer"
            | "aurora-explorer-path"
            | "aurora-explorer-menu"
            | "aurora-explorer-undo"
            | "aurora-explorer-band"
            | "aurora-explorer-band-selected"
            | "aurora-explorer-band-empty"
            | "aurora-explorer-tabs"
            | "aurora-explorer-split"
            | "aurora-combination"
            | "aurora-worn-wide"
            | "aurora-sidebar-wide"
            | "aurora-smart-wide"
            | "aurora-keyboard-wide"
            | "aurora-type-ahead-ime"
            | "aurora-ime"
            | "aurora-delete-confirm-wide"
            | "aurora-rights"
            | "aurora-columns"
            | "aurora-columns-hidden"
            | "aurora-columns-all"
            | "aurora-explorer-filter"
            | "aurora-explorer-preview"
            | "aurora-compact"
            | "aurora-groups"
            | "aurora-folder-previews"
            | "aurora-tiles"
            | "aurora-received-filing"
            | "aurora-received-unread"
            | "aurora-received-sort"
            | "aurora-received-sort-name" => egui::vec2(WIDE_SIZE, 720.0),
            _ if mode.starts_with("aurora-menu-") => egui::vec2(WIDE_SIZE, 720.0),
            _ => egui::vec2(DEFAULT_SIZE.x, 640.0),
        };
        if let Some(wide) = mode.strip_prefix("aurora-folder-window") {
            // the main window narrow at the left, the folder window beside it
            widgets::place_floater(ctx, "inventory", egui::pos2(30.0, 60.0), egui::vec2(DEFAULT_SIZE.x, 640.0));
            let size = if wide.is_empty() {
                egui::vec2(420.0, 560.0)
            } else {
                egui::vec2(WIDE_SIZE, 720.0)
            };
            let pos = if wide.is_empty() {
                egui::pos2(490.0, 60.0)
            } else {
                egui::pos2(300.0, 80.0)
            };
            widgets::place_floater(ctx, &format!("inventory_{DEMO_FOLDER_WINDOW}"), pos, size);
            return;
        }
        if mode == "aurora-single-folder-window" {
            // the main window narrow at the left, the single folder window
            // beside it at the explorer's width
            widgets::place_floater(ctx, "inventory", egui::pos2(30.0, 60.0), egui::vec2(DEFAULT_SIZE.x, 640.0));
            widgets::place_floater(
                ctx,
                &format!("inventory_{DEMO_FOLDER_WINDOW}"),
                egui::pos2(490.0, 60.0),
                egui::vec2(800.0, 560.0),
            );
            return;
        }
        if mode == "aurora-additional" {
            // the main window, the additional window opened on its left
            let main = egui::pos2(30.0 + DEFAULT_SIZE.x + 12.0, 60.0);
            widgets::place_floater(ctx, "inventory", main, egui::vec2(DEFAULT_SIZE.x, 640.0));
            widgets::place_floater(ctx, &floater_id(ADDITIONAL_WINDOW), egui::pos2(30.0, 60.0), DEFAULT_SIZE);
            return;
        }
        widgets::place_floater(ctx, "inventory", egui::pos2(30.0, 60.0), size);
    }
}

/// The count after the title: the number alone at the narrow width.
pub fn item_count(inv: &Inventory, layout: Layout) -> String {
    let count = inv.total_count();
    let number = aurora_i18n::integer(count as i64);
    if layout == Layout::Compact {
        number
    } else {
        aurora_i18n::tr!("inventory-items-count", count = count, number = number)
    }
}

/// The state of the title bar's right end: synchronised, or folders still
/// being fetched.
pub fn sync_state(p: &Palette, inv: &Inventory, st: &InventoryUi) -> (egui::Color32, String) {
    let fetching = !inv.queue.is_empty() || st.fetch_all || inv.folders.values().any(|f| f.state == FetchState::Fetching);
    let failed = inv.folders.values().any(|f| f.state == FetchState::Failed);
    if fetching {
        (p.muted_dim, aurora_i18n::tr!("inventory-syncing").to_owned())
    } else if failed {
        (p.amber, aurora_i18n::tr!("inventory-sync-incomplete").to_owned())
    } else {
        (p.teal, aurora_i18n::tr!("inventory-synced").to_owned())
    }
}

/// What the shortcuts count. Counted once, then followed from the items
/// the inventory changes (`Items::changed_since`), as the Second Life
/// viewer's panels follow an LLInventoryObserver's changed ids: counting
/// 300,000 items again cost a frame of about 40 ms at every wear or detach.
/// Everything is counted again when the folders move, the recent cutoff or
/// the searched folders change, at most twice a second.
#[derive(Default)]
pub struct Counts {
    /// The cutoff, the searched folders and the folders' places it counted
    /// with (`Counts::shape`).
    key: Option<(i64, bool, bool, bool, u64)>,
    at: Option<std::time::Instant>,
    generation: Option<u64>,
    /// The item journal's revision the counts follow.
    revision: u64,
    /// The folders the Recent count leaves out (Trash, outfits, Library,
    /// as the options say).
    skipped: view::IdSet,
    cutoff: i64,
    recent_ids: view::IdSet,
    favorite_items: view::IdSet,
    pub recent: usize,
    pub favorites: usize,
    pub received: usize,
    pub trash: usize,
}

impl Counts {
    /// The folders' places and types, order-free: a change of any moves
    /// what the scopes hold.
    fn shape(inv: &Inventory) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut sum = inv.folders.len() as u64;
        for (id, f) in &inv.folders {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (id, f.info.parent, f.info.type_default, f.library).hash(&mut hasher);
            sum = sum.wrapping_add(hasher.finish());
        }
        sum
    }

    fn is_recent(&self, it: &aurora_net::inventory::InvItem) -> bool {
        it.created_at > 0 && it.created_at >= self.cutoff && !self.skipped.contains(&it.parent)
    }

    fn update(&mut self, inv: &Inventory, prefs: &InventoryPreferences) {
        use rayon::prelude::*;
        if self.generation == Some(inv.generation) && self.at.is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(1)) {
            return;
        }
        let cutoff = view::recent_cutoff(prefs, view::now());
        let key = (
            cutoff,
            prefs.search_trash,
            prefs.search_library,
            prefs.search_outfits,
            Self::shape(inv),
        );
        let followed = self.key == Some(key)
            && inv
                .items
                .changed_since(self.revision)
                .map(|changed| {
                    for id in changed {
                        match inv.items.get(&id) {
                            Some(it) => {
                                if self.is_recent(it) {
                                    self.recent_ids.insert(id);
                                } else {
                                    self.recent_ids.remove(&id);
                                }
                                if it.favorite {
                                    self.favorite_items.insert(id);
                                } else {
                                    self.favorite_items.remove(&id);
                                }
                            }
                            None => {
                                self.recent_ids.remove(&id);
                                self.favorite_items.remove(&id);
                            }
                        }
                    }
                })
                .is_some();
        if !followed {
            if self.key.is_some() && self.at.is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(500)) {
                return;
            }
            let roots = |kinds: &[i32]| kinds.iter().filter_map(|kind| rules::system(inv, *kind)).collect::<Vec<_>>();
            let mut skipped = view::IdSet::default();
            // The Recent tab's items (LLInventoryFilter::checkAgainstFilterType
            // with the "since logout" age), in the folders it searches.
            if !prefs.search_trash {
                skipped.extend(view::within(inv, &roots(&[14])));
            }
            if !prefs.search_outfits {
                skipped.extend(view::within(inv, &roots(&[46, 48])));
            }
            if !prefs.search_library {
                skipped.extend(view::within(inv, &[inv.lib_root]));
            }
            self.skipped = skipped;
            self.cutoff = cutoff;
            let this = &*self;
            let recent_ids = inv
                .items
                .par_iter()
                .filter(|(_, it)| this.is_recent(it))
                .map(|(id, _)| *id)
                .collect();
            // Count explicit favorites, not every outfit link whose original
            // has a star (LLInventoryFavoritesItemsPanel::findAndInitRootContent).
            let favorite_items = inv.items.par_iter().filter(|(_, it)| it.favorite).map(|(id, _)| *id).collect();
            self.recent_ids = recent_ids;
            self.favorite_items = favorite_items;
            self.key = Some(key);
        }
        self.revision = inv.items.revision();
        self.generation = Some(inv.generation);
        self.at = Some(std::time::Instant::now());
        self.recent = self.recent_ids.len();
        self.favorites = self.favorite_items.len() + inv.folders.values().filter(|f| f.info.favorite).count();
        let held = |kind: i32| {
            rules::system(inv, kind)
                .and_then(|id| inv.folders.get(&id))
                .map_or(0, |f| f.items.len() + f.children.len())
        };
        self.received = crate::world::received_items::deliveries(inv).count();
        self.trash = held(14);
    }
}

/// Aurora's window: the layout of its width.
#[allow(clippy::too_many_arguments)]
pub(super) fn contents(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    inv: &mut Inventory,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    images: &std::collections::HashMap<Uuid, egui::TextureHandle>,
    actions: &mut Vec<InvAction>,
) {
    // In the split view each pane is an explorer, without the column below
    // the medium width (Dolphin's split view keeps its places panel aside).
    // A single folder window ("Open in a new window") is the explorer at
    // every width, and never has the column: it shows one folder, as the
    // single folder mode of the Second Life viewer's LLPanelMainInventory
    // (indra/newview/llpanelmaininventory.cpp), which has no tree (#6210).
    let width = Layout::for_width(ui.available_width());
    st.narrow_width = width == Layout::Compact;
    let single = st.single_folder.is_some();
    let narrow = (st.split || single) && width == Layout::Compact;
    let layout = if narrow { Layout::Medium } else { width };
    let compact_now = layout == Layout::Compact;
    let switched = st.aurora.is_some_and(|last| (last.layout == Layout::Compact) != compact_now);
    st.aurora = Some(Frame {
        layout,
        rights: prefs.rights,
        columns: prefs.explorer,
        explorer: false,
    });
    controls::init_filters(st, prefs);
    // the counts are the sidebar's, which the narrow window has not
    if st.scope.is_nil() && layout != Layout::Compact {
        let _timed = crate::frame_profile::Scope::new("inv_counts");
        st.counts.update(inv, prefs);
    }
    // A folder window's explorer stays under its folder.
    let base = base(inv, st);
    if st.browse.is_nil() || !inv.folders.contains_key(&st.browse) || (base != inv.root && !rules::under(inv, st.browse, base)) {
        st.browse = base;
        st.browse_moved_itself();
    }
    if switched {
        st.reveal_in_new_layout(inv, compact_now);
    }
    if layout != Layout::Compact {
        st.demo_explorer_now(inv);
        st.history.retain(|id| inv.folders.contains_key(&id));
        tabs::retain(st, prefs, inv);
        if st.history.observe(history::Place::of(st)) {
            // the keyboard's place and a typed path belong to the folder left
            st.focus = None;
            st.path_edit = None;
        }
    } else {
        st.path_edit = None;
    }
    match layout {
        Layout::Compact => compact(ui, p, icons, inv, st, prefs, facts, images, actions),
        Layout::Medium | Layout::Wide => explorer(ui, p, icons, inv, st, prefs, facts, images, actions, layout, narrow || single),
    }
    row_menu(ui, p, inv, st, prefs, facts, actions);
}

/// Windows Explorer's Ctrl+Shift+1…6, in its order: the gallery's large,
/// medium (the Legacy Viewer's 128) and small pictures, the Compact view,
/// the Details (the list), the Tiles.
pub(super) fn set_view(prefs: &mut InventoryPreferences, folder: Uuid, key: u8) {
    use view::ExplorerView;
    let (view, side) = match key {
        1 => (ExplorerView::Gallery, Some(192)),
        2 => (ExplorerView::Gallery, Some(0)),
        3 => (ExplorerView::Gallery, Some(96)),
        4 => (ExplorerView::Compact, None),
        5 => (ExplorerView::List, None),
        _ => (ExplorerView::Tiles, None),
    };
    prefs.set_view_in(folder, view);
    if let Some(side) = side {
        prefs.explorer.tile_size = side;
    }
}

/// Where the window's folders start: the root, or a folder window's folder.
pub(super) fn base(inv: &Inventory, st: &InventoryUi) -> Uuid {
    if st.scope.is_nil() { inv.root } else { st.scope }
}

/// The menu a row's "more actions" button opened.
fn row_menu(
    ui: &mut egui::Ui,
    p: &Palette,
    inv: &Inventory,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
) {
    let Some((id, pos)) = st.row_menu else { return };
    let mut open = true;
    menu::popup_at(
        ui.ctx(),
        egui::Id::unique(("inventory_row_menu", st.ui_id)),
        pos,
        &mut open,
        p,
        |ui| {
            if st.background_menu {
                context::show_background(ui, p, inv, id, st, prefs, facts, actions);
            } else {
                context::show(ui, p, inv, id, st, prefs, facts, actions);
            }
        },
    );
    if !open || !(inv.items.contains_key(&id) || inv.folders.contains_key(&id)) {
        st.row_menu = None;
        st.background_menu = false;
    }
}

/// The letters typed to find a row, at the list's top right while they
/// count (Aurora's: the Legacy Viewer's and Explorer's type-ahead show
/// nothing, which leaves it unknown).
fn type_ahead_label(ui: &egui::Ui, p: &Palette, st: &InventoryUi, list: Rect) {
    let now = ui.input(|i| i.time);
    let Some(text) = st.type_ahead.shown(now) else { return };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), egui::FontId::proportional(12.5), p.ink);
    let size = galley.size() + egui::vec2(16.0, 8.0);
    let rect = Rect::from_min_size(egui::pos2(list.right() - size.x - 14.0, list.top() + 6.0), size);
    let painter = ui.painter().with_clip_rect(list);
    painter.rect_filled(rect, ui.visuals().window_corner_radius, p.raised);
    painter.rect_stroke(
        rect,
        ui.visuals().window_corner_radius,
        egui::Stroke::new(1.0, p.violet),
        egui::StrokeKind::Inside,
    );
    painter.galley(rect.min + egui::vec2(8.0, 4.0), galley, p.ink);
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
}

/// Lay `body` out in exactly `height` of the room left: the list keeps the
/// size it is given, whatever it shows (a list measuring a pixel more than
/// its room made a resizable window grow at every frame).
fn in_rect<R>(ui: &mut egui::Ui, rect: Rect, salt: &str, body: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .id_salt(salt)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    body(&mut child)
}

/// The room left, split into the list and a foot `foot` high under it,
/// 6 px apart: together exactly the room, whatever they draw. An empty
/// foot leaves the whole room to the list.
fn list_and_foot(ui: &egui::Ui, foot: f32) -> (Rect, Rect, Rect) {
    let gap = if foot > 0.0 { 6.0 } else { 0.0 };
    let room = ui.available_rect_before_wrap();
    let split = (room.bottom() - foot).max(room.top() + 60.0);
    let list = Rect::from_min_max(room.min, egui::pos2(room.right(), split - gap));
    let foot = Rect::from_min_max(egui::pos2(room.left(), split), room.max);
    (room, list, foot)
}

/// The height of the selection's card at the bottom: none once hidden.
fn card_height(prefs: &InventoryPreferences) -> f32 {
    if prefs.show_details { details::STRIP } else { 0.0 }
}

/// The narrow window: tabs, search, the tree, the selection's card.
#[allow(clippy::too_many_arguments)]
fn compact(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    inv: &mut Inventory,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    images: &std::collections::HashMap<Uuid, egui::TextureHandle>,
    actions: &mut Vec<InvAction>,
) {
    // a folder window has no tabs
    if st.scope.is_nil() {
        toolbar::tabs(ui, p, inv, st, prefs);
        ui.add_space(6.0);
    }
    toolbar::search_row(ui, p, inv, st, prefs, Layout::Compact, actions);
    ui.add_space(4.0);
    let (root, filtered) = list_scope(inv, st, prefs, facts);
    let message = toolbar::message(p, st);
    let foot_h = card_height(prefs) + if message.is_some() { toolbar::MESSAGE } else { 0.0 };
    let (room, list_rect, foot) = list_and_foot(ui, foot_h);
    let revealing = st.reveal;
    let out = in_rect(ui, list_rect, "aurora_inventory_list_room", |ui| {
        list(
            ui,
            p,
            icons,
            inv,
            st,
            prefs,
            facts,
            actions,
            list_rect.height(),
            root,
            filtered,
            false,
        )
    });
    // The folders above a revealed entry are open: one the tree still does
    // not list (in the Library, hidden) is never drawn, and does not keep
    // the next selection from being revealed (`reveal_in_new_layout`).
    if let Some(id) = st.reveal
        && revealing == Some(id)
        && !filtered
        && !root.is_nil()
        && (id == inv.lib_root || !st.reveal_path.is_empty())
        && (inv.items.contains_key(&id) || inv.folders.contains_key(&id))
        && !st.pending_select.as_ref().is_some_and(|pending| pending.id == id)
        && !st.plain.order.contains(&id)
    {
        st.reveal = None;
        st.reveal_path.clear();
    }
    let zone = ui.interact(out.inner_rect, ui.scope_id().with("aurora_list_zone"), Sense::hover());
    let target = list_destination(st, root);
    task_drop::target(ui, p, &zone, inv, target, actions);
    drag::target(ui, p, &zone, inv, target, st, prefs, facts, actions);
    in_rect(ui, foot, "aurora_inventory_foot", |ui| {
        if let Some((text, color)) = message {
            toolbar::message_line(ui, st, &text, color);
        }
        if prefs.show_details {
            details::strip(ui, p, icons, inv, st, prefs, facts, images, actions);
        }
    });
    ui.advance_cursor_after_rect(room);
    clipboard::shortcuts(ui, inv, target, st, prefs, facts, actions);
    drag::drop_menu(ui, p, inv, st, prefs, facts, actions);
}

/// The medium and wide window: the column at the left, the explorer, and
/// the details pane at the wide width.
#[allow(clippy::too_many_arguments)]
fn explorer(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    inv: &mut Inventory,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    images: &std::collections::HashMap<Uuid, egui::TextureHandle>,
    actions: &mut Vec<InvAction>,
    layout: Layout,
    narrow: bool,
) {
    let window = ui.max_rect();
    history::input(ui, inv, st, prefs, actions, window);
    if clipboard::list_has_focus(ui, st) && !ui.ctx().text_edit_focused() {
        tabs::input(ui, st, prefs);
    }
    tabs::strip(ui, p, inv, st, prefs, facts, actions);
    toolbar::explorer_row(ui, p, inv, st, prefs, facts, layout, actions);
    ui.add_space(8.0);
    let area = ui.available_rect_before_wrap();
    let pane_w = if layout == Layout::Wide && prefs.show_details { 300.0 } else { 0.0 };
    const GAP: f32 = 8.0;
    let side_w = if narrow {
        0.0
    } else {
        columns::sidebar(ui, p, area, pane_w, layout, &mut prefs.explorer)
    };
    let side = Rect::from_min_size(area.min, egui::vec2(side_w, area.height()));
    let pane = Rect::from_min_max(egui::pos2(area.right() - pane_w, area.top()), area.max);
    let content = Rect::from_min_max(
        egui::pos2(if narrow { area.left() } else { side.right() + GAP }, area.top()),
        egui::pos2(if pane_w > 0.0 { pane.left() - GAP } else { area.right() }, area.bottom()),
    );
    if !narrow {
        let mut side_ui = ui.new_child(egui::UiBuilder::new().max_rect(side).id_salt("aurora_inventory_side"));
        side_ui.set_clip_rect(side.intersect(ui.clip_rect()));
        sidebar::show(&mut side_ui, p, icons, inv, st, prefs, facts, actions);
    }
    let mut content_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(content)
            .id_salt("aurora_inventory_content")
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    content_ui.set_clip_rect(content.intersect(ui.clip_rect()));
    explorer_list(&mut content_ui, p, icons, inv, st, prefs, facts, images, actions, layout);
    if pane_w > 0.0 {
        let mut pane_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(pane)
                .id_salt("aurora_inventory_details")
                .layout(egui::Layout::top_down(egui::Align::Min)),
        );
        pane_ui.set_clip_rect(pane.intersect(ui.clip_rect()));
        details::pane(&mut pane_ui, p, icons, inv, st, prefs, facts, images, actions);
    }
    ui.advance_cursor_after_rect(area);
}

/// The folder whose list holds `id`'s row in the explorer: its parent, and
/// My Inventory for the Library, whose own parent is none (`library_last`).
/// None when that folder is not in the inventory.
pub(super) fn shown_in(inv: &Inventory, id: Uuid) -> Option<Uuid> {
    let folder = if !id.is_nil() && id == inv.lib_root {
        inv.root
    } else {
        rules::parent(inv, id)?
    };
    inv.folders.contains_key(&folder).then_some(folder)
}

/// The folder the explorer goes to for the entry `id` to reveal, and whether
/// that is the entry itself, a folder to show opened.
fn revealed_in(inv: &Inventory, st: &InventoryUi, id: Uuid) -> Option<(Uuid, bool)> {
    if st.reveal_path.contains(&id) && inv.folders.contains_key(&id) {
        return Some((id, true));
    }
    shown_in(inv, id).map(|folder| (folder, false))
}

/// The middle of the explorer: where it is, the columns, the list, and the
/// selection's card (medium) or the status bar (wide).
#[allow(clippy::too_many_arguments)]
fn explorer_list(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    inv: &mut Inventory,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    images: &std::collections::HashMap<Uuid, egui::TextureHandle>,
    actions: &mut Vec<InvAction>,
    layout: Layout,
) {
    match layout {
        Layout::Wide => toolbar::chips(ui, p, st, prefs),
        _ => toolbar::breadcrumb_row(ui, p, inv, st, prefs, facts, actions),
    }
    // a copied folder still waiting (`show_copied_folder`) gives up its
    // reveal before it would take the explorer back to its folder, when the
    // sidebar or the chips just went elsewhere this frame
    st.sees_shared_view(prefs);
    st.drop_stale_pending();
    let list_id = ui.scope_id().with("aurora_inventory_list");
    let Some(mut frame) = st.aurora else { return };
    frame.rights = prefs.rights;
    frame.columns = prefs.explorer;
    if let Some(key) = st.view_key.take() {
        set_view(prefs, st.browse, key);
    }
    // Alt+P: the details pane, shown if hidden, previews the selection
    if std::mem::take(&mut st.toggle_preview) {
        prefs.preview_pane = !prefs.preview_pane || !prefs.show_details;
        prefs.show_details |= prefs.preview_pane;
    }
    let (root, filtered) = list_scope(inv, st, prefs, facts);
    let explore = !filtered && !root.is_nil();
    // the folder filter's bar, for the folder shown (a search has its own)
    if explore {
        filter::bar(ui, p, st);
        // what the user just typed there cancels a copied folder waiting,
        // before its reveal would empty the filter in another folder
        st.drop_stale_pending();
    }
    // A search or a filter lists its results, from every folder, as rows:
    // the tiles show one folder, the one gone to below for a revealed entry.
    let shown = if explore {
        let going = st.reveal.and_then(|id| revealed_in(inv, st, id));
        prefs.view_in(going.map_or(st.browse, |(folder, _)| folder))
    } else {
        view::ExplorerView::List
    };
    // the combination view titles its list under its tiles
    if shown == view::ExplorerView::List {
        rows::header(ui, p, frame, list_id, prefs, st.tab, &mut st.column_fit);
        frame.columns = prefs.explorer;
        // a sort a column title just chose cancels a copied folder still
        // waiting, before its reveal below would move the explorer
        st.sees_shared_view(prefs);
        st.drop_stale_pending();
    }
    st.aurora = Some(frame);
    ui.add_space(2.0);
    let message = toolbar::message(p, st);
    let foot_h = match layout {
        Layout::Medium => card_height(prefs) + if message.is_some() { toolbar::MESSAGE } else { 0.0 },
        _ => toolbar::STATUS,
    };
    let (room, list_rect, foot) = list_and_foot(ui, foot_h);
    let list_h = list_rect.height();
    let target = if explore { st.browse } else { list_destination(st, root) };
    let out = if explore {
        // A revealed entry (Find original, a new item) shows in its folder;
        // a folder to show opened is gone into.
        let mut revealed = false;
        let waits = |st: &InventoryUi, id: Uuid| st.pending_select.as_ref().is_some_and(|pending| pending.id == id);
        if let Some(id) = st.reveal {
            let going = revealed_in(inv, st, id);
            if let Some((folder, _)) = going {
                revealed = st.browse != folder;
                st.browse = folder;
                // the copied or received folder's own reveal: not the
                // user's move
                if st.follows(id) {
                    st.browse_moved_itself();
                }
            }
            st.reveal_path.clear();
            if going.is_some_and(|(_, into)| into) {
                st.reveal = None;
            }
        }
        // Collapse and Expand belong to the tree.
        st.expand_all = None;
        let browse = st.browse;
        std::mem::swap(&mut st.plain, &mut st.flat);
        st.plain.set_tiles(gallery::tiles(shown));
        // another folder starts with an empty filter (the bar stays open)
        if st.folder_filter_at.is_some_and(|at| at != browse)
            && let Some(text) = &mut st.folder_filter
        {
            text.clear();
            // the reveal's own doing: a copied folder waiting keeps waiting
            if revealed {
                st.folder_filter_emptied();
            }
        }
        st.folder_filter_at = Some(browse);
        st.plain.set_filter(st.folder_filter.as_deref().unwrap_or_default());
        // an entry to reveal that the filter hides would never be drawn and
        // would hold the explorer in this folder: the filter gives way, but
        // for a copied folder, which waits for it (`show_copied_folder`)
        if let Some(id) = st.reveal
            && !waits(st, id)
            && shown_in(inv, id).is_some()
            && !st.plain.kept(inv, id)
        {
            if let Some(text) = &mut st.folder_filter {
                text.clear();
            }
            st.folder_filter_emptied();
            st.plain.set_filter("");
        }
        // the Details list's groups (the tiles keep their own order)
        let group = if shown == view::ExplorerView::List {
            prefs.explorer.group_by
        } else {
            groups::GroupBy::None
        };
        st.plain.set_group(group, st.view.context_fingerprint());
        // so does a closed group
        if let Some(id) = st.reveal
            && !waits(st, id)
            && shown_in(inv, id).is_some()
        {
            st.plain.open_group_of(id);
        }
        st.plain.follow(st.copied_pin.as_ref().map(|pin| pin.since.id));
        if let Some(frame) = &mut st.aurora {
            frame.explorer = true;
        }
        // a row may set another while it is drawn (a link opened by a
        // double-click): that one is for the next frame
        let revealing = st.reveal;
        // a band drawn from the empty space selects rows or tiles
        let banded = shown != view::ExplorerView::Combination;
        if banded {
            marquee::begin(ui, st, list_rect);
        }
        let out = match shown {
            view::ExplorerView::List => in_rect(ui, list_rect, "aurora_inventory_list_room", |ui| {
                list(ui, p, icons, inv, st, prefs, facts, actions, list_h, browse, false, false)
            }),
            view::ExplorerView::Gallery | view::ExplorerView::Compact | view::ExplorerView::Tiles => {
                in_rect(ui, list_rect, "aurora_inventory_list_room", |ui| {
                    let style = gallery::Style::of(shown);
                    gallery::gallery(ui, p, icons, inv, st, prefs, facts, images, actions, list_h, browse, style)
                })
            }
            view::ExplorerView::Combination => {
                gallery::combination(ui, p, icons, inv, st, prefs, facts, images, actions, list_rect, list_id, browse)
            }
        };
        if banded {
            marquee::end(ui, p, st, list_rect, out.id, out.inner_rect);
        }
        // nor is one the list or the tiles do not hold ever drawn
        if let Some(id) = st.reveal
            && revealing == Some(id)
            && !waits(st, id)
            // one not loaded yet is still to come
            && shown_in(inv, id).is_some()
            && !st.plain.order.contains(&id)
        {
            st.reveal = None;
        }
        // The keys act on the folder listed, as its rows, menus and arrows
        // do: Enter goes into a folder (`keyboard::open_selected`) instead of
        // folding it in the tree hidden behind the explorer (#5376).
        clipboard::shortcuts(ui, inv, target, st, prefs, facts, actions);
        if let Some(frame) = &mut st.aurora {
            frame.explorer = false;
        }
        std::mem::swap(&mut st.plain, &mut st.flat);
        out
    } else {
        // Recent, Worn, Favorites and the results take the band too
        marquee::begin(ui, st, list_rect);
        let out = in_rect(ui, list_rect, "aurora_inventory_list_room", |ui| {
            list(ui, p, icons, inv, st, prefs, facts, actions, list_h, root, filtered, false)
        });
        marquee::end(ui, p, st, list_rect, out.id, out.inner_rect);
        out
    };
    widgets::remember_scroll_bar(ui, list_id, &out);
    type_ahead_label(ui, p, st, list_rect);
    // between the tiles too, what is dropped goes into the folder shown
    let zone_rect = if shown == view::ExplorerView::List {
        out.inner_rect
    } else {
        list_rect
    };
    let zone = ui.interact(zone_rect, ui.scope_id().with("aurora_list_zone"), Sense::hover());
    task_drop::target(ui, p, &zone, inv, target, actions);
    drag::target(ui, p, &zone, inv, target, st, prefs, facts, actions);
    in_rect(ui, foot, "aurora_inventory_foot", |ui| match layout {
        Layout::Medium => {
            if let Some((text, color)) = message {
                toolbar::message_line(ui, st, &text, color);
            }
            if prefs.show_details {
                details::strip(ui, p, icons, inv, st, prefs, facts, images, actions);
            }
        }
        _ => toolbar::status_bar(ui, p, st, explore, message),
    });
    ui.advance_cursor_after_rect(room);
    // the explorer's folder took its keys while it was listed
    if !explore {
        clipboard::shortcuts(ui, inv, target, st, prefs, facts, actions);
    }
    drag::drop_menu(ui, p, inv, st, prefs, facts, actions);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_status_line_reports_folders_that_could_not_be_loaded() {
        let mut h = Harness::new(800.0);
        let p = crate::theme::Theme::default().palette();
        let (_, text) = sync_state(&p, &h.inv, &h.st);
        assert_eq!(text, aurora_i18n::tr!("inventory-synced"));
        let root = h.inv.root;
        h.inv.folders.get_mut(&root).expect("root").state = FetchState::Failed;
        let (color, text) = sync_state(&p, &h.inv, &h.st);
        assert_eq!(text, aurora_i18n::tr!("inventory-sync-incomplete"));
        assert_eq!(color, p.amber, "an incomplete load is a warning, not a success");
    }

    #[test]
    fn inventory_total_is_shared_by_every_title_width() {
        let mut inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        inv.created_folders(vec![aurora_net::inventory::InvFolder {
            id: inv.root,
            ..Default::default()
        }]);
        let number = aurora_i18n::integer(1);
        assert_eq!(item_count(&inv, Layout::Compact), number);
        for layout in [Layout::Medium, Layout::Wide] {
            assert_eq!(
                item_count(&inv, layout),
                aurora_i18n::tr!("inventory-items-count", count = 1, number = number.clone())
            );
        }
    }

    #[test]
    fn the_window_widens_into_the_explorer_then_the_details() {
        assert_eq!(Layout::for_width(DEFAULT_SIZE.x - 20.0), Layout::Compact);
        assert_eq!(Layout::for_width(699.0), Layout::Compact);
        assert_eq!(Layout::for_width(700.0), Layout::Medium);
        assert_eq!(Layout::for_width(1019.0), Layout::Medium);
        assert_eq!(Layout::for_width(WIDE_SIZE - 20.0), Layout::Wide);
    }

    #[test]
    fn compact_view_goes_back_to_the_tree_at_the_same_height() {
        let size = narrowed(Some(egui::vec2(WIDE_SIZE, 800.0)));
        assert_eq!(Layout::for_width(size.x - 20.0), Layout::Compact);
        assert_eq!(size.y, 800.0);
        assert_eq!(narrowed(None), DEFAULT_SIZE);
    }

    #[test]
    fn expanded_inventory_splitters_resize_without_selection_or_drag_actions() {
        for (width, scale) in [(800.0, 1.0), (WIDE_SIZE, 1.0), (800.0, 1.5), (WIDE_SIZE, 1.5)] {
            let mut h = Harness::new(width);
            h.ctx.set_pixels_per_point(scale);
            h.st.show_original(&h.inv, Uuid::from_u128(8100));
            h.frames(8);
            h.actions.clear();
            let selection = h.st.selection.clone();
            for key in [
                egui::Id::unique("inventory_sidebar_handle"),
                egui::Id::unique(("inventory_column_handle", 0_usize)),
                egui::Id::unique(("inventory_column_handle", 1_usize)),
                egui::Id::unique(("inventory_column_handle", 2_usize)),
            ] {
                let hit = h.ctx.data(|data| data.get_temp::<Rect>(key)).expect("splitter drawn");
                let start = hit.center();
                h.run(vec![egui::Event::PointerMoved(start)]);
                h.run(vec![egui::Event::PointerButton {
                    pos: start,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                }]);
                h.run(vec![egui::Event::PointerMoved(start + egui::vec2(-24.0, 0.0))]);
                h.run(vec![egui::Event::PointerMoved(start + egui::vec2(-48.0, 0.0))]);
                let changed = h.prefs.explorer;
                h.frames(3);
                assert_eq!(h.prefs.explorer, changed, "holding the pointer stationary cannot keep resizing");
                h.run(vec![egui::Event::PointerButton {
                    pos: start + egui::vec2(-48.0, 0.0),
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                }]);
                h.frames(3);
            }
            assert!(h.prefs.explorer.sidebar_width > 0);
            assert!(h.prefs.explorer.columns.slot(view::ColumnId::Kind).width > 0);
            assert!(h.prefs.explorer.columns.slot(view::ColumnId::Date).width > 0);
            assert_eq!(h.st.selection, selection);
            assert!(h.actions.is_empty(), "splitters cannot perform inventory operations");
            let saved = h.prefs.explorer;
            widgets::size_floater(&h.ctx, "aurora_inventory_test", egui::vec2(740.0, 560.0));
            h.frames(8);
            assert_eq!(h.prefs.explorer, saved, "fitting a smaller window preserves the requested widths");
            let header = h
                .ctx
                .data(|data| data.get_temp::<columns::Columns>(egui::Id::unique("inventory_header_columns")))
                .unwrap();
            let row = h
                .ctx
                .data(|data| data.get_temp::<columns::Columns>(egui::Id::unique(("inventory_row_columns", Uuid::from_u128(8101)))))
                .unwrap();
            assert!(
                (header.name_end - row.name_end).abs() < 0.5,
                "headers stay aligned with scrolled rows"
            );
            for id in [view::ColumnId::Kind, view::ColumnId::Rights, view::ColumnId::Date] {
                let (header, row) = (header.get(id), row.get(id));
                assert!((header.unwrap().min - row.unwrap().min).abs() < 0.5);
            }
            let hit = h
                .ctx
                .data(|data| data.get_temp::<Rect>(egui::Id::unique("inventory_sidebar_handle")))
                .unwrap();
            h.double_click(hit.center());
            assert_eq!(h.prefs.explorer.sidebar_width, 0, "double click restores the responsive default");
            h.click(h.row(8101).center(), Default::default());
            assert_eq!(h.st.selected, Some(Uuid::from_u128(8101)), "ordinary row selection still works");
        }
    }

    #[test]
    fn header_titles_sort_and_reverse_without_selecting_or_acting() {
        use view::{SortColumn, SortHeader};
        let mut h = Harness::new(WIDE_SIZE);
        h.st.show_original(&h.inv, Uuid::from_u128(8100));
        h.frames(8);
        h.actions.clear();
        let selection = h.st.selection.clone();
        let title = |h: &Harness, header: SortHeader| {
            h.ctx
                .data(|data| data.get_temp::<Rect>(egui::Id::unique(("inventory_column_title", header))))
                .expect("title drawn")
                .center()
        };
        let kind = SortHeader::Column(SortColumn::Kind);
        h.click(title(&h, kind), Default::default());
        h.frames(2);
        assert_eq!(h.prefs.sort.header(), (kind, false));
        h.click(title(&h, kind), Default::default());
        h.frames(2);
        assert_eq!(h.prefs.sort.header(), (kind, true), "a second click reverses");
        h.click(title(&h, SortHeader::Name), Default::default());
        h.frames(2);
        assert_eq!(h.prefs.sort.header(), (SortHeader::Name, false));
        assert_eq!(h.st.selection, selection);
        assert!(h.actions.is_empty(), "sorting performs no inventory operation");
    }

    #[test]
    fn titles_drag_columns_into_place_and_dividers_fit_them() {
        use view::{ColumnId, SortHeader};
        let mut h = Harness::new(WIDE_SIZE);
        h.st.show_original(&h.inv, Uuid::from_u128(8100));
        h.frames(8);
        h.actions.clear();
        let sort = h.prefs.sort;
        let title = |h: &Harness, header: SortHeader| {
            h.ctx
                .data(|data| data.get_temp::<Rect>(egui::Id::unique(("inventory_column_title", header))))
                .expect("title drawn")
        };
        // the date carried left of the type
        let from = title(&h, SortHeader::Date).center();
        let to = title(&h, ColumnId::Kind.header()).left_center() + egui::vec2(4.0, 0.0);
        h.run(vec![egui::Event::PointerMoved(from)]);
        h.run(vec![egui::Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        }]);
        for step in 1..=6 {
            h.run(vec![egui::Event::PointerMoved(from + (to - from) * (step as f32 / 6.0))]);
        }
        h.run(vec![egui::Event::PointerButton {
            pos: to,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        }]);
        h.frames(3);
        let order: Vec<_> = h.prefs.explorer.columns.0.iter().map(|s| s.id).collect();
        assert_eq!(order[..3], [ColumnId::Date, ColumnId::Kind, ColumnId::Rights]);
        assert_eq!(h.prefs.sort, sort, "a drag does not sort");
        assert!(h.actions.is_empty());
        // the divider right of the date fits it to its widest text
        h.prefs.explorer.columns.slot_mut(ColumnId::Date).width = 400;
        h.frames(3);
        let handle = h
            .ctx
            .data(|data| data.get_temp::<Rect>(egui::Id::unique(("inventory_column_handle", 1_usize))))
            .expect("the divider after the date");
        h.double_click(handle.center());
        h.frames(2);
        let fitted = h.prefs.explorer.columns.slot(ColumnId::Date).width;
        assert!((40..200).contains(&fitted), "fitted to its dates and title, got {fitted}");
        assert_eq!(h.prefs.sort, sort, "a fit does not sort");
    }

    #[test]
    fn alt_p_previews_a_notecards_text_and_a_texture_in_the_details_pane() {
        let mut h = Harness::new(WIDE_SIZE);
        h.st.show_original(&h.inv, Uuid::from_u128(8103));
        h.frames(4);
        let row = h.row(8103);
        h.click(egui::pos2(row.left() + 40.0, row.center().y), Default::default());
        let alt_p = if cfg!(target_os = "macos") {
            egui::Modifiers {
                shift: true,
                mac_cmd: true,
                command: true,
                ..Default::default()
            }
        } else {
            egui::Modifiers::ALT
        };
        h.actions.clear();
        h.run(vec![egui::Event::Key {
            key: egui::Key::P,
            physical_key: Some(egui::Key::P),
            pressed: true,
            repeat: false,
            modifiers: alt_p,
        }]);
        h.frames(2);
        assert!(h.prefs.preview_pane && h.prefs.show_details);
        let note = Uuid::from_u128(8103);
        let asked = |h: &Harness| h.actions.iter().any(|a| matches!(a, InvAction::PaneText(id) if *id == note));
        assert!(!asked(&h), "not before the selection has settled");
        h.frames(20);
        assert!(
            h.actions.iter().any(|a| matches!(a, InvAction::PaneText(id) if *id == note)),
            "the text is asked for"
        );
        // as the app answers
        let key = crate::ui::inventory::pane_key(&h.inv, note, 0).expect("a notecard");
        h.facts.pane_texts = std::sync::Arc::new([(key, PaneText::Text("Hello from the notecard".into()))].into());
        h.frames(2);
        let shown = h.ctx.data(|d| d.get_temp::<String>(egui::Id::unique("inventory_preview_text")));
        assert_eq!(shown.as_deref(), Some("Hello from the notecard"));
        // RLVa's @viewnote turns on: the text read before is not shown again
        h.inv.rlva_preview_mask = 2;
        h.ctx
            .data_mut(|d| d.remove_temp::<String>(egui::Id::unique("inventory_preview_text")));
        h.actions.clear();
        h.frames(2);
        let shown = h.ctx.data(|d| d.get_temp::<String>(egui::Id::unique("inventory_preview_text")));
        assert_eq!(shown, None, "@viewnote hides the text kept");
        assert!(
            h.actions.iter().any(|a| matches!(a, InvAction::PaneText(id) if *id == note)),
            "asked again under the new terms"
        );
        h.inv.rlva_preview_mask = 0;
        // a texture asks for its picture, unless RLVa's @viewtexture hides it
        let texture = Uuid::from_u128(8104);
        h.st.selection.clear();
        h.st.selection.insert(texture);
        h.st.selected = Some(texture);
        h.st.wanted_images.clear();
        h.frames(2);
        let asset = h.inv.items[&texture].asset_id;
        assert!(h.st.wanted_images.contains(&asset));
        h.inv.rlva_preview_mask = 1;
        h.st.wanted_images.clear();
        h.frames(2);
        assert!(!h.st.wanted_images.contains(&asset), "@viewtexture: the picture stays");
    }

    #[test]
    fn ctrl_shift_digits_switch_the_views_and_compact_and_tiles_keep_the_list_order() {
        let mut h = Harness::new(WIDE_SIZE);
        h.st.show_original(&h.inv, Uuid::from_u128(8100));
        h.frames(4);
        let listed = h.st.flat.order.clone();
        let row = h.row(8100);
        h.click(egui::pos2(row.left() + 40.0, row.center().y), Default::default());
        let digit = |h: &mut Harness, key| {
            let modifiers = if cfg!(target_os = "macos") {
                egui::Modifiers {
                    alt: true,
                    mac_cmd: true,
                    command: true,
                    ..Default::default()
                }
            } else {
                egui::Modifiers::CTRL | egui::Modifiers::SHIFT | egui::Modifiers::COMMAND
            };
            h.run(vec![egui::Event::Key {
                key,
                physical_key: Some(key),
                pressed: true,
                repeat: false,
                modifiers,
            }]);
            h.frames(3);
        };
        for (key, view, side) in [
            (egui::Key::Num1, view::ExplorerView::Gallery, 192),
            (egui::Key::Num3, view::ExplorerView::Gallery, 96),
            (egui::Key::Num2, view::ExplorerView::Gallery, 0),
            (egui::Key::Num4, view::ExplorerView::Compact, 0),
            (egui::Key::Num6, view::ExplorerView::Tiles, 0),
            (egui::Key::Num5, view::ExplorerView::List, 0),
        ] {
            digit(&mut h, key);
            assert_eq!(h.prefs.explorer.view, view, "{key:?}");
            assert_eq!(h.prefs.explorer.tile_size, side, "{key:?}");
            // the selected entry stays in sight, drawn in the view
            assert!(rows::tests::drawn(&h.ctx, Uuid::from_u128(8100)).is_some(), "{view:?}");
            if matches!(view, view::ExplorerView::Compact | view::ExplorerView::Tiles) {
                assert_eq!(h.st.flat.order, listed, "{view:?} keeps the list's order");
                assert_eq!(h.st.flat.tiles, listed.len());
            }
        }
        // a cell of the Compact view selects and opens as a row
        h.prefs.explorer.view = view::ExplorerView::Compact;
        h.frames(3);
        let note = h.row(8103);
        h.actions.clear();
        h.double_click(note.left_center() + egui::vec2(30.0, 0.0));
        assert!(
            h.actions
                .iter()
                .any(|a| matches!(a, InvAction::Preview(id, _) if *id == Uuid::from_u128(8103)))
        );
    }

    #[test]
    fn group_by_type_lists_named_groups_that_close_on_a_click() {
        let mut h = Harness::new(WIDE_SIZE);
        h.st.show_original(&h.inv, Uuid::from_u128(8100));
        h.frames(4);
        let all = h.st.flat.order.len();
        h.prefs.explorer.group_by = groups::GroupBy::Kind;
        h.frames(3);
        let names: Vec<String> = h.st.flat.groups.iter().map(|(name, _)| name.clone()).collect();
        assert_eq!(
            names[0],
            aurora_i18n::tr!("inventory-group-folders"),
            "the folders' group first: {names:?}"
        );
        assert!(names.len() > 3, "{names:?}");
        assert_eq!(
            h.st.flat.groups.iter().map(|(_, n)| n).sum::<usize>(),
            all,
            "every entry in one group"
        );
        assert_eq!(h.st.flat.order.len(), all);
        // a click on a header closes its group, another opens it (the
        // second group's, in sight)
        let (group, in_group) = h.st.flat.groups[1].clone();
        let header = |h: &Harness| {
            h.ctx
                .data(|d| d.get_temp::<Rect>(egui::Id::unique(("inventory_group", group.clone()))))
                .expect("the group's header")
        };
        let first = h.st.flat.order[h.st.flat.groups[0].1];
        h.click(header(&h).left_center() + egui::vec2(60.0, 0.0), Default::default());
        h.frames(2);
        assert_eq!(h.st.flat.order.len(), all - in_group, "closed");
        assert!(!h.st.flat.order.contains(&first), "its first entry is no longer listed");
        h.click(header(&h).left_center() + egui::vec2(60.0, 0.0), Default::default());
        h.frames(2);
        assert_eq!(h.st.flat.order.len(), all, "open again");
        assert!(h.actions.is_empty());
        // the tiles keep their own order: no groups there
        h.prefs.explorer.view = view::ExplorerView::Tiles;
        h.frames(3);
        assert!(h.st.flat.groups.is_empty());
    }

    #[test]
    fn a_typed_path_to_twin_folders_shows_their_parent_filtered_to_them() {
        let mut h = Harness::new(WIDE_SIZE);
        let (here, sub) = (Uuid::from_u128(8000), Uuid::from_u128(8001));
        let twin = Uuid::from_u128(8999);
        h.inv.created_folders(vec![aurora_net::inventory::InvFolder {
            id: twin,
            parent: here,
            name: folder_name(&h.inv, sub),
            ..Default::default()
        }]);
        h.frames(2);
        let text = breadcrumb::path_text(&h.inv, h.inv.root, sub);
        h.st.path_edit = Some(PathEdit::new(text));
        h.frames(2);
        h.run(vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: Some(egui::Key::Enter),
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        h.frames(3);
        assert_eq!(h.st.browse, here, "their parent, not the first of them");
        assert_eq!(h.st.folder_filter.as_deref(), Some(folder_name(&h.inv, sub).as_str()));
        assert!(h.st.flat.order.contains(&sub) && h.st.flat.order.contains(&twin), "both listed");
        assert!(h.st.path_edit.is_none());
    }

    #[test]
    fn a_folders_tile_asks_for_its_items_pictures_by_the_tiles_size() {
        let folder = Uuid::from_u128(8000);
        for (side, wanted) in [(96, 0), (128, 1), (192, 4)] {
            let mut h = Harness::new(WIDE_SIZE);
            crate::world::inventory::demo::seed_gallery(&mut h.inv);
            h.prefs.explorer.view = view::ExplorerView::Gallery;
            h.prefs.explorer.tile_size = side;
            h.st.demo_reveal(folder);
            h.frames(6);
            let previews = thumbnail::folder_preview(&h.inv, folder, 4);
            let asked = previews.iter().filter(|asset| h.st.wanted_images.contains(asset)).count();
            assert!(asked >= wanted, "{side} px: {asked} of {wanted}");
            if wanted == 0 {
                // small tiles: the folder's icon, nothing asked for it
                assert!(rows::tests::drawn(&h.ctx, folder).is_some());
                assert_eq!(asked, 0);
            }
        }
    }

    /// Aurora's window `width` wide in a headless context.
    struct Harness {
        ctx: egui::Context,
        inv: Inventory,
        st: InventoryUi,
        prefs: InventoryPreferences,
        facts: Facts,
        width: f32,
        frame: u64,
        actions: Vec<InvAction>,
        modifiers: egui::Modifiers,
    }

    impl Harness {
        fn new(width: f32) -> Self {
            let agent = Uuid::from_u128(2);
            Self {
                ctx: egui::Context::default(),
                inv: super::super::tests::view_inventory(false),
                st: InventoryUi::default(),
                prefs: InventoryPreferences::default(),
                facts: Facts {
                    agent,
                    ..Default::default()
                },
                width,
                frame: 0,
                actions: Vec::new(),
                modifiers: Default::default(),
            }
        }

        fn run(&mut self, events: Vec<egui::Event>) {
            self.frame += 1;
            // as `show` does: a copied folder waiting for its row is selected
            self.st.take_visible();
            let palette = crate::theme::Theme::default().palette();
            let (inv, st, prefs, facts, actions, width) = (
                &mut self.inv,
                &mut self.st,
                &mut self.prefs,
                &self.facts,
                &mut self.actions,
                self.width,
            );
            drop(headless_output(
                self.ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
                        time: Some(self.frame as f64 / 60.0),
                        events: std::iter::once(egui::Event::ModifiersChanged(self.modifiers))
                            .chain(events)
                            .collect(),
                        ..Default::default()
                    },
                    |ui| {
                        widgets::Floater::new(
                            "aurora_inventory_test",
                            "Inventory",
                            egui::pos2(20.0, 20.0),
                            egui::vec2(width, 720.0),
                        )
                        .silent()
                        .show(ui.ctx(), &palette, &mut true, |ui| {
                            contents(ui, &palette, &Icons::default(), inv, st, prefs, facts, &Default::default(), actions);
                        });
                    },
                ),
            ));
        }

        fn frames(&mut self, n: usize) {
            for _ in 0..n {
                self.run(vec![]);
            }
        }

        fn click(&mut self, pos: egui::Pos2, modifiers: egui::Modifiers) {
            self.modifiers = modifiers;
            self.run(vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                self.run(vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers,
                }]);
            }
            self.modifiers = Default::default();
            self.frames(2);
        }

        fn double_click(&mut self, pos: egui::Pos2) {
            // apart from an earlier click: three within 0.6 s are a triple click
            self.frames(40);
            self.run(vec![egui::Event::PointerMoved(pos)]);
            for _ in 0..2 {
                for pressed in [true, false] {
                    self.run(vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ]);
                }
            }
            self.frames(2);
        }

        fn row(&self, id: u128) -> Rect {
            rows::tests::drawn(&self.ctx, Uuid::from_u128(id)).unwrap_or_else(|| panic!("row {id} drawn at {} px", self.width))
        }
    }

    /// Press at `from` and move to `to` as a hand does: 4 then 5 points
    /// first, past the drag's threshold (3) and within egui's click distance
    /// (6), where a band once picked its row up, then the rest in steps.
    /// Reports what was carried before the release.
    fn press_and_move(h: &mut Harness, from: egui::Pos2, to: egui::Pos2) -> bool {
        let modifiers = h.modifiers;
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        };
        h.run(vec![egui::Event::PointerMoved(from)]);
        h.run(vec![button(from, true)]);
        let towards = (to - from).normalized();
        for start in [4.0, 5.0] {
            h.run(vec![egui::Event::PointerMoved(from + towards * start)]);
        }
        for step in 1..=6 {
            h.run(vec![egui::Event::PointerMoved(from.lerp(to, step as f32 / 6.0))]);
        }
        let carried = drag::carried_ids(&h.ctx).is_some();
        h.run(vec![button(to, false)]);
        h.frames(2);
        carried
    }

    /// The entries the drops of `h` moved, and where to, in order.
    fn moved(h: &Harness) -> Vec<(Uuid, Uuid)> {
        use aurora_net::inventory::operations::Operation;
        let mut moved: Vec<(Uuid, Uuid)> = h
            .actions
            .iter()
            .filter_map(|a| match a {
                InvAction::Drop(change) => Some(change),
                _ => None,
            })
            .flat_map(|change| change.operations.iter())
            .filter_map(|op| match op {
                Operation::Patch { id, body, .. } => Some((*id, body["parent_id"].as_uuid())),
                _ => None,
            })
            .collect();
        moved.sort();
        moved
    }

    fn dropped(h: &Harness) -> bool {
        h.actions.iter().any(|a| matches!(a, InvAction::Drop(_) | InvAction::Edit(_)))
    }

    /// The wide explorer's list in the right-click tests folder.
    fn explorer() -> Harness {
        let mut h = Harness::new(WIDE_SIZE);
        h.st.show_original(&h.inv, Uuid::from_u128(8100));
        h.frames(4);
        h
    }

    /// Where a row is blank: past its name, before its columns.
    fn blank(row: Rect) -> egui::Pos2 {
        egui::pos2(row.left() + row.width() * 0.45, row.center().y)
    }

    #[test]
    fn ctrl_alt_f_filters_the_folder_shown_until_esc() {
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        };
        let mut h = Harness::new(WIDE_SIZE);
        h.st.show_original(&h.inv, Uuid::from_u128(8100));
        h.frames(4);
        let all = h.st.flat.order.len();
        assert!(all > 3, "the right-click tests' folder");
        let row = h.row(8100);
        h.click(egui::pos2(row.left() + 40.0, row.center().y), Default::default());
        // as a keyboard sends them: Ctrl (Cmd on a Mac) is also "command"
        let filter = if cfg!(target_os = "macos") {
            let cmd_option = egui::Modifiers {
                alt: true,
                mac_cmd: true,
                command: true,
                ..Default::default()
            };
            key(egui::Key::F, cmd_option)
        } else {
            key(
                egui::Key::F,
                egui::Modifiers::CTRL | egui::Modifiers::COMMAND | egui::Modifiers::ALT,
            )
        };
        h.run(vec![filter]);
        h.frames(3);
        assert_eq!(h.st.folder_filter.as_deref(), Some(""), "the bar opens empty");
        assert!(
            h.ctx
                .data(|d| d.get_temp::<Rect>(egui::Id::unique("inventory_folder_filter")))
                .is_some()
        );
        // everything selected, as Ctrl+A
        h.st.selection = h.st.flat.order.iter().copied().collect();
        // "demo OBJ" in English: the demo object's first word and the start
        // of its last, any case, as this PC's catalogue names it (the demo
        // names go through `tr!`: "Objet de démonstration" in French)
        let object = aurora_i18n::tr!("common-demo-object").to_lowercase();
        let typed = match object.split_whitespace().collect::<Vec<_>>().as_slice() {
            [first, .., last] => format!("{first} {}", last.chars().take(3).collect::<String>().to_uppercase()),
            _ => object.clone(),
        };
        let words: Vec<String> = typed.to_lowercase().split_whitespace().map(str::to_owned).collect();
        h.run(vec![egui::Event::Text(typed.clone())]);
        h.frames(3);
        assert_eq!(h.st.folder_filter.as_deref(), Some(typed.as_str()), "the field has the keyboard");
        assert!(
            !h.st.selection.is_empty() && h.st.selection.iter().all(|id| h.st.flat.order.contains(id)),
            "what the filter hides leaves the selection"
        );
        let names: Vec<String> =
            h.st.flat
                .order
                .iter()
                .map(|id| {
                    h.inv
                        .items
                        .get(id)
                        .map_or_else(|| folder_name(&h.inv, *id), |it| it.name.clone())
                        .to_lowercase()
                })
                .collect();
        assert!(!names.is_empty() && names.len() < all, "{names:?}");
        assert!(
            names.iter().all(|n| words.iter().all(|w| n.contains(w.as_str()))),
            "every word, any case: {names:?}"
        );
        // a folder with nothing that matches says so; the filter stays open
        h.run(vec![egui::Event::Text("zzz".into())]);
        h.frames(3);
        assert!(h.st.flat.order.is_empty() && h.st.flat.filtered_out == all);
        // another folder: the bar stays open, its text goes
        let here = h.st.browse;
        h.st.browse = h.inv.root;
        h.frames(2);
        assert_eq!(h.st.folder_filter.as_deref(), Some(""), "emptied in another folder");
        h.st.browse = here;
        h.frames(2);
        assert_eq!(h.st.flat.order.len(), all);
        h.run(vec![key(egui::Key::Escape, egui::Modifiers::NONE)]);
        h.frames(3);
        assert_eq!(h.st.folder_filter, None, "Esc closes the bar");
        assert_eq!(h.st.flat.order.len(), all, "and lists everything again");
        assert!(h.actions.is_empty());
    }

    #[test]
    fn f2_renames_and_alt_enter_opens_the_properties_after_a_click() {
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        };
        let mut h = Harness::new(WIDE_SIZE);
        h.st.show_original(&h.inv, Uuid::from_u128(8100));
        h.frames(4);
        let row = h.row(8100);
        h.click(egui::pos2(row.left() + 40.0, row.center().y), Default::default());
        assert_eq!(h.st.selected, Some(Uuid::from_u128(8100)));
        h.run(vec![key(egui::Key::Enter, egui::Modifiers::ALT)]);
        h.frames(2);
        // in a window of its own; a second Alt+Enter on another row opens
        // another, the first kept
        let open = |h: &Harness| {
            h.st.windows
                .iter()
                .filter_map(|w| match w.state.dialog {
                    Some(EditDialog::Properties(id)) => Some(id),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(open(&h), vec![Uuid::from_u128(8100)], "selection {:?}", h.st.selection.len());
        assert!(h.st.dialog.is_none(), "the list stays free");
        let other = h.row(8102);
        // the first press let go, as a hand does (else egui reads a repeat)
        h.run(vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: Some(egui::Key::Enter),
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::ALT,
        }]);
        h.click(egui::pos2(other.left() + 40.0, other.center().y), Default::default());
        h.run(vec![key(egui::Key::Enter, egui::Modifiers::ALT)]);
        h.frames(2);
        assert_eq!(open(&h), vec![Uuid::from_u128(8100), Uuid::from_u128(8102)]);
        h.click(egui::pos2(row.left() + 40.0, row.center().y), Default::default());
        h.run(vec![key(egui::Key::F2, egui::Modifiers::NONE)]);
        h.frames(2);
        assert_eq!(h.st.rename.as_ref().map(|r| r.id), Some(Uuid::from_u128(8100)), "F2 renames");
    }

    #[test]
    fn a_pin_takes_left_and_right_clicks_and_drags_to_reorder() {
        let mut h = Harness::new(WIDE_SIZE);
        let (a, b) = (Uuid::from_u128(8000), Uuid::from_u128(8001));
        h.prefs.pinned = vec![a, b];
        h.frames(4);
        let pin = |h: &Harness, id: Uuid| {
            h.ctx
                .data(|d| d.get_temp::<Rect>(egui::Id::unique(("aurora_pin", id))))
                .expect("pin drawn")
        };
        // a left click shows it
        h.click(pin(&h, b).center(), Default::default());
        assert_eq!(h.st.browse, b);
        // a right click opens its menu, not a drag
        let at = pin(&h, a).center();
        h.run(vec![egui::Event::PointerMoved(at)]);
        for pressed in [true, false] {
            h.run(vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: Default::default(),
            }]);
        }
        h.frames(2);
        assert!(egui::Popup::is_any_open(&h.ctx), "the pin's menu");
        assert!(drag::carried_ids(&h.ctx).is_none());
        h.run(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        h.frames(2);
        // dragged onto the other pin, it takes its place
        let (from, to) = (pin(&h, b).center(), pin(&h, a).center());
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        h.run(vec![egui::Event::PointerMoved(from)]);
        h.run(vec![button(from, true)]);
        for step in 1..=6 {
            h.run(vec![egui::Event::PointerMoved(from.lerp(to, step as f32 / 6.0))]);
        }
        h.run(vec![button(to, false)]);
        h.frames(2);
        assert_eq!(h.prefs.pinned, vec![b, a]);
    }

    /// Issue #7027: the pins' reordering took any cargo let go on a pin, so
    /// an item or a folder dropped there moved nowhere.
    #[test]
    fn an_item_a_folder_or_a_selection_dropped_on_a_pin_goes_into_it() {
        let (object, note, subfolder) = (Uuid::from_u128(8100), Uuid::from_u128(8103), Uuid::from_u128(8001));
        // a folder that holds none of the rows shown
        let pin = Uuid::from_u128(7027);
        let explorer = || {
            let mut h = explorer();
            let root = h.inv.root;
            h.inv.folders.insert(
                pin,
                crate::world::inventory::Folder {
                    info: aurora_net::inventory::InvFolder {
                        id: pin,
                        parent: root,
                        name: "pinned".into(),
                        type_default: -1,
                        ..Default::default()
                    },
                    children: vec![],
                    items: vec![],
                    state: crate::world::inventory::FetchState::Fetched,
                    library: false,
                },
            );
            h.inv.generation += 1;
            h.prefs.pinned = vec![Uuid::from_u128(8000), pin];
            h.frames(4);
            h
        };
        let place = |h: &Harness| {
            h.ctx
                .data(|d| d.get_temp::<Rect>(egui::Id::unique(("aurora_pin", pin))))
                .expect("pin drawn")
                .center()
        };
        let name = |row: Rect| egui::pos2(row.left() + 40.0, row.center().y);

        for id in [note, subfolder] {
            let mut h = explorer();
            let (from, to) = (name(h.row(id.as_u128())), place(&h));
            assert!(press_and_move(&mut h, from, to), "the row is carried");
            assert_eq!(moved(&h), vec![(id, pin)]);
            assert_eq!(h.prefs.pinned, vec![Uuid::from_u128(8000), pin], "the pins stay in their order");
        }

        let mut h = explorer();
        h.click(name(h.row(8103)), Default::default());
        h.click(name(h.row(8100)), egui::Modifiers::CTRL | egui::Modifiers::COMMAND);
        let (from, to) = (name(h.row(8103)), place(&h));
        assert!(press_and_move(&mut h, from, to), "the selection is carried");
        assert_eq!(moved(&h), vec![(object, pin), (note, pin)]);
    }

    #[test]
    fn letters_typed_after_a_click_find_a_row() {
        let mut h = Harness::new(WIDE_SIZE);
        h.st.show_original(&h.inv, Uuid::from_u128(8100));
        h.frames(4);
        let row = h.row(8100);
        h.click(egui::pos2(row.left() + 40.0, row.center().y), Default::default());
        let before = h.st.selected;
        let name = |h: &Harness| h.st.selected.map(|id| rules::name(&h.inv, id).to_lowercase()).unwrap_or_default();
        // the letter "Instructions" starts with
        let instructions = aurora_i18n::tr!("world-inventory-demo-instructions").to_lowercase();
        let letter = instructions.chars().next().expect("a name");
        assert!(!name(&h).starts_with(letter), "another name than {}", name(&h));
        h.run(vec![egui::Event::Text(letter.into())]);
        h.frames(2);
        assert!(name(&h).starts_with(letter), "typed {letter}: {} (before {:?})", name(&h), before);
    }

    #[test]
    fn esc_during_a_drag_drops_nothing() {
        let mut h = Harness::new(WIDE_SIZE);
        h.st.show_original(&h.inv, Uuid::from_u128(8100));
        h.frames(4);
        let row = h.row(8100);
        let folder = h.row(8001);
        let name = egui::pos2(row.left() + 40.0, row.center().y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        h.run(vec![egui::Event::PointerMoved(name)]);
        h.run(vec![button(name, true)]);
        for step in 1..=4 {
            h.run(vec![egui::Event::PointerMoved(name + egui::vec2(0.0, 6.0 * step as f32))]);
        }
        assert!(drag::carried_ids(&h.ctx).is_some(), "the drag started");
        h.run(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        let over = folder.center();
        for _ in 0..3 {
            h.run(vec![egui::Event::PointerMoved(over)]);
        }
        assert!(drag::carried_ids(&h.ctx).is_none(), "Esc ended the drag");
        h.actions.clear();
        h.run(vec![button(over, false)]);
        h.frames(2);
        assert!(
            !h.actions.iter().any(|a| matches!(a, InvAction::Drop(_) | InvAction::Edit(_))),
            "nothing dropped"
        );
    }

    #[test]
    fn a_row_drags_by_its_name_and_its_other_columns_draw_the_band() {
        let mut h = Harness::new(WIDE_SIZE);
        h.st.show_original(&h.inv, Uuid::from_u128(8100));
        h.frames(4);
        // unselected (Show original selects it): a selected row drags from
        // anywhere on it
        h.st.selection.clear();
        h.st.selected = None;
        h.frames(2);
        let row = h.row(8100);
        // from the date column, down over the next rows: a band, no cargo
        let from = egui::pos2(row.right() - 12.0, row.center().y);
        let to = egui::pos2(from.x, row.bottom() + 70.0);
        assert!(!press_and_move(&mut h, from, to), "the other columns do not carry the item");
        assert!(
            h.st.selection.len() >= 3,
            "the band selects the rows it crossed: {:?}",
            h.st.selection.len()
        );
        // a click there still selects the row alone
        h.click(from, Default::default());
        assert_eq!(h.st.selection, HashSet::from([Uuid::from_u128(8100)]));
        // from its name: the item is carried, nothing banded
        let name = egui::pos2(row.left() + 40.0, row.center().y);
        assert!(
            press_and_move(&mut h, name, egui::pos2(name.x + 10.0, row.bottom() + 70.0)),
            "the name carries the item"
        );
    }

    /// The reported bug: a band started beside an unselected row's name and
    /// let go over a folder moved that row into the folder. It only selects.
    #[test]
    fn a_band_from_the_blank_part_of_an_unselected_row_moves_nothing() {
        let mut h = explorer();
        let (note, subfolder) = (Uuid::from_u128(8103), Uuid::from_u128(8001));
        let from = blank(h.row(8103));
        let to = egui::pos2(from.x + 20.0, h.row(8001).center().y);
        assert!(!press_and_move(&mut h, from, to), "nothing carried");
        assert!(!dropped(&h), "nothing dropped");
        assert_eq!(h.inv.items[&note].parent, Uuid::from_u128(8000));
        assert!(
            h.st.selection.contains(&note) && h.st.selection.contains(&subfolder),
            "the band selects the rows it crossed: {:?}",
            h.st.selection
        );
    }

    /// Dolphin's Details view: a drag from the blank part of a selected row
    /// carries the selection, never a band; several rows selected, all of
    /// them.
    #[test]
    fn a_drag_from_the_blank_part_of_a_selected_row_moves_the_selection() {
        let (object, note, subfolder) = (Uuid::from_u128(8100), Uuid::from_u128(8103), Uuid::from_u128(8001));
        let mut h = explorer();
        let from = blank(h.row(8103));
        h.click(from, Default::default());
        assert_eq!(h.st.selection, HashSet::from([note]));
        let to = egui::pos2(from.x + 20.0, h.row(8001).center().y);
        assert!(press_and_move(&mut h, from, to), "the selected row is carried");
        assert!(!h.st.marquee.drawing());
        assert_eq!(moved(&h), vec![(note, subfolder)]);

        let mut h = explorer();
        h.click(blank(h.row(8103)), Default::default());
        let other = blank(h.row(8100));
        h.click(other, egui::Modifiers::CTRL | egui::Modifiers::COMMAND);
        assert_eq!(h.st.selection, HashSet::from([object, note]));
        let from = blank(h.row(8103));
        assert!(press_and_move(&mut h, from, to), "the selection is carried");
        assert_eq!(moved(&h), vec![(object, subfolder), (note, subfolder)]);
    }

    /// A band from the list's empty space, let go over a folder, moves
    /// nothing either.
    #[test]
    fn a_band_from_the_empty_space_moves_nothing() {
        let mut h = explorer();
        let last = (8000..8300u128)
            .filter_map(|n| rows::tests::drawn(&h.ctx, Uuid::from_u128(n)))
            .max_by(|a, b| a.bottom().total_cmp(&b.bottom()))
            .expect("rows");
        let from = egui::pos2(last.left() + 200.0, last.bottom() + 14.0);
        let to = egui::pos2(from.x, h.row(8001).center().y);
        assert!(!press_and_move(&mut h, from, to), "the empty space carries nothing");
        assert!(!dropped(&h));
        assert!(h.st.selection.contains(&Uuid::from_u128(8001)), "banded: {:?}", h.st.selection);
    }

    /// A band whose list stops being drawn before its release (another
    /// view) is over: the rows drag again once the list is back.
    #[test]
    fn a_band_cut_short_by_another_view_leaves_the_rows_draggable() {
        let mut h = explorer();
        h.st.selection.clear();
        h.st.selected = None;
        h.frames(2);
        let from = blank(h.row(8103));
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        h.run(vec![egui::Event::PointerMoved(from)]);
        h.run(vec![button(from, true)]);
        for step in 1..=4 {
            h.run(vec![egui::Event::PointerMoved(from - egui::vec2(0.0, 12.0 * step as f32))]);
        }
        assert!(h.st.marquee.drawing(), "a band is out");
        // the Combination view draws no band: the release is not seen there
        h.prefs.explorer.view = view::ExplorerView::Combination;
        h.frames(2);
        h.run(vec![button(from - egui::vec2(0.0, 48.0), false)]);
        h.prefs.explorer.view = view::ExplorerView::List;
        h.frames(3);
        assert!(!h.st.marquee.drawing(), "the band is over");
        let row = h.row(8103);
        let name = egui::pos2(row.left() + 40.0, row.center().y);
        let to = egui::pos2(name.x, h.row(8001).center().y);
        assert!(press_and_move(&mut h, name, to), "the name carries the row again");
    }

    /// An item's row takes a drop for the folder it is listed in (Firestorm's
    /// LLFolderViewItem::handleDragAndDrop): in the explorer that is the
    /// folder the row came from, so nothing moves.
    #[test]
    fn a_drop_on_an_item_row_of_the_same_folder_moves_nothing() {
        let mut h = explorer();
        let (from_row, to_row) = (h.row(8103), h.row(8100));
        let from = egui::pos2(from_row.left() + 40.0, from_row.center().y);
        let to = egui::pos2(from.x, to_row.center().y);
        assert!(press_and_move(&mut h, from, to), "the name carries the row");
        assert!(moved(&h).is_empty(), "{:?}", moved(&h));
    }

    #[test]
    fn results_rows_drag_by_their_name_and_their_other_columns_draw_the_band() {
        // Recent, Worn, Favorites and a search list results, not a folder
        let mut h = Harness::new(WIDE_SIZE);
        h.frames(3);
        // the word the demo items' names share in this PC's catalogue
        // ("Demo", "démonstration"; "デモ", their common start, in Japanese):
        // the names go through `tr!`
        let object = aurora_i18n::tr!("common-demo-object");
        let script = aurora_i18n::tr!("common-demo-script").to_lowercase();
        h.st.search = object
            .split_whitespace()
            .find(|w| w.chars().count() > 2 && script.contains(&w.to_lowercase()))
            .map(str::to_owned)
            .unwrap_or_else(|| {
                object
                    .chars()
                    .zip(script.chars())
                    .take_while(|(a, b)| a.to_lowercase().eq(b.to_lowercase()))
                    .map(|(a, _)| a)
                    .collect()
            });
        assert!(!h.st.search.is_empty());
        h.frames(6);
        let drawn: Vec<Rect> = (8000..8300u128)
            .filter_map(|n| rows::tests::drawn(&h.ctx, Uuid::from_u128(n)))
            .collect();
        let first = drawn.iter().min_by(|a, b| a.top().total_cmp(&b.top())).copied().expect("rows");
        let from = egui::pos2(first.right() - 12.0, first.center().y);
        let to = egui::pos2(from.x, first.bottom() + 70.0);
        assert!(!press_and_move(&mut h, from, to), "the other columns do not carry the row");
        assert!(h.st.selection.len() >= 3, "banded: {}", h.st.selection.len());
    }

    #[test]
    fn folder_buttons_fold_each_view_and_search_has_its_own_row() {
        for width in [DEFAULT_SIZE.x, 800.0, WIDE_SIZE] {
            for scoped in [false, true] {
                let mut h = Harness::new(width);
                let folder = Uuid::from_u128(8000);
                let child = Uuid::from_u128(8001);
                if scoped {
                    h.st.scope = folder;
                }
                h.frames(5);
                let tool = |h: &Harness, icon| {
                    h.ctx
                        .data(|data| data.get_temp::<Rect>(egui::Id::unique(("inventory_tool_button", icon))))
                        .expect("toolbar button drawn")
                };
                let collapse = tool(&h, "chevrons-up");
                let expand = tool(&h, "chevrons-down");
                let search = h
                    .ctx
                    .data(|data| data.get_temp::<Rect>(egui::Id::unique("inventory_search_row")))
                    .unwrap();
                assert!(expand.right() <= search.right() + 0.5, "{width}: tools fit inside the window");
                assert!(search.top() >= expand.bottom(), "{width}: search is below the tools");
                assert!(
                    search.contains_rect(tool(&h, "filters-filled")),
                    "advanced search stays beside its field"
                );
                h.click(expand.center(), Default::default());
                if width == DEFAULT_SIZE.x {
                    assert!(h.st.plain.is_open(child), "expand reaches nested folders");
                } else {
                    assert!(h.st.side.rows.iter().any(|row| row.id == child), "expand reaches the sidebar");
                }
                h.click(collapse.center(), Default::default());
                if width == DEFAULT_SIZE.x {
                    assert!(!h.st.plain.is_open(child), "collapse closes nested folders too");
                } else if !scoped {
                    assert!(
                        !h.st.side.rows.iter().any(|row| row.id == child),
                        "the parent is collapsed in the sidebar"
                    );
                }
                assert_eq!(h.st.browse, if scoped { folder } else { h.inv.root }, "folding never navigates");
                assert!(h.actions.is_empty(), "folding does not mutate inventory");

                h.st.filters.types = 1 << 6;
                h.frames(3);
                let filters = h.st.filters.clone();
                h.click(tool(&h, "chevrons-up").center(), Default::default());
                if !scoped {
                    assert!(!h.st.result_tree.is_open(folder, 0), "filtered results consume the command");
                }
                h.click(tool(&h, "chevrons-down").center(), Default::default());
                assert!(h.st.result_tree.is_open(folder, 0));
                assert_eq!(h.st.filters, filters, "the filter is retained");

                h.click(tool(&h, "filters-filled").center(), Default::default());
                assert!(h.st.advanced, "the relocated advanced-search button still works");
                h.click(tool(&h, "filters-filled").center(), Default::default());
                assert!(!h.st.advanced);
            }
        }
    }

    #[test]
    fn every_width_draws_every_selection_filter_tab_and_choice_of_rights() {
        for width in [DEFAULT_SIZE.x, 800.0, WIDE_SIZE] {
            let mut h = Harness::new(width);
            h.frames(3);
            let layout = h.st.aurora.map(|frame| frame.layout);
            assert_eq!(layout, Some(Layout::for_width(width - 20.0)), "{width} px");
            let (object, other, folder) = (Uuid::from_u128(8100), Uuid::from_u128(8101), Uuid::from_u128(8000));
            for selection in [vec![], vec![object], vec![folder], vec![object, other]] {
                h.st.selection = selection.iter().copied().collect();
                h.st.selected = selection.first().copied();
                for rights in [Rights::Hidden, Rights::Mine, Rights::Next, Rights::Both] {
                    h.prefs.rights = rights;
                    h.frames(2);
                }
            }
            for tab in [2, 3, 4, RECEIVED_TAB, 0] {
                h.st.tab = tab;
                h.frames(2);
            }
            h.st.filters.types = 1 << 6;
            h.st.filters.permissions = rules::MODIFY;
            h.frames(2);
            h.st.filters = view::Filters::default();
            h.st.search = "demo".into();
            h.frames(2);
            h.st.search.clear();
            h.prefs.show_details = false;
            h.frames(2);
        }
    }

    /// The tabs share the pane's scroll area, not their place in it.
    #[test]
    fn each_tab_s_list_comes_back_to_its_own_place() {
        let mut h = Harness::new(WIDE_SIZE);
        let (folder, small) = (Uuid::from_u128(8000), Uuid::from_u128(8001));
        let like = h.inv.items[&Uuid::from_u128(8101)].clone();
        for n in 0..200u128 {
            let mut item = like.clone();
            item.id = Uuid::from_u128(0x5c_0000 + n);
            item.name = format!("Scrolled {n:03}");
            item.parent = folder;
            h.inv.folders.get_mut(&folder).expect("the folder").items.push(item.id);
            h.inv.items.insert(item.id, item);
        }
        h.inv.generation += 1;
        let offset = |h: &Harness| h.st.list_shown.expect("the list").offset;
        for view in [view::ExplorerView::List, view::ExplorerView::Gallery] {
            h.prefs.explorer.view = view;
            for search in ["", "Scrolled"] {
                h.st = InventoryUi::default();
                h.frames(2);
                h.st.browse = folder;
                h.st.search = search.into();
                h.frames(4);
                h.st.tab_place = Some(700.0);
                h.frames(3);
                assert_eq!(offset(&h), 700.0, "{view:?} {search:?}");

                // the same folder, so as long a list: at its top
                assert!(tabs::open(&mut h.st, &h.prefs, folder, true));
                h.frames(3);
                assert_eq!(offset(&h), 0.0, "{view:?} {search:?}: a new tab");
                // and one too short to be scrolled there
                assert!(tabs::open(&mut h.st, &h.prefs, small, true));
                h.frames(3);

                tabs::switch(&mut h.st, &h.prefs, 0);
                h.frames(3);
                assert_eq!(offset(&h), 700.0, "{view:?} {search:?}: back");
                // gone through before anything is drawn
                tabs::switch(&mut h.st, &h.prefs, 1);
                tabs::switch(&mut h.st, &h.prefs, 0);
                h.frames(3);
                assert_eq!(offset(&h), 700.0, "{view:?} {search:?}: passed by");
            }
        }
    }

    #[test]
    fn a_folder_window_stays_under_its_folder_at_every_width() {
        let folder = Uuid::from_u128(8000);
        for width in [DEFAULT_SIZE.x, 800.0, WIDE_SIZE] {
            let mut h = Harness::new(width);
            h.st.scope = folder;
            h.frames(4);
            assert_eq!(h.st.browse, folder, "{width} px: the explorer starts at the folder");
            // neither the root nor a folder outside it can be shown
            h.st.browse = h.inv.root;
            h.frames(2);
            assert_eq!(h.st.browse, folder, "{width} px");
            h.st.tab = RECEIVED_TAB;
            h.frames(2);
            assert_eq!(h.st.tab, 0, "{width} px: a folder window has no tabs");
            assert!(
                h.st.side.rows.iter().all(|row| rules::under(&h.inv, row.id, folder)),
                "{width} px: the column lists the folder's subfolders only"
            );
            let area = |h: &Harness| {
                h.ctx
                    .memory(|m| m.area_rect(egui::Id::unique("aurora_inventory_test")))
                    .expect("window")
            };
            let before = area(&h).height();
            h.frames(30);
            assert!(area(&h).height() <= before + 0.5, "{width} px: the window does not grow");
            // its rows are the folder's: one is clicked
            h.frames(40);
            let row = h.row(8101);
            h.click(row.center(), Default::default());
            assert_eq!(h.st.selected, Some(Uuid::from_u128(8101)), "{width} px");
            if width >= 800.0 {
                let sub = h.row(8001).left_center() + egui::vec2(60.0, 0.0);
                h.double_click(sub);
                assert_eq!(h.st.browse, Uuid::from_u128(8001), "{width} px: going into a subfolder");
            }
        }
    }

    #[test]
    fn no_tab_makes_the_window_grow() {
        for width in [DEFAULT_SIZE.x, 800.0, WIDE_SIZE] {
            for (tab, received) in [
                (0, false),
                (2, false),
                (3, false),
                (4, false),
                (RECEIVED_TAB, false),
                (RECEIVED_TAB, true),
            ] {
                let mut h = Harness::new(width);
                if received {
                    crate::world::inventory::demo::seed_received(&mut h.inv, Uuid::from_u128(2));
                }
                h.st.tab = tab;
                h.frames(4);
                let area = |h: &Harness| {
                    h.ctx
                        .memory(|m| m.area_rect(egui::Id::unique("aurora_inventory_test")))
                        .expect("window")
                };
                let before = area(&h).height();
                h.frames(30);
                let after = area(&h).height();
                assert!(
                    after <= before + 0.5,
                    "{width} px, tab {tab}, received {received}: {before} → {after}"
                );
            }
        }
    }

    #[test]
    fn hover_add_preserves_worn_items_regardless_of_double_click_preferences() {
        use crate::world::appearance::Action as Wear;

        for width in [DEFAULT_SIZE.x, 800.0, WIDE_SIZE] {
            for add_on_double_click in [false, true] {
                for (kind, linked, library) in [
                    (6, false, false),
                    (5, false, false),
                    (6, true, false),
                    (6, false, true),
                    (5, true, true),
                ] {
                    let mut h = Harness::new(width);
                    h.prefs.double_click_add_objects = add_on_double_click;
                    h.prefs.double_click_add_clothes = add_on_double_click;
                    let row = Uuid::from_u128(8100);
                    let mut item = h.inv.items[&row].clone();
                    item.asset_type = kind;
                    item.flags = 4;
                    if library {
                        h.inv.folders.get_mut(&item.parent).unwrap().library = true;
                    }
                    let original = if linked {
                        item.id = Uuid::from_u128(8999);
                        let original = item.id;
                        h.inv.items.insert(original, item);
                        let link = h.inv.items.get_mut(&row).unwrap();
                        link.asset_type = 24;
                        link.asset_id = original;
                        original
                    } else {
                        h.inv.items.insert(row, item);
                        row
                    };
                    h.st.show_original(&h.inv, row);
                    h.frames(4);
                    h.run(vec![egui::Event::PointerMoved(h.row(8100).center())]);
                    h.frames(2);
                    let button = h
                        .ctx
                        .data(|data| data.get_temp::<Rect>(egui::Id::unique(("inventory_quick", row, 0_usize))))
                        .expect("hover action drawn");
                    h.actions.clear();
                    h.click(button.center(), Default::default());
                    if library {
                        assert!(matches!(&h.actions[..], [InvAction::WearCopy { item, replace: false }] if *item == original));
                    } else {
                        assert!(
                            matches!(&h.actions[..], [InvAction::Appearance(Wear::WearItem { item, replace: false, point: 0 })] if *item == original)
                        );
                    }
                    h.facts.appearance_busy = true;
                    h.actions.clear();
                    // Exercise a separate single click, not the row's double-click gesture.
                    h.frames(40);
                    h.click(button.center(), Default::default());
                    assert!(h.actions.is_empty(), "hover actions wait for the current appearance operation");
                }
            }
        }
    }

    fn press(h: &mut Harness, key: egui::Key) {
        h.run(vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        h.frames(2);
    }

    /// The explorer on the right-click tests' folder, with the demo's
    /// pictures, in `view`; its list's order first.
    fn tiled(width: f32, view: view::ExplorerView) -> (Harness, Vec<Uuid>) {
        let mut h = Harness::new(width);
        crate::world::inventory::demo::seed_gallery(&mut h.inv);
        h.frames(2);
        h.st.show_original(&h.inv, Uuid::from_u128(8100));
        h.frames(4);
        let listed = h.st.flat.order.clone();
        h.prefs.explorer.view = view;
        // small tiles: the whole folder in sight at both widths
        h.prefs.explorer.tile_size = 64;
        h.st.selection.clear();
        h.st.selected = None;
        h.frames(4);
        (h, listed)
    }

    /// A tile's name, below its picture (and its wear buttons).
    fn name_of(rect: Rect) -> egui::Pos2 {
        egui::pos2(rect.center().x, rect.bottom() - 8.0)
    }

    #[test]
    fn the_gallery_tiles_folders_then_items_pictures_first() {
        for width in [800.0, WIDE_SIZE] {
            let (mut h, listed) = tiled(width, view::ExplorerView::Gallery);
            assert_eq!(h.st.browse, Uuid::from_u128(8000));
            let pictured = |id: &Uuid| thumbnail::tile_picture(&h.inv, *id).is_some();
            // LLInventoryGallery::compareGalleryItem: the folders, then the
            // items, the pictured ones first, in the list's order otherwise
            let mut expected = listed.clone();
            expected.sort_by_key(|id| (h.inv.items.contains_key(id), !pictured(id)));
            assert_eq!(h.st.flat.order, expected, "{width} px");
            assert_eq!(h.st.flat.tiles, listed.len(), "every entry is a tile");
            assert_eq!(h.st.flat.order[0], Uuid::from_u128(8001), "the pictured folder leads");
            // a tile is a row: a click selects it, Ctrl adds one
            h.click(name_of(h.row(8101)), Default::default());
            assert_eq!(h.st.selected, Some(Uuid::from_u128(8101)), "{width} px");
            h.click(name_of(h.row(8102)), egui::Modifiers::COMMAND);
            assert_eq!(h.st.selection.len(), 2, "{width} px");
            // a double-click opens a notecard, and goes into a folder
            h.actions.clear();
            h.double_click(name_of(h.row(8103)));
            assert!(
                h.actions
                    .iter()
                    .any(|a| matches!(a, InvAction::Preview(id, _) if *id == Uuid::from_u128(8103))),
                "{width} px"
            );
            h.double_click(name_of(h.row(8001)));
            assert_eq!(h.st.browse, Uuid::from_u128(8001), "{width} px");
        }
    }

    #[test]
    fn the_arrows_move_across_the_tiles_and_down_a_row() {
        let (mut h, _) = tiled(WIDE_SIZE, view::ExplorerView::Gallery);
        let order = h.st.flat.order.clone();
        let first = h.row(order[0].as_u128());
        let second = h.row(order[1].as_u128());
        // the tiles' row: as many as the width holds
        let columns = order
            .iter()
            .take_while(|id| (h.row(id.as_u128()).top() - first.top()).abs() < 0.5)
            .count();
        assert!(columns >= 2 && second.left() > first.right(), "tiles side by side");
        h.click(name_of(first), Default::default());
        press(&mut h, egui::Key::ArrowRight);
        assert_eq!(h.st.selected, Some(order[1]));
        press(&mut h, egui::Key::ArrowDown);
        assert_eq!(h.st.selected, Some(order[1 + columns]), "down one row");
        press(&mut h, egui::Key::ArrowLeft);
        press(&mut h, egui::Key::ArrowUp);
        assert_eq!(h.st.selected, Some(order[0]));
        assert_eq!(h.st.selection.len(), 1);
    }

    #[test]
    fn the_combination_view_tiles_the_pictured_entries_above_the_list() {
        for width in [800.0, WIDE_SIZE] {
            let (mut h, listed) = tiled(width, view::ExplorerView::Combination);
            let pictured: Vec<Uuid> = listed
                .iter()
                .copied()
                .filter(|id| thumbnail::tile_picture(&h.inv, *id).is_some())
                .collect();
            let others: Vec<Uuid> = listed.iter().copied().filter(|id| !pictured.contains(id)).collect();
            assert_eq!(pictured.len(), 7, "five items, a link to one and a folder have pictures");
            assert_eq!(h.st.flat.tiles, pictured.len());
            assert_eq!(h.st.flat.order, [pictured.clone(), others.clone()].concat(), "{width} px");
            // the tiles above, the list's rows (as tall as rows) below
            let tile = h.row(pictured[0].as_u128());
            let row = h.row(others[0].as_u128());
            assert!(tile.height() > rows::HEIGHT * 2.0 && row.height() < rows::HEIGHT + 1.0);
            assert!(row.top() > tile.bottom(), "{width} px");
            // down from the last tiles' row goes on into the list
            h.click(name_of(h.row(pictured[pictured.len() - 1].as_u128())), Default::default());
            press(&mut h, egui::Key::ArrowDown);
            assert_eq!(h.st.selected, Some(others[0]), "{width} px");
            press(&mut h, egui::Key::ArrowDown);
            assert_eq!(h.st.selected, Some(others[1]), "the list steps its rows");
            // the bar between them sets the tiles' height, a double-click resets it
            let hit = h
                .ctx
                .data(|data| data.get_temp::<Rect>(egui::Id::unique("inventory_gallery_split")))
                .expect("split drawn");
            let start = hit.center();
            h.run(vec![egui::Event::PointerMoved(start)]);
            h.run(vec![egui::Event::PointerButton {
                pos: start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            }]);
            h.run(vec![egui::Event::PointerMoved(start + egui::vec2(0.0, 40.0))]);
            h.run(vec![egui::Event::PointerButton {
                pos: start + egui::vec2(0.0, 40.0),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }]);
            h.frames(2);
            assert!(h.prefs.explorer.gallery_height > 0, "{width} px");
            let hit = h
                .ctx
                .data(|data| data.get_temp::<Rect>(egui::Id::unique("inventory_gallery_split")))
                .expect("split drawn");
            h.double_click(hit.center());
            assert_eq!(h.prefs.explorer.gallery_height, 0);
        }
    }

    #[test]
    fn a_folder_with_no_picture_leaves_the_combination_view_to_its_list() {
        let mut h = Harness::new(WIDE_SIZE);
        h.frames(2);
        h.st.show_original(&h.inv, Uuid::from_u128(8100));
        h.prefs.explorer.view = view::ExplorerView::Combination;
        h.frames(4);
        assert_eq!(h.st.flat.tiles, 0);
        assert!(
            h.ctx
                .data(|data| data.get_temp::<Rect>(egui::Id::unique("inventory_gallery_split")))
                .is_none(),
            "no bar without tiles"
        );
        let row = h.row(8101);
        assert!(row.height() < rows::HEIGHT + 1.0, "the entries are rows");
        // a search lists its results as rows, in every view
        h.prefs.explorer.view = view::ExplorerView::Gallery;
        h.st.search = "demo".into();
        h.frames(6);
        assert!(h.row(8101).height() < rows::HEIGHT + 1.0);
    }

    #[test]
    fn a_folder_s_or_a_link_s_picture_shows_and_a_texture_is_not_its_own() {
        let mut h = Harness::new(WIDE_SIZE);
        crate::world::inventory::demo::seed_gallery(&mut h.inv);
        let id = Uuid::from_u128;
        // its own, a folder's
        assert_eq!(thumbnail::tile_picture(&h.inv, id(8100)), Some(crate::demo::TEX_SNAPSHOT));
        assert_eq!(thumbnail::tile_picture(&h.inv, id(8001)), Some(crate::demo::TEX_TILES));
        // the link to the object shows the object's
        assert_eq!(thumbnail::tile_picture(&h.inv, id(8113)), Some(crate::demo::TEX_SNAPSHOT));
        // a texture without one is not its own picture (its tooltip shows it)
        assert_eq!(thumbnail::tile_picture(&h.inv, id(8104)), None);
        // an outfit folder: its only texture, none with two
        let outfit = id(0x0ff1);
        h.inv.folders.insert(
            outfit,
            crate::world::inventory::Folder {
                info: aurora_net::inventory::InvFolder {
                    id: outfit,
                    parent: id(8000),
                    type_default: 47,
                    ..Default::default()
                },
                children: vec![],
                items: vec![id(8104)],
                state: FetchState::Fetched,
                library: false,
            },
        );
        assert_eq!(thumbnail::tile_picture(&h.inv, outfit), Some(crate::demo::TEX_SNAPSHOT));
        h.inv.folders.get_mut(&outfit).expect("outfit").items.push(id(8104));
        assert_eq!(thumbnail::tile_picture(&h.inv, outfit), None, "two textures: no single picture");
        h.st.selection.clear();
    }

    #[test]
    fn a_click_selects_a_row_and_the_explorer_goes_into_a_folder() {
        for width in [DEFAULT_SIZE.x, 800.0, WIDE_SIZE] {
            let mut h = Harness::new(width);
            h.frames(2);
            // The demo object's folder, shown open (narrow) or gone into.
            let object = Uuid::from_u128(8100);
            h.st.show_original(&h.inv, object);
            h.frames(4);
            // on the name, left of the quick buttons the hovered row shows
            let sibling = h.row(8101);
            h.click(sibling.left_center() + egui::vec2(60.0, 0.0), Default::default());
            assert_eq!(h.st.selected, Some(Uuid::from_u128(8101)), "{width} px");
            assert_eq!(h.st.selection.len(), 1);
            // Ctrl adds the next one.
            let next = h.row(8102);
            h.click(next.left_center() + egui::vec2(60.0, 0.0), egui::Modifiers::COMMAND);
            assert_eq!(h.st.selection.len(), 2, "{width} px");
            // A double-click opens a notecard.
            let note = h.row(8103).left_center() + egui::vec2(60.0, 0.0);
            h.actions.clear();
            h.double_click(note);
            assert!(
                h.actions
                    .iter()
                    .any(|a| matches!(a, InvAction::Preview(id, _) if *id == Uuid::from_u128(8103))),
                "{width} px"
            );
            if width >= 800.0 {
                assert_eq!(h.st.browse, Uuid::from_u128(8000), "the explorer shows the revealed item's folder");
                // A double-click on a folder row goes into it.
                let sub = h.row(8001).center();
                h.double_click(sub);
                assert_eq!(h.st.browse, Uuid::from_u128(8001), "{width} px");
            }
        }
    }

    fn sidebar_inventory(width: f32) -> Harness {
        let mut h = Harness::new(width);
        crate::world::inventory::demo::seed_sidebar(&mut h.inv);
        h.frames(4);
        h
    }

    /// #5646: a copied folder waits on Recent Items for its items; a click
    /// on another sidebar folder meanwhile goes there, and the explorer drawn
    /// in the same frame is not taken back to the copied folder's parent.
    #[test]
    fn a_sidebar_click_is_not_undone_by_a_waiting_copied_folder() {
        let mut h = sidebar_inventory(WIDE_SIZE);
        super::super::set_tab(&mut h.st, &h.prefs, super::super::RECENT_TAB);
        h.frames(3);
        let folder = Uuid::from_u128(7_000_001);
        let root = h.inv.root;
        h.inv.created_folders(vec![aurora_net::inventory::InvFolder {
            id: folder,
            parent: root,
            name: "Copied object".into(),
            ..Default::default()
        }]);
        h.st.show_copied_folder(&h.inv, &h.prefs, folder);
        h.frames(3);
        assert_eq!(h.st.reveal, Some(folder), "an empty folder is not on Recent Items yet");
        let (&target, &rect) =
            h.st.side
                .drawn
                .iter()
                .filter(|(id, _)| **id != root && **id != folder)
                .min_by(|(_, a), (_, b)| a.top().total_cmp(&b.top()))
                .expect("a sidebar folder");
        h.click(egui::pos2(rect.right() - 30.0, rect.center().y), Default::default());
        assert_eq!(h.st.tab, 0);
        assert_eq!(h.st.browse, target, "the click's folder, not the copied folder's");
        h.frames(3);
        assert_eq!(h.st.browse, target);
        assert_ne!(h.st.reveal, Some(folder));
        assert!(h.st.pending_select.is_none());
    }

    /// Review of PR #5711: on All with nothing filtered, a sidebar click
    /// leaves the tab, search and filters as they were. When the copy's reply
    /// lands in the very frame of the click, the waiting folder's reveal does
    /// not take the explorer back to the folder's parent: the click is the
    /// user's move (`InventoryUi::view_changed`).
    #[test]
    fn a_sidebar_click_in_the_frame_a_copy_arrives_is_not_undone() {
        let mut h = sidebar_inventory(WIDE_SIZE);
        let root = h.inv.root;
        let folder = Uuid::from_u128(7_000_001);
        assert_eq!(h.st.tab, 0);
        // the copy's folder is created first, so that its sidebar row does
        // not move the clicked one between the press and the release
        h.inv.created_folders(vec![aurora_net::inventory::InvFolder {
            id: folder,
            parent: root,
            name: "Copied object".into(),
            ..Default::default()
        }]);
        h.frames(2);
        let (&target, &rect) =
            h.st.side
                .drawn
                .iter()
                .filter(|(id, _)| **id != root && **id != folder)
                .min_by(|(_, a), (_, b)| a.top().total_cmp(&b.top()))
                .expect("a sidebar folder");
        let pos = egui::pos2(rect.right() - 30.0, rect.center().y);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        h.run(vec![egui::Event::PointerMoved(pos)]);
        h.run(vec![button(true)]);
        h.st.show_copied_folder(&h.inv, &h.prefs, folder);
        h.run(vec![button(false)]);
        h.frames(3);
        assert_eq!(h.st.tab, 0);
        assert_eq!(h.st.browse, target, "the click's folder, not the copied folder's parent");
        assert!(h.st.pending_select.is_none());
        assert_ne!(h.st.selected, Some(folder));
    }

    /// Review of PR #5711: a column title sorts the Details list in the
    /// frame the copy's reply lands, before the waiting folder's first
    /// reveal: the new sort cancels it there, and the explorer stays in its
    /// folder instead of going to the copied folder's parent.
    #[test]
    fn a_header_sort_in_the_frame_a_copy_arrives_keeps_the_explorer_where_it_is() {
        use view::{SortColumn, SortHeader};
        let mut h = sidebar_inventory(WIDE_SIZE);
        let root = h.inv.root;
        let here = h
            .inv
            .folders
            .values()
            .filter(|f| f.info.parent == root && f.info.type_default < 0)
            .map(|f| f.info.id)
            .min()
            .expect("a folder of the user's");
        h.st.browse = here;
        let folder = Uuid::from_u128(7_000_001);
        h.inv.created_folders(vec![aurora_net::inventory::InvFolder {
            id: folder,
            parent: root,
            name: "Copied object".into(),
            ..Default::default()
        }]);
        h.frames(3);
        assert_eq!(h.st.browse, here);
        let kind = SortHeader::Column(SortColumn::Kind);
        let pos = h
            .ctx
            .data(|data| data.get_temp::<Rect>(egui::Id::unique(("inventory_column_title", kind))))
            .expect("the Details list's titles")
            .center();
        let before = h.prefs.sort_for(h.st.tab);
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        h.run(vec![egui::Event::PointerMoved(pos)]);
        h.run(vec![button(true)]);
        h.st.show_copied_folder(&h.inv, &h.prefs, folder);
        h.run(vec![button(false)]);
        assert_ne!(h.prefs.sort_for(h.st.tab), before, "the title sorted");
        assert!(h.st.pending_select.is_none(), "the sort cancels the copied folder");
        assert_eq!(h.st.browse, here, "the explorer stays in its folder");
        h.frames(3);
        assert_eq!(h.st.browse, here);
        assert_ne!(h.st.selected, Some(folder));
    }

    /// Review of PR #5711: Back moves the explorer with nothing selected
    /// before and after, so nothing but its folder changes. When the copy's
    /// reply lands in that frame, the waiting folder's reveal does not take
    /// the explorer back to the folder's parent: the explorer's folder is in
    /// the snapshot, and only its own moves (the reveal) follow it.
    #[test]
    fn back_in_the_frame_a_copy_arrives_is_not_undone() {
        let mut h = sidebar_inventory(WIDE_SIZE);
        let root = h.inv.root;
        let mut tops: Vec<Uuid> = h
            .inv
            .folders
            .values()
            .filter(|f| f.info.parent == root && f.info.type_default < 0)
            .map(|f| f.info.id)
            .collect();
        tops.sort();
        let (a, b) = (tops[0], tops[1]);
        h.st.browse = a;
        h.frames(2);
        h.st.browse = b;
        h.frames(2);
        assert_eq!(h.st.selected, None);
        let folder = Uuid::from_u128(7_000_001);
        h.inv.created_folders(vec![aurora_net::inventory::InvFolder {
            id: folder,
            parent: root,
            name: "Copied object".into(),
            ..Default::default()
        }]);
        h.st.show_copied_folder(&h.inv, &h.prefs, folder);
        history::go_back(&h.inv, &mut h.st, &h.prefs, 1);
        assert_eq!(h.st.browse, a, "Back");
        h.frames(3);
        assert_eq!(h.st.browse, a, "Back's folder, not the copied folder's parent");
        assert!(h.st.pending_select.is_none());
        assert_ne!(h.st.selected, Some(folder));
    }

    /// Review of PR #5711: the keys choose a row in the frame the waiting
    /// copied folder's reveal would scroll to it: the reveal is dropped
    /// before it overrides the keys' scroll, so the row the keys chose stays
    /// in sight.
    #[test]
    fn the_keys_in_the_frame_a_copy_arrives_keep_their_row_in_sight() {
        let mut h = copied_folder_harness(0, false);
        // not waiting yet: the user picks a row near the top first
        h.st.drop_copied();
        h.frames(2);
        let order = h.st.flat.order.clone();
        h.click(name_of(h.row(order[1].as_u128())), Default::default());
        assert_eq!(h.st.selected, Some(order[1]));
        // the copy's reply and the arrow key in the same frame
        h.st.show_copied_folder(&h.inv, &h.prefs, COPIED);
        press(&mut h, egui::Key::ArrowDown);
        assert_eq!(h.st.selected, Some(order[2]), "the keys' row");
        assert!(h.st.pending_select.is_none());
        assert!(h.st.visible.contains(&order[2]), "the keys' row stays in sight");
        assert!(!h.st.visible.contains(&COPIED), "the list did not scroll to the copied folder");
    }

    /// #5646 on All, the explorer in another folder with its folder filter
    /// open: the reveal goes into the copied folder's parent, which empties
    /// the filter (another folder), and the folder is still selected. A
    /// change of that filter is the user's alone.
    #[test]
    fn a_copied_folder_waits_through_the_folder_filter_its_reveal_empties() {
        let mut h = sidebar_inventory(WIDE_SIZE);
        let root = h.inv.root;
        let (elsewhere, folder) = (Uuid::from_u128(7_000_005), Uuid::from_u128(7_000_001));
        h.inv.created_folders(vec![aurora_net::inventory::InvFolder {
            id: elsewhere,
            parent: root,
            name: "Somewhere".into(),
            ..Default::default()
        }]);
        h.st.browse = elsewhere;
        h.frames(2);
        h.st.folder_filter = Some("needle".into());
        h.frames(2);
        assert_eq!(h.st.browse, elsewhere);
        h.inv.created_folders(vec![aurora_net::inventory::InvFolder {
            id: folder,
            parent: root,
            name: "Copied object".into(),
            ..Default::default()
        }]);
        h.st.show_copied_folder(&h.inv, &h.prefs, folder);
        h.frames(4);
        assert_eq!(h.st.browse, root, "gone into its parent");
        assert_eq!(h.st.folder_filter.as_deref(), Some(""), "the filter emptied there");
        assert_eq!(h.st.selected, Some(folder));
        // typed into that filter in the very frame the reveal goes into the
        // parent: the user's change, the folder no longer waits
        let mut h = sidebar_inventory(WIDE_SIZE);
        h.inv.created_folders(vec![aurora_net::inventory::InvFolder {
            id: elsewhere,
            parent: root,
            name: "Somewhere".into(),
            ..Default::default()
        }]);
        h.st.browse = elsewhere;
        h.frames(2);
        filter::open(&mut h.st);
        h.frames(2);
        h.run(vec![egui::Event::Text("ne".into())]);
        h.frames(2);
        assert_eq!(h.st.folder_filter.as_deref(), Some("ne"), "the field has the keyboard");
        h.inv.created_folders(vec![aurora_net::inventory::InvFolder {
            id: folder,
            parent: root,
            name: "Copied object".into(),
            ..Default::default()
        }]);
        h.st.show_copied_folder(&h.inv, &h.prefs, folder);
        h.run(vec![egui::Event::Text("edle".into())]);
        h.frames(4);
        assert!(h.st.pending_select.is_none());
        assert_eq!(h.st.browse, elsewhere, "the explorer stays where the user typed");
        assert_eq!(h.st.folder_filter.as_deref(), Some("needle"));
        assert_ne!(h.st.selected, Some(folder));
    }

    /// #5646, once "Copy to inventory"'s folder is selected: each batch of
    /// its items moves it up a date order (a folder sorts by its newest
    /// item), by more than a screen here, and the list follows it so that it
    /// stays in sight, as LLFolderView::update pins the selected item's place
    /// when new items arrive: on All with the folders sorted by date, and on
    /// Recent Items once it shows there. With the folders by name it does not
    /// move. The wheel on the list meanwhile ends it: the folder then moves
    /// out of sight and the list stays where the user put it.
    #[test]
    fn a_copied_folder_stays_in_sight_while_its_items_move_it() {
        for (tab, folders_by_name, wheel) in [
            (0, false, false),
            (0, true, false),
            (super::super::RECENT_TAB, false, false),
            (0, false, true),
        ] {
            let case = format!("tab {tab}, folders by name {folders_by_name}, wheel {wheel}");
            let mut h = copied_folder_harness(tab, folders_by_name);
            let (folder, now) = (COPIED, view::now());
            let mut last_row = None;
            // nothing yet, then a batch three quarters of an hour old, then one just made
            for (batch, date) in [None, Some(now - 2_700), Some(now)].into_iter().enumerate() {
                if wheel && batch == 2 {
                    let over = h.st.list_shown.expect("the list").rect.center();
                    h.run(vec![
                        egui::Event::PointerMoved(over),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0.0, -30.0),
                            phase: egui::TouchPhase::Move,
                            source: egui::MouseWheelSource::Wheel,
                            modifiers: Default::default(),
                        },
                    ]);
                    h.frames(20);
                    assert!(h.st.copied_pin.is_none(), "{case}: the wheel ends the pin");
                }
                if let Some(date) = date {
                    copied_batch(&mut h, batch, date);
                }
                h.frames(20);
                assert_eq!(h.st.tab, tab, "{case}");
                if tab == super::super::RECENT_TAB && batch == 0 {
                    // an empty folder is not recent: still waiting
                    assert_eq!(copied_row(&h, tab), None, "{case}");
                    assert_ne!(h.st.selected, Some(folder), "{case}");
                    continue;
                }
                assert_eq!(h.st.selected, Some(folder), "{case}, batch {batch}");
                let now_row = copied_row(&h, tab).expect("the folder is listed");
                if let Some(last) = last_row {
                    if folders_by_name {
                        assert_eq!(now_row, last, "{case}: by name, the folder keeps its row");
                    } else {
                        assert!(last >= now_row + 40, "{case}, batch {batch}: moved up {last} -> {now_row}");
                    }
                }
                last_row = Some(now_row);
                let shown = h.st.visible.contains(&folder);
                if wheel && batch == 2 {
                    assert!(!shown, "{case}: the list stays where the user scrolled");
                } else {
                    assert!(shown, "{case}, batch {batch}: the folder is in sight at row {now_row}");
                }
            }
        }
    }

    /// A kept offer's folder shown on its arrival (Show accepted items in the
    /// inventory) is empty, so undated and last by date: its items, landing
    /// later, move it to the top, and the list follows it in the tree, in
    /// the explorer and in an explorer that was in another folder. The wheel
    /// meanwhile leaves the list where the user put it.
    #[test]
    fn a_received_folder_stays_in_sight_while_its_items_move_it() {
        for (width, elsewhere, wheel) in [
            (DEFAULT_SIZE.x, false, false),
            (800.0, false, false),
            (800.0, true, false),
            (DEFAULT_SIZE.x, false, true),
        ] {
            let case = format!("{width} px, elsewhere {elsewhere}, wheel {wheel}");
            let mut h = dated_folders_harness(width, 0, false);
            if elsewhere {
                h.st.browse = Uuid::from_u128(20_000_000);
                h.frames(2);
            }
            let row = |h: &Harness| {
                let list = if width < 700.0 { &h.st.plain } else { &h.st.flat };
                list.position(COPIED).expect("the folder is listed")
            };
            h.st.show_received(&h.inv, &h.prefs, COPIED);
            h.frames(20);
            assert_eq!(h.st.browse, h.inv.root, "{case}: its parent is shown");
            assert!(h.st.visible.contains(&COPIED), "{case}: in sight, still empty");
            let last = row(&h);
            if wheel {
                let over = h.st.list_shown.expect("the list").rect.center();
                h.run(vec![
                    egui::Event::PointerMoved(over),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, 30.0),
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Wheel,
                        modifiers: Default::default(),
                    },
                ]);
                h.frames(20);
            }
            copied_batch(&mut h, 1, view::now());
            h.frames(20);
            let now = row(&h);
            assert!(last >= now + 100, "{case}: moved up {last} -> {now}");
            assert_eq!(h.st.selected, Some(COPIED), "{case}: still selected");
            assert_eq!(h.st.visible.contains(&COPIED), !wheel, "{case}: at row {now}");
        }
    }

    /// The window made narrow or wide while the received folder is still
    /// empty: its items, landing afterwards, do not take it out of sight, in
    /// the new layout or back in the first one. Grouped by date with the
    /// folders by name, they move it to another group only.
    #[test]
    fn a_received_folder_stays_in_sight_through_a_change_of_layout() {
        for (from, to, grouped) in [
            (800.0, DEFAULT_SIZE.x, false),
            (DEFAULT_SIZE.x, 800.0, false),
            (800.0, DEFAULT_SIZE.x, true),
        ] {
            let mut h = dated_folders_harness(from, 0, grouped);
            if grouped {
                // the first by name: from the list's foot ("No date") to its top
                let root = h.inv.root;
                h.inv.server_updated(
                    vec![aurora_net::inventory::InvFolder {
                        id: COPIED,
                        parent: root,
                        name: "A received object".into(),
                        type_default: -1,
                        ..Default::default()
                    }],
                    vec![],
                );
                h.prefs.explorer.group_by = groups::GroupBy::Date;
                h.frames(4);
            }
            h.st.show_received(&h.inv, &h.prefs, COPIED);
            h.frames(20);
            for (step, width) in [("empty", to), ("filled", to), ("back", from)] {
                if step == "filled" {
                    copied_batch(&mut h, 1, view::now());
                }
                widgets::size_floater(&h.ctx, "aurora_inventory_test", egui::vec2(width, 720.0));
                h.frames(20);
                assert!(h.st.visible.contains(&COPIED), "from {from} px, grouped {grouped}, {step}");
            }
        }
    }

    /// Grouped by date with every group closed, the received folder's items
    /// move it from "No date" to "Today", which opens. A group the user then
    /// closes stays closed.
    #[test]
    fn a_received_folder_stays_listed_when_its_items_move_it_to_a_closed_group() {
        let mut h = dated_folders_harness(800.0, 0, false);
        h.prefs.explorer.group_by = groups::GroupBy::Date;
        h.frames(4);
        let names: Vec<String> = h.st.flat.groups.iter().map(|(name, _)| name.clone()).collect();
        for name in &names {
            h.st.flat.toggle_group(name);
        }
        h.frames(4);
        assert!(h.st.flat.order.is_empty(), "every group is closed");
        h.st.show_received(&h.inv, &h.prefs, COPIED);
        h.frames(20);
        assert!(h.st.visible.contains(&COPIED), "no date yet");
        copied_batch(&mut h, 1, view::now());
        h.frames(20);
        assert!(h.st.visible.contains(&COPIED), "today");
        assert_eq!(h.st.selected, Some(COPIED));
        h.st.flat.toggle_group(aurora_i18n::tr!("inventory-group-today"));
        h.frames(4);
        copied_batch(&mut h, 2, view::now());
        h.frames(4);
        assert!(!h.st.flat.order.contains(&COPIED), "closed by the user");
    }

    /// With "Remember each folder's view" the revealed folder's own view
    /// takes the reveal, not that of the folder the explorer leaves.
    #[test]
    fn a_received_folder_is_shown_in_the_view_of_its_own_folder() {
        let mut h = dated_folders_harness(800.0, 0, false);
        let before = Uuid::from_u128(20_000_050);
        h.prefs.view_per_folder = true;
        h.prefs.set_view_in(before, view::ExplorerView::Gallery);
        h.prefs.set_view_in(h.inv.root, view::ExplorerView::List);
        h.st.browse = before;
        h.frames(4);
        h.st.show_received(&h.inv, &h.prefs, COPIED);
        h.frames(20);
        assert_eq!(h.st.browse, h.inv.root);
        assert!(h.st.visible.contains(&COPIED));
    }

    /// In the split view a search in the other pane makes a narrow one the
    /// tree for a while: it comes back at the place the user had scrolled to.
    #[test]
    fn a_search_in_the_other_pane_leaves_the_explorer_where_it_was() {
        let mut h = dated_folders_harness(DEFAULT_SIZE.x, 0, false);
        let other = Some(Uuid::from_u128(20_000_000));
        let selected = Uuid::from_u128(20_000_100);
        h.st.other_pane = other;
        h.frames(4);
        h.st.select_here(&h.inv, selected);
        h.frames(20);
        assert!(h.st.visible.contains(&selected));
        let over = h.st.list_shown.expect("the list").rect.center();
        for _ in 0..20 {
            h.run(vec![
                egui::Event::PointerMoved(over),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: egui::vec2(0.0, -60.0),
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                    modifiers: Default::default(),
                },
            ]);
        }
        h.frames(60);
        assert!(!h.st.visible.contains(&selected), "scrolled away");
        let offset = h.st.list_shown.expect("the list").offset;
        h.st.other_pane = None;
        h.frames(20);
        assert_eq!(h.st.aurora.map(|frame| frame.layout), Some(Layout::Compact));
        h.st.other_pane = other;
        h.frames(20);
        assert_eq!(h.st.aurora.map(|frame| frame.layout), Some(Layout::Medium));
        assert_eq!(h.st.browse, h.inv.root);
        assert_eq!(h.st.list_shown.expect("the list").offset, offset);
    }

    /// An entry of the hidden Library, which the narrow window's tree cannot
    /// show, does not keep the next selection from being revealed.
    #[test]
    fn a_hidden_library_entry_does_not_hold_the_reveal_in_the_tree() {
        let inside = Uuid::from_u128(60_000_000);
        for itself in [false, true] {
            let mut h = dated_folders_harness(DEFAULT_SIZE.x, 0, false);
            h.prefs.show_library = false;
            let library = h.inv.lib_root;
            h.inv.created_folders(vec![aurora_net::inventory::InvFolder {
                id: inside,
                parent: library,
                name: "In the Library".into(),
                type_default: -1,
                ..Default::default()
            }]);
            h.frames(4);
            h.st.show_original(&h.inv, if itself { library } else { inside });
            h.frames(4);
            assert_eq!(h.st.reveal, None, "the Library itself {itself}");
            assert!(h.st.reveal_path.is_empty());
            let item = Uuid::from_u128(30_000_100);
            h.st.selected = Some(item);
            h.st.selection = [item].into();
            h.frames(4);
            widgets::size_floater(&h.ctx, "aurora_inventory_test", egui::vec2(800.0, 720.0));
            h.frames(20);
            assert_eq!(Some(h.st.browse), rules::parent(&h.inv, item), "the Library itself {itself}");
            assert!(h.st.visible.contains(&item));
        }
    }

    /// The tree of the narrow window and the explorer of the wider ones each
    /// have their own list: the selection shown in one is revealed in the
    /// other when the window's width changes the layout, its folders open in
    /// the tree and its folder gone into by the explorer.
    #[test]
    fn the_selection_stays_in_sight_when_the_width_changes_the_layout() {
        const DEEP: Uuid = Uuid::from_u128(30_000_100);
        let resize = |h: &mut Harness, width: f32| {
            widgets::size_floater(&h.ctx, "aurora_inventory_test", egui::vec2(width, 720.0));
            h.frames(20);
        };
        for id in [COPIED, DEEP] {
            let mut h = dated_folders_harness(800.0, 0, false);
            h.st.show_original(&h.inv, id);
            h.frames(20);
            assert!(h.st.visible.contains(&id), "{id}: in the explorer");
            let folder = h.st.browse;
            resize(&mut h, DEFAULT_SIZE.x);
            assert_eq!(h.st.aurora.map(|frame| frame.layout), Some(Layout::Compact));
            assert_eq!(h.st.selected, Some(id));
            assert!(h.st.visible.contains(&id), "{id}: in the tree");
            assert_eq!(h.st.reveal, None, "{id}: once");
            // the other way, from another entry chosen in the tree
            let other = Uuid::from_u128(30_000_050);
            h.st.show_original(&h.inv, other);
            h.frames(20);
            resize(&mut h, 800.0);
            assert_eq!(h.st.selected, Some(other));
            assert_ne!(h.st.browse, folder, "{id}: the explorer goes to the entry's folder");
            assert!(h.st.visible.contains(&other), "{id}: back in the explorer");
        }
        // an explorer inside the selected folder stays inside it
        let mut h = dated_folders_harness(DEFAULT_SIZE.x, 0, false);
        let inside = Uuid::from_u128(20_000_050);
        h.st.browse = inside;
        h.st.select_here(&h.inv, inside);
        h.frames(20);
        resize(&mut h, 800.0);
        assert_eq!(h.st.browse, inside);
        // nothing selected: the tree stays where it was
        let mut h = dated_folders_harness(800.0, 0, false);
        resize(&mut h, DEFAULT_SIZE.x);
        assert_eq!(h.st.reveal, None);
        assert_eq!(h.st.list_shown.map(|shown| shown.offset), Some(0.0));
    }

    /// The explorer keeps the folder the user had gone to, and its Forward,
    /// when the window is made narrow and wide again.
    #[test]
    fn the_explorer_keeps_its_folder_through_the_narrow_window() {
        let resize = |h: &mut Harness, width: f32| {
            widgets::size_floater(&h.ctx, "aurora_inventory_test", egui::vec2(width, 720.0));
            h.frames(20);
        };
        let mut h = dated_folders_harness(800.0, 0, false);
        h.st.show_original(&h.inv, Uuid::from_u128(30_000_100));
        h.frames(20);
        for folder in [20_000_050, 20_000_060] {
            h.st.browse = Uuid::from_u128(folder);
            h.frames(4);
        }
        let back = h.st.history.back(1).expect("a folder to go back to");
        h.st.browse = back.folder;
        h.frames(4);
        assert!(h.st.history.can_forward());
        let folder = h.st.browse;
        // what was selected left the selection with its row: an entry of this
        // folder is selected
        let item = h.inv.items.values().find(|item| item.parent == folder).map(|item| item.id);
        let item = item.expect("an entry in the folder");
        h.st.select_here(&h.inv, item);
        h.frames(20);
        for _ in 0..2 {
            resize(&mut h, DEFAULT_SIZE.x);
            assert!(h.st.visible.contains(&item), "the tree shows the selection");
            // a search made and emptied there changes nothing
            h.st.search = "sample".into();
            h.frames(4);
            h.st.search.clear();
            controls::after_search(&h.inv, &mut h.st, true);
            h.frames(20);
            resize(&mut h, 800.0);
            assert_eq!(h.st.browse, folder);
            assert!(h.st.history.can_forward());
        }
    }

    /// Narrowed, the tree shows what is still selected even when the row
    /// chosen last was toggled out of the selection.
    #[test]
    fn a_selection_without_its_last_chosen_row_stays_through_the_narrow_window() {
        let mut h = dated_folders_harness(800.0, 0, false);
        let kept = Uuid::from_u128(30_000_100);
        h.st.show_original(&h.inv, kept);
        h.frames(20);
        h.st.selected = Some(Uuid::from_u128(30_000_050));
        widgets::size_floater(&h.ctx, "aurora_inventory_test", egui::vec2(DEFAULT_SIZE.x, 720.0));
        h.frames(20);
        assert!(h.st.selection.contains(&kept));
        assert!(h.st.visible.contains(&kept));
    }

    /// A link to an entry that never comes does not keep what is selected
    /// afterwards out of sight in the narrow window.
    #[test]
    fn a_reveal_that_never_comes_does_not_hide_the_next_selection() {
        let mut h = dated_folders_harness(800.0, 0, false);
        h.st.show_original(&h.inv, Uuid::from_u128(99_999_999));
        h.frames(4);
        // as a click on a row, which leaves the pending reveal
        let item = Uuid::from_u128(30_000_100);
        h.st.selected = Some(item);
        h.st.selection = [item].into();
        widgets::size_floater(&h.ctx, "aurora_inventory_test", egui::vec2(DEFAULT_SIZE.x, 720.0));
        h.frames(20);
        assert!(h.st.visible.contains(&item));
    }

    /// The layout changing while "Copy to inventory"'s folder waits to be
    /// selected shows that folder, not the selection it is about to replace.
    #[test]
    fn a_change_of_layout_keeps_the_waiting_copied_folder() {
        let mut h = dated_folders_harness(800.0, 0, false);
        let item = Uuid::from_u128(30_000_100);
        h.st.selected = Some(item);
        h.st.selection = [item].into();
        h.st.show_copied_folder(&h.inv, &h.prefs, COPIED);
        // its row drawn, the selection still held back by input
        h.st.reveal = None;
        for compact in [true, false] {
            h.st.reveal_in_new_layout(&h.inv, compact);
            assert_eq!(h.st.reveal, Some(COPIED), "compact {compact}");
            assert!(h.st.pending_select.is_some(), "compact {compact}");
        }
    }

    /// An explorer in the selection's own folder shows it again when the
    /// window is wide again, wherever it is by then.
    #[test]
    fn the_selection_moved_in_the_narrow_window_is_shown_in_the_wide_one() {
        let mut h = dated_folders_harness(800.0, 0, false);
        let item = Uuid::from_u128(30_000_100);
        h.st.show_original(&h.inv, item);
        h.frames(20);
        assert_eq!(rules::parent(&h.inv, item), Some(h.st.browse));
        widgets::size_floater(&h.ctx, "aurora_inventory_test", egui::vec2(DEFAULT_SIZE.x, 720.0));
        h.frames(20);
        let folder = Uuid::from_u128(20_000_050);
        assert_ne!(h.st.browse, folder);
        // open in the tree, so the entry keeps its row and its selection
        h.st.open_folders([folder]);
        h.frames(4);
        let mut moved = h.inv.items[&item].clone();
        moved.parent = folder;
        h.inv.server_updated(vec![], vec![moved]);
        h.frames(20);
        widgets::size_floater(&h.ctx, "aurora_inventory_test", egui::vec2(800.0, 720.0));
        h.frames(20);
        assert_eq!(h.st.browse, folder);
        assert!(h.st.visible.contains(&item));
    }

    /// The Library has no parent folder: selected in the narrow window, the
    /// wide one shows it in My Inventory and can be browsed from there.
    #[test]
    fn the_library_selected_in_the_narrow_window_is_shown_in_the_wide_one() {
        let mut h = Harness::new(DEFAULT_SIZE.x);
        h.frames(4);
        let library = h.inv.lib_root;
        assert!(h.inv.folders.contains_key(&library));
        h.st.select_here(&h.inv, library);
        h.frames(20);
        widgets::size_floater(&h.ctx, "aurora_inventory_test", egui::vec2(800.0, 720.0));
        h.frames(20);
        assert_eq!(h.st.browse, h.inv.root);
        assert_eq!(h.st.reveal, None);
        assert!(h.st.visible.contains(&library));
        h.st.browse = library;
        h.frames(4);
        assert_eq!(h.st.browse, library);
    }

    /// With "Show Library" off the explorer draws no Library, as a row or as
    /// a tile: revealed there, it does not hold the explorer in My Inventory.
    #[test]
    fn a_hidden_library_does_not_hold_the_explorer_in_any_view() {
        use view::ExplorerView::*;
        for shown in [List, Gallery, Combination, Compact, Tiles] {
            let mut h = Harness::new(DEFAULT_SIZE.x);
            h.prefs.explorer.view = shown;
            h.frames(4);
            let (library, root) = (h.inv.lib_root, h.inv.root);
            let elsewhere = h
                .inv
                .folders
                .values()
                .find(|folder| folder.info.parent == root && folder.info.id != library)
                .map(|folder| folder.info.id)
                .expect("a folder in My Inventory");
            h.st.select_here(&h.inv, library);
            h.prefs.show_library = false;
            h.frames(4);
            widgets::size_floater(&h.ctx, "aurora_inventory_test", egui::vec2(800.0, 720.0));
            h.frames(20);
            // by the change of layout, then in the wide window itself
            for again in [false, true] {
                if again {
                    h.st.show_original(&h.inv, library);
                    h.frames(4);
                }
                assert_eq!(h.st.reveal, None, "{shown:?}, again {again}");
                h.st.browse = elsewhere;
                h.frames(4);
                assert_eq!(h.st.browse, elsewhere, "{shown:?}, again {again}");
            }
        }
    }

    /// A link to a folder elsewhere, double-clicked in the explorer, takes it
    /// to that folder's place.
    #[test]
    fn a_folder_link_double_clicked_goes_to_the_folder_elsewhere() {
        use aurora_net::inventory::{InvFolder, InvItem};
        let mut h = dated_folders_harness(800.0, 0, false);
        let (here, there) = (Uuid::from_u128(20_000_060), Uuid::from_u128(20_000_050));
        let target = Uuid::from_u128(50_000_000);
        h.inv.created_folders(vec![InvFolder {
            id: target,
            parent: there,
            name: "Linked folder".into(),
            type_default: -1,
            ..Default::default()
        }]);
        h.inv.server_updated(
            vec![],
            vec![InvItem {
                id: Uuid::from_u128(50_000_001),
                parent: here,
                name: "Link to a folder".into(),
                asset_type: 25,
                asset_id: target,
                inv_type: 8,
                owner: h.facts.agent,
                ..Default::default()
            }],
        );
        h.st.browse = here;
        h.frames(8);
        h.double_click(h.row(50_000_001).center());
        h.frames(8);
        assert_eq!(h.st.browse, there);
        assert_eq!(h.st.selected, Some(target));
        assert!(h.st.visible.contains(&target));
    }

    /// An entry gone before its row was drawn leaves the folder filter alone.
    #[test]
    fn revealing_an_entry_that_is_gone_keeps_the_folder_filter() {
        let mut h = dated_folders_harness(800.0, 0, false);
        filter::open(&mut h.st);
        h.st.folder_filter = Some("sample".into());
        h.frames(4);
        h.st.reveal = Some(Uuid::from_u128(99_999_999));
        h.frames(2);
        assert_eq!(h.st.folder_filter.as_deref(), Some("sample"));
    }

    /// An entry asked for before it is loaded (a link in chat) is shown when
    /// it arrives.
    #[test]
    fn an_entry_not_loaded_yet_is_revealed_when_it_arrives() {
        let mut h = dated_folders_harness(800.0, 0, false);
        let id = Uuid::from_u128(50_000_100);
        let folder = Uuid::from_u128(20_000_050);
        h.st.show_original(&h.inv, id);
        h.frames(4);
        h.inv.server_updated(
            vec![],
            vec![aurora_net::inventory::InvItem {
                id,
                parent: folder,
                name: "Late notecard".into(),
                asset_type: 7,
                inv_type: 7,
                owner: h.facts.agent,
                ..Default::default()
            }],
        );
        h.frames(20);
        assert_eq!(h.st.browse, folder);
        assert_eq!(h.st.selected, Some(id));
        assert!(h.st.visible.contains(&id));
    }

    /// An entry shown in the explorer's folder while its filter hides it, or
    /// in a closed group, does not hold the explorer there.
    #[test]
    fn revealing_a_hidden_entry_does_not_hold_the_explorer_in_its_folder() {
        for grouped in [false, true] {
            let mut h = dated_folders_harness(800.0, 0, false);
            h.st.browse = h.inv.root;
            h.frames(4);
            if grouped {
                h.prefs.explorer.group_by = groups::GroupBy::Kind;
                h.frames(4);
                let names: Vec<String> = h.st.flat.groups.iter().map(|(name, _)| name.clone()).collect();
                for name in names {
                    h.st.flat.toggle_group(&name);
                }
            } else {
                filter::open(&mut h.st);
                h.st.folder_filter = Some("sample folder 01".into());
            }
            h.frames(4);
            h.st.show_received(&h.inv, &h.prefs, COPIED);
            h.frames(20);
            assert_eq!(h.st.reveal, None, "grouped {grouped}");
            assert_eq!(h.st.selected, Some(COPIED), "grouped {grouped}");
            assert!(
                h.st.visible.contains(&COPIED),
                "the filter or the group gives way, grouped {grouped}"
            );
            let elsewhere = Uuid::from_u128(20_000_000);
            h.st.browse = elsewhere;
            h.frames(4);
            assert_eq!(h.st.browse, elsewhere, "grouped {grouped}");
        }
    }

    /// The same with the batches landing on consecutive frames, the first of
    /// them in the very frame the waiting selection is made (the frame after
    /// the folder's row is first drawn): the row it had on screen is known
    /// from before the list is rebuilt, and the folder stays in sight frame
    /// after frame.
    #[test]
    fn a_copied_folder_stays_in_sight_when_batches_land_on_consecutive_frames() {
        for tab in [0, super::super::RECENT_TAB] {
            let mut h = copied_folder_harness(tab, false);
            let (folder, now) = (COPIED, view::now());
            if tab == super::super::RECENT_TAB {
                // what lists it on Recent Items: older than every other folder
                copied_batch(&mut h, 0, now - 9_000);
            }
            for frame in 0.. {
                assert!(frame < 40, "tab {tab}: the folder's row is drawn");
                h.run(vec![]);
                if h.st.visible.contains(&folder) {
                    break;
                }
            }
            assert!(h.st.pending_select.is_some(), "tab {tab}: selected next frame");
            let mut last = copied_row(&h, tab).expect("listed");
            for (batch, date) in [(1, now - 2_700), (2, now)] {
                copied_batch(&mut h, batch, date);
                h.run(vec![]);
                assert_eq!(h.st.selected, Some(folder), "tab {tab}, batch {batch}");
                let row = copied_row(&h, tab).expect("listed");
                assert!(last >= row + 40, "tab {tab}, batch {batch}: moved up {last} -> {row}");
                assert!(h.st.visible.contains(&folder), "tab {tab}, batch {batch}: in sight at row {row}");
                last = row;
            }
            h.frames(5);
            assert!(h.st.visible.contains(&folder), "tab {tab}: still in sight");
        }
    }

    /// Review of PR #5711: an update holds the list at a place past its
    /// end (`hold_list_scroll`) when a batch of the copied items moves the
    /// folder: the pin wins and the hold ends, or the held place would leave
    /// the moved folder out of sight for good (the next frame's pin no longer
    /// sees it move). On All (the plain list) and on Recent Items (the
    /// result list).
    #[test]
    fn a_copied_folder_moved_by_its_items_wins_over_a_held_place() {
        for tab in [0, super::super::RECENT_TAB] {
            let mut h = copied_folder_harness(tab, false);
            let now = view::now();
            if tab == super::super::RECENT_TAB {
                // what lists it on Recent Items, last: older than every
                // sample folder (the oldest are three hours old)
                copied_batch(&mut h, 0, now - 12_000);
            }
            h.frames(20);
            assert_eq!(h.st.selected, Some(COPIED), "tab {tab}");
            assert!(h.st.visible.contains(&COPIED), "tab {tab}");
            // a place two rows past the end (a list an update shortened for
            // a moment), which only a list at its end keeps: the folder's
            // reveal leaves it in sight, a few pixels short of the end, so
            // one frame with the hold takes the list there
            let shown = h.st.list_shown.expect("the list");
            let hold = super::super::ScrollHold {
                offset: shown.max + 50.0,
                until: f64::MAX,
            };
            h.st.scroll_hold = Some(hold);
            h.st.list_shown = Some(super::super::ListShown {
                offset: shown.max,
                ..shown
            });
            h.run(vec![]);
            assert_eq!(h.st.scroll_hold, Some(hold), "tab {tab}: the list keeps its held place");
            let shown = h.st.list_shown.expect("the list");
            assert!(shown.offset >= shown.max - 0.5, "tab {tab}: at its end: {shown:?}");
            h.run(vec![]);
            assert_eq!(h.st.scroll_hold, Some(hold), "tab {tab}: still held");
            let shown = h.st.list_shown.expect("the list");
            assert!(h.st.visible.contains(&COPIED), "tab {tab}: listed last, in sight: {shown:?}");
            let last = copied_row(&h, tab).expect("listed");
            copied_batch(&mut h, 1, now);
            h.run(vec![]);
            let row = copied_row(&h, tab).expect("listed");
            assert!(last >= row + 40, "tab {tab}: moved up {last} -> {row}");
            assert!(h.st.visible.contains(&COPIED), "tab {tab}: in sight at row {row}");
            assert_eq!(h.st.scroll_hold, None, "tab {tab}: the held place is given up");
            h.frames(5);
            assert!(h.st.visible.contains(&COPIED), "tab {tab}: still in sight");
        }
    }

    const COPIED: Uuid = Uuid::from_u128(10_000_000);

    /// Aurora's list view on `tab`, sorted by date, with 180 folders of one
    /// item each in three tiers (half an hour, an hour and a half, three
    /// hours old: all recent), then "Copy to inventory"'s empty folder,
    /// waiting to be selected.
    fn copied_folder_harness(tab: usize, folders_by_name: bool) -> Harness {
        let mut h = dated_folders_harness(950.0, tab, folders_by_name);
        h.st.show_copied_folder(&h.inv, &h.prefs, COPIED);
        h
    }

    /// `copied_folder_harness` at `width`, before the folder is shown.
    fn dated_folders_harness(width: f32, tab: usize, folders_by_name: bool) -> Harness {
        use aurora_net::inventory::{InvFolder, InvItem};
        let mut h = Harness::new(width);
        let root = h.inv.root;
        let now = view::now();
        h.prefs.sort.folders_by_name = folders_by_name;
        h.prefs.explorer.view = view::ExplorerView::List;
        super::super::set_tab(&mut h.st, &h.prefs, tab);
        let sample = |n: u128| Uuid::from_u128(20_000_000 + n);
        h.inv.created_folders(
            (0..180)
                .map(|n| InvFolder {
                    id: sample(n),
                    parent: root,
                    name: format!("Sample folder {n:03}"),
                    type_default: -1,
                    ..Default::default()
                })
                .collect(),
        );
        h.inv.add_items(
            (0..180)
                .map(|n| InvItem {
                    id: Uuid::from_u128(30_000_000 + n),
                    parent: sample(n),
                    name: format!("Sample notecard {n:03}"),
                    asset_type: 7,
                    inv_type: 7,
                    owner: h.facts.agent,
                    created_at: now - [1_800, 5_400, 10_800][(n / 60) as usize],
                    ..Default::default()
                })
                .collect(),
        );
        h.frames(4);
        h.inv.created_folders(vec![InvFolder {
            id: COPIED,
            parent: root,
            name: "ZZ Copied object".into(),
            type_default: -1,
            ..Default::default()
        }]);
        h
    }

    /// Twenty of the copied items arriving, dated `date`.
    fn copied_batch(h: &mut Harness, batch: usize, date: i64) {
        let first = 40_000_000 + 20 * batch as u128;
        h.inv.server_updated(
            vec![],
            (first..first + 20)
                .map(|n| aurora_net::inventory::InvItem {
                    id: Uuid::from_u128(n),
                    parent: COPIED,
                    name: format!("Copied notecard {n}"),
                    asset_type: 7,
                    inv_type: 7,
                    owner: h.facts.agent,
                    created_at: date,
                    ..Default::default()
                })
                .collect(),
        );
    }

    /// The copied folder's row in the list `tab` shows.
    fn copied_row(h: &Harness, tab: usize) -> Option<usize> {
        if tab == super::super::RECENT_TAB {
            h.st.result_tree.order.iter().position(|id| *id == COPIED)
        } else {
            h.st.flat.position(COPIED)
        }
    }

    /// In the split view a pane searches the folder it shows: a word found
    /// only elsewhere lists nothing, and the pane stays in its folder.
    #[test]
    fn a_split_pane_searches_the_folder_it_shows() {
        let (parent, folder, note) = (Uuid::from_u128(8000), Uuid::from_u128(8001), Uuid::from_u128(8103));
        let results = |split: bool, browse: Uuid| {
            let mut h = Harness::new(800.0);
            assert_eq!(h.inv.items[&note].parent, parent, "the note is beside the folder, not in it");
            h.st.split = split;
            h.st.browse = browse;
            h.frames(4);
            h.st.search = h.inv.items[&note].name.to_string();
            h.frames(6);
            assert_eq!(h.st.browse, browse, "the pane stays in its folder");
            h.st.view.results.clone()
        };

        assert!(results(false, folder).contains(&note), "one window searches the whole inventory");
        assert!(results(true, parent).contains(&note), "found in the folder shown");
        assert!(!results(true, folder).contains(&note), "not found from a folder it is not in");
    }

    /// "Open in a new window" shows one folder: no column of the whole
    /// inventory beside it, at any width, and the explorer even when narrow
    /// (#6210).
    #[test]
    fn a_single_folder_window_is_the_explorer_without_the_column() {
        for width in [DEFAULT_SIZE.x, 800.0, WIDE_SIZE] {
            let mut h = Harness::new(width);
            crate::world::inventory::demo::seed_sidebar(&mut h.inv);
            let folder = Uuid::from_u128(8000);
            h.st.browse = folder;
            h.st.single_folder = Some(single_folder::Nav::at(folder));
            h.frames(4);
            assert!(h.st.side.scroll.is_none(), "no column at {width}");
            assert!(
                h.st.aurora.is_some_and(|frame| frame.layout != Layout::Compact),
                "the explorer at {width}"
            );
            assert_eq!(h.st.browse, folder);
        }
    }

    #[test]
    fn clicking_sidebar_folders_keeps_their_position() {
        for width in [800.0, WIDE_SIZE] {
            let mut h = sidebar_inventory(width);
            for scrolled in [false, true] {
                if scrolled {
                    let (_, viewport) = h.st.side.scroll.expect("sidebar");
                    h.run(vec![
                        egui::Event::PointerMoved(viewport.center()),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0.0, -493.0),
                            phase: egui::TouchPhase::Move,
                            source: egui::MouseWheelSource::Wheel,
                            modifiers: Default::default(),
                        },
                    ]);
                    h.frames(60);
                }
                let (before_offset, viewport) = h.st.side.scroll.expect("sidebar");
                if scrolled {
                    assert!(before_offset > 0.0, "the mouse wheel scrolled the sidebar");
                }
                for bottom in [true, false] {
                    let (&id, &before) =
                        h.st.side
                            .drawn
                            .iter()
                            .filter(|(_, rect)| viewport.intersect(**rect).height() > 1.0)
                            .min_by(|(_, a), (_, b)| {
                                let order = a.top().total_cmp(&b.top());
                                if bottom { order.reverse() } else { order }
                            })
                            .expect("visible folder");
                    h.frames(40);
                    // A sliver of a row can be less than the old 1 px inset:
                    // target its visible part rather than its neighbour.
                    let y = before.intersect(viewport).center().y;
                    assert!(before.contains(egui::pos2(before.right() - 30.0, y)));
                    h.click(egui::pos2(before.right() - 30.0, y), Default::default());
                    assert_eq!(h.st.browse, id, "{width} px: the click opens the folder");
                    let after = h.st.side.drawn.get(&id).expect("clicked folder still drawn");
                    assert!((after.top() - before.top()).abs() < 0.1, "{width} px: {before:?} -> {after:?}");
                    let (after_offset, _) = h.st.side.scroll.expect("sidebar");
                    assert!((after_offset - before_offset).abs() < 0.1, "a click leaves the scroll offset alone");
                }
            }
        }
    }

    #[test]
    fn navigating_to_offscreen_sidebar_folders_reveals_them_at_the_nearest_edge() {
        for width in [800.0, WIDE_SIZE] {
            let mut h = sidebar_inventory(width);
            let last = Uuid::from_u128(30_079);
            assert!(!h.st.side.drawn.contains_key(&last), "the target starts below the viewport");
            h.st.show_folder(&h.inv, last);
            h.frames(4);
            let (_, viewport) = h.st.side.scroll.expect("sidebar");
            let row = h.st.side.drawn.get(&last).expect("revealed folder");
            assert!(viewport.contains_rect(*row), "{width} px: {row:?} in {viewport:?}");
            assert!(
                (row.bottom() - viewport.bottom()).abs() < 1.0,
                "{width} px: reveal only scrolls to the nearest edge: {row:?} in {viewport:?}"
            );
            let first = Uuid::from_u128(30_000);
            h.st.show_folder(&h.inv, first);
            h.frames(4);
            let (_, viewport) = h.st.side.scroll.expect("sidebar");
            let row = h.st.side.drawn.get(&first).expect("revealed folder above");
            assert!(viewport.contains_rect(*row), "{width} px: {row:?} in {viewport:?}");
            assert!(
                (row.top() - viewport.top()).abs() < 1.0,
                "{width} px: reveal above uses the top edge: {row:?} in {viewport:?}"
            );
        }
    }

    #[test]
    fn the_counts_follow_the_recent_tab_and_the_system_folders() {
        use crate::world::inventory::Folder;
        use aurora_net::inventory::{InvFolder, InvItem};
        let id = Uuid::from_u128;
        let mut inv = Inventory {
            root: id(1),
            ..Default::default()
        };
        for (n, parent, kind) in [(1, 0, 8), (14, 1, 14), (50, 1, 50), (20, 1, -1)] {
            inv.folders.insert(
                id(n),
                Folder {
                    info: InvFolder {
                        id: id(n),
                        parent: id(parent),
                        type_default: kind,
                        favorite: n == 20,
                        ..Default::default()
                    },
                    children: Vec::new(),
                    items: Vec::new(),
                    state: FetchState::Fetched,
                    library: false,
                },
            );
        }
        let now = view::now();
        inv.add_items(vec![
            InvItem {
                id: id(100),
                parent: id(20),
                created_at: now - 60,
                favorite: true,
                ..Default::default()
            },
            InvItem {
                id: id(101),
                parent: id(14),
                created_at: now - 60,
                ..Default::default()
            },
            InvItem {
                id: id(102),
                parent: id(50),
                created_at: now - 3 * 86400,
                ..Default::default()
            },
        ]);
        let prefs = InventoryPreferences::default();
        let mut counts = Counts::default();
        counts.update(&inv, &prefs);
        assert_eq!(counts.recent, 1, "the trash is not searched by default");
        assert_eq!(counts.favorites, 2, "a favourite item and a favourite folder");
        assert_eq!(counts.received, 1);
        assert_eq!(counts.trash, 1);
    }

    #[test]
    fn favorites_count_uses_own_flags_not_link_targets() {
        use aurora_net::inventory::{InvFolder, InvItem};
        let id = Uuid::from_u128;
        let mut inv = Inventory {
            root: id(1),
            ..Default::default()
        };
        inv.created_folders(vec![
            InvFolder {
                id: inv.root,
                type_default: 8,
                ..Default::default()
            },
            InvFolder {
                id: id(2),
                parent: inv.root,
                favorite: true,
                ..Default::default()
            },
        ]);
        inv.add_items(vec![InvItem {
            id: id(10),
            parent: inv.root,
            favorite: true,
            ..Default::default()
        }]);
        inv.add_items(
            (100..200)
                .map(|n| InvItem {
                    id: id(n),
                    parent: id(2),
                    asset_type: 24,
                    asset_id: id(10),
                    ..Default::default()
                })
                .collect(),
        );
        inv.add_items(vec![InvItem {
            id: id(20),
            parent: inv.root,
            asset_type: 25,
            asset_id: id(2),
            ..Default::default()
        }]);
        let prefs = InventoryPreferences::default();
        let mut counts = Counts::default();
        counts.update(&inv, &prefs);
        assert_eq!(counts.favorites, 2, "one explicit item and one explicit folder, not their aliases");
        assert!(rules::is_favorite(&inv, id(100)) && rules::is_favorite(&inv, id(20)));
        inv.items.get_mut(&id(100)).expect("link").favorite = true;
        inv.generation += 1;
        counts.update(&inv, &prefs);
        assert_eq!(counts.favorites, 3, "an explicitly flagged link still counts");
        inv.items.get_mut(&id(10)).expect("original").favorite = false;
        inv.generation += 1;
        counts.update(&inv, &prefs);
        assert_eq!(counts.favorites, 2, "a changed original must not add or remove alias entries");
    }
}
