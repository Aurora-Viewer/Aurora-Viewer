// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Alchemy sources (indra/):
//   [Second Life viewer] newview/llinventoryfilter.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] llinventory/llfoldertype.cpp, newview/llinventorybridge.cpp,
//   newview/llinventoryfilter.cpp, newview/llinventoryfilter.h,
//   newview/llinventoryfunctions.cpp, newview/llinventoryobserver.cpp,
//   newview/llinventoryobserver.h, newview/llinventorypanel.cpp,
//   newview/llinventorypanel.h, newview/llpanelmaininventory.cpp,
//   newview/llpanelmaininventory.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Kadah Coba (FS:KC, #FS folders sorting)
//   [Firestorm] newview/app_settings/settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Alchemy] newview/llinventoryfilter.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] llcommon/lltimer.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Inventory sorting and filtering rules from Firestorm LLInventorySort,
//! LLInventoryFilter and LLFolderBridge::getSortGroup (indra/newview,
//! originally LGPL 2.1), including SHOW_NON_EMPTY_FOLDERS used by
//! LLPanelMainInventory. Views are cached by inventory generation and inputs;
//! parallel sorting/filtering never changes server folder membership.

use super::smart::{Field as SmartField, Matcher, Subject};
use super::{Facts, Inventory, folder_name, rules};
use crate::natural_order::cmp_folded;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[test]
fn my_suitcase_sorts_with_the_system_folders() {
    use aurora_net::inventory::InvFolder;
    let mut inv = Inventory {
        root: Uuid::from_u128(1),
        ..Default::default()
    };
    let folder = |id: u128, name: &str, type_default: i32| InvFolder {
        id: Uuid::from_u128(id),
        parent: Uuid::from_u128(1),
        name: name.into(),
        type_default,
        ..Default::default()
    };
    inv.created_folders(vec![InvFolder {
        id: inv.root,
        name: "Inventory".into(),
        type_default: 8,
        ..Default::default()
    }]);
    inv.created_folders(vec![
        folder(2, "Aardvark", -1),
        folder(3, "Objects", 6),
        folder(4, "My Suitcase", 100),
    ]);
    let prefs = InventoryPreferences {
        sort: Sort {
            system_first: true,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut view = ViewCache::default();
    view.search(
        &inv,
        inv.root,
        "",
        &prefs,
        &Filters::default(),
        0,
        None,
        &Facts::default(),
        Uuid::from_u128(9),
        now(),
    );
    let mut tree = TreeState::default();
    tree.prepare(&view, inv.root, 0, false);
    let order: Vec<u128> = tree.rows.iter().map(|r| r.id.as_u128()).filter(|id| (2..=4).contains(id)).collect();
    assert_eq!(order, [4, 3, 2], "My Suitcase and Objects above an ordinary folder");
}

#[test]
fn received_filing_view_pins_marketplace_and_scopes_sender_search_without_server_moves() {
    use aurora_net::inventory::{InvFolder, InvItem};
    let agent = Uuid::from_u128(1);
    let mut inv = Inventory {
        root: Uuid::from_u128(90_000),
        ..Default::default()
    };
    inv.created_folders(vec![InvFolder {
        id: inv.root,
        name: "Inventory".into(),
        type_default: 8,
        ..Default::default()
    }]);
    crate::world::inventory::demo::seed(&mut inv, agent);
    crate::world::inventory::demo::seed_received(&mut inv, agent);
    let inbox = rules::system(&inv, 50).unwrap();
    let base = Uuid::from_u128(90_001);
    let received = Uuid::from_u128(90_002);
    let sender = Uuid::from_u128(90_003);
    let gift = Uuid::from_u128(90_004);
    inv.created_folders(vec![
        InvFolder {
            id: base,
            parent: inv.root,
            name: "#Aurora".into(),
            type_default: -1,
            ..Default::default()
        },
        InvFolder {
            id: received,
            parent: base,
            name: "Received items".into(),
            type_default: -1,
            ..Default::default()
        },
        InvFolder {
            id: sender,
            parent: received,
            name: "Aaa Resident".into(),
            type_default: -1,
            ..Default::default()
        },
    ]);
    inv.add_items(vec![InvItem {
        id: gift,
        parent: sender,
        name: "Unique received texture".into(),
        asset_type: 0,
        inv_type: 0,
        ..Default::default()
    }]);
    for by_date in [false, true] {
        for system_first in [false, true] {
            let prefs = InventoryPreferences {
                received_sort: Sort {
                    by_date,
                    folders_by_name: !by_date,
                    system_first,
                    ..Default::default()
                },
                ..Default::default()
            };
            for query in ["", "Unique received texture", "no matching gift"] {
                let mut view = ViewCache::default();
                view.search(
                    &inv,
                    inv.root,
                    query,
                    &prefs,
                    &Filters::default(),
                    super::RECEIVED_TAB,
                    None,
                    &Facts::default(),
                    agent,
                    now(),
                );
                let mut tree = TreeState::default();
                tree.prepare(&view, inv.root, super::RECEIVED_TAB, false);
                assert_eq!(tree.rows[0].id, inbox, "Marketplace stays first for every sort and search");
                assert!(!tree.order.contains(&base));
                assert!(!tree.order.contains(&received));
                assert!(!tree.order.contains(&Uuid::from_u128(8100)), "ordinary inventory is excluded");
                assert_eq!(tree.order.contains(&gift), query != "no matching gift");
                if query != "no matching gift" {
                    assert!(tree.order.contains(&sender));
                }
                assert_eq!(inv.folders[&inbox].info.parent, inv.root);
                assert_eq!(inv.folders[&sender].info.parent, received);
            }
        }
    }
}

pub fn types() -> &'static Vec<(i32, &'static str)> {
    static TABLE: aurora_i18n::Localized<Vec<(i32, &'static str)>> = aurora_i18n::Localized::new();
    TABLE.get(|| {
        vec![
            (19, aurora_i18n::tr!("common-animations")),
            (2, aurora_i18n::tr!("ui-inventory-view-calling-cards")),
            (18, aurora_i18n::tr!("ui-inventory-view-clothing-and-body")),
            (20, aurora_i18n::tr!("ui-inventory-view-gestures")),
            (3, aurora_i18n::tr!("common-landmarks")),
            (26, aurora_i18n::tr!("ui-inventory-view-materials")),
            (7, aurora_i18n::tr!("common-notes")),
            (6, aurora_i18n::tr!("common-objects")),
            (10, aurora_i18n::tr!("common-scripts")),
            (1, aurora_i18n::tr!("common-sounds")),
            (0, aurora_i18n::tr!("common-textures")),
            (15, aurora_i18n::tr!("ui-inventory-view-snapshots")),
            (25, aurora_i18n::tr!("ui-inventory-view-eep-settings")),
            (22, aurora_i18n::tr!("ui-inventory-view-meshes")),
        ]
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sort {
    pub by_date: bool,
    pub folders_by_name: bool,
    pub system_first: bool,
    /// A column of the explorer's details sorts instead of the name or the
    /// date (Aurora difference: the Legacy Viewer sorts by name or date only).
    pub column: Option<SortColumn>,
    /// The order is reversed, inside the same groups: the system folders and
    /// the folders keep their place (LLFolderBridge::getSortGroup).
    pub descending: bool,
}
impl Default for Sort {
    fn default() -> Self {
        Self {
            by_date: true,
            folders_by_name: true,
            system_first: true,
            column: None,
            descending: false,
        }
    }
}

impl Sort {
    /// The Legacy Viewer's order by name or by date, without a column.
    pub fn set_by_date(&mut self, by_date: bool) {
        self.by_date = by_date;
        self.column = None;
        self.descending = false;
    }

    /// A click on a header of the explorer's details: sorts by it, a second
    /// click reverses it (Windows Explorer, Dolphin).
    pub fn click(&mut self, header: SortHeader) {
        let current = match self.column {
            Some(column) => SortHeader::Column(column),
            None if self.by_date => SortHeader::Date,
            None => SortHeader::Name,
        };
        if current == header {
            self.descending = !self.descending;
            return;
        }
        self.descending = false;
        match header {
            SortHeader::Name => self.set_by_date(false),
            SortHeader::Date => self.set_by_date(true),
            SortHeader::Column(column) => self.column = Some(column),
        }
    }

    /// The header the order follows, and whether it is reversed, for its arrow.
    pub fn header(self) -> (SortHeader, bool) {
        let header = match self.column {
            Some(column) => SortHeader::Column(column),
            None if self.by_date => SortHeader::Date,
            None => SortHeader::Name,
        };
        (header, self.descending)
    }

    /// The order the selectors inherit: the Legacy Viewer's, without the
    /// explorer's columns.
    pub fn legacy(self) -> Self {
        Self {
            column: None,
            descending: false,
            ..self
        }
    }
}

/// The columns of the explorer's details that sort by something else than
/// the name or the date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SortColumn {
    Kind,
    Rights,
    Description,
    Creator,
    Worn,
    Count,
}

/// A header of the explorer's details.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SortHeader {
    Name,
    Date,
    Column(SortColumn),
}

/// The main inventory's saved order is published once per UI frame. All
/// inventory selectors inherit it, as LLInventoryPanel's DEFAULT_SORT_ORDER
/// does (indra/newview/llinventorypanel.cpp).
pub fn set_picker_sort(ctx: &egui::Context, sort: Sort) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("inventory_picker_sort"), sort.legacy()));
}

pub fn picker_sort(ctx: &egui::Context) -> Sort {
    ctx.data(|data| data.get_temp(egui::Id::unique("inventory_picker_sort")))
        .unwrap_or_default()
}

/// A shared, immutable projection for selectors that display a flat list or
/// browse folders themselves. Keep the inventory's comparator, folder dates,
/// support folders and Library placement in one place.
pub struct PickerOrder {
    version: (Uuid, Uuid, u64, Sort, &'static str),
    ranks: HashMap<Uuid, usize>,
    children: IdMap<Vec<Uuid>>,
}

impl PickerOrder {
    pub fn rank(&self, id: Uuid) -> usize {
        self.ranks.get(&id).copied().unwrap_or(usize::MAX)
    }

    pub fn children(&self, id: Uuid) -> &[Uuid] {
        self.children.get(&id).map_or(&[], Vec::as_slice)
    }
}

pub fn picker_order(ctx: &egui::Context, inv: &Inventory) -> std::sync::Arc<PickerOrder> {
    let key = egui::Id::unique("inventory_picker_order");
    let version = (inv.root, inv.lib_root, inv.generation, picker_sort(ctx), aurora_i18n::language());
    if let Some(order) = ctx.data(|data| data.get_temp::<std::sync::Arc<PickerOrder>>(key))
        && order.version == version
    {
        return order;
    }
    let mut view = ViewCache::default();
    view.prepare(inv, version.3);
    // A flattened selector still keeps the user's items before Library.
    let ranks = [false, true]
        .into_iter()
        .flat_map(|library| {
            view.order
                .iter()
                .filter_map(|id| view.entries.get(id))
                .filter(move |entry| entry.library == library)
        })
        .enumerate()
        .map(|(rank, entry)| (entry.id, rank))
        .collect();
    let order = std::sync::Arc::new(PickerOrder {
        version,
        ranks,
        children: view.children,
    });
    ctx.data_mut(|data| data.insert_temp(key, order.clone()));
    order
}

pub fn picker_name_cmp(a: &str, b: &str) -> Ordering {
    cmp_folded(&a.to_lowercase(), &b.to_lowercase())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SearchField {
    #[default]
    Name,
    Description,
    Creator,
    Uuid,
    All,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Links {
    #[default]
    Include,
    Only,
    Exclude,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Creator {
    #[default]
    All,
    Me,
    Others,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Age {
    #[default]
    Any,
    SinceLogout,
    Newer,
    Older,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Filters {
    pub types: u32,
    pub permissions: u32,
    pub links: Links,
    pub creator: Creator,
    pub age: Age,
    pub hours: u32,
    pub always_folders: bool,
    pub coalesced: bool,
    /// Advanced search: the rule tree that replaces the text and the
    /// filters above (all but always_folders) while it is set.
    pub smart: Option<super::smart::SmartQuery>,
}
impl Default for Filters {
    fn default() -> Self {
        Self {
            types: u32::MAX,
            permissions: 0,
            links: Links::Include,
            creator: Creator::All,
            age: Age::Any,
            hours: 24,
            always_folders: false,
            coalesced: false,
            smart: None,
        }
    }
}
/// The Worn tab (`tab` 3 of the inventory window).
pub(super) const WORN_TAB: usize = 3;

impl Filters {
    /// A tab's own filters before any change: the defaults, but the Worn tab
    /// leaves the links out, as the Legacy Viewer's Worn panel filters with
    /// `FILTERLINK_EXCLUDE_LINKS` (LLPanelMainInventory::postBuild,
    /// indra/newview/llpanelmaininventory.cpp; #5100). Choosing Include or
    /// Only there shows them, and Clear returns to this.
    pub fn for_tab(tab: usize) -> Self {
        let mut filters = Self::default();
        if tab == WORN_TAB {
            filters.links = Links::Exclude;
        }
        filters
    }

    /// Something filters the main inventory tab's list.
    pub fn active(&self) -> bool {
        self.active_in(0)
    }

    /// Something filters `tab`'s list beyond its own defaults
    /// ([`Filters::for_tab`]): the Worn tab leaving links out is not a
    /// filter the user set.
    pub fn active_in(&self, tab: usize) -> bool {
        self.types != u32::MAX
            || self.permissions != 0
            || self.links != Self::for_tab(tab).links
            || self.creator != Creator::All
            || self.age != Age::Any
            || self.always_folders
            || self.coalesced
            || self.smart.as_ref().is_some_and(|q| !q.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InventoryPreferences {
    pub creation_permissions: crate::creation_permissions::Defaults,
    pub explorer: ExplorerPreferences,
    /// One menu arrangement is shared by all inventory types and accounts.
    pub context_menus: super::menu_layout::Preferences,
    pub notecard_view: super::markdown::View,
    pub protected: HashSet<Uuid>,
    pub upload_folders: [Uuid; 5],
    pub sort: Sort,
    pub received_sort: Sort,
    pub recent_sort: Sort,
    pub search_field: SearchField,
    pub search_trash: bool,
    pub search_library: bool,
    pub search_outfits: bool,
    pub show_library: bool,
    pub show_recent: bool,
    pub show_worn: bool,
    pub show_favorites: bool,
    /// Keep the ancestors of favorite entries; off lists favorites directly.
    pub favorites_show_parent_folders: bool,
    pub show_hover_tooltips: bool,
    pub thumbnail_tooltips: bool,
    pub separate_searches: bool,
    pub double_click_add_objects: bool,
    pub double_click_add_clothes: bool,
    pub filter_defaults: Filters,
    /// Received, Recent, Worn and Favorites keep their own finder defaults.
    /// The existing filter_defaults setting remains the main inventory's.
    pub tab_filter_defaults: [Filters; 4],
    /// Which of `tab_filter_defaults` were saved on purpose (Keep by
    /// default, or Recent's own memory); `false` for settings from before
    /// it, which load as untouched. An untouched tab starts from its own
    /// defaults (`start_filters`), the Worn tab without links.
    pub tab_filters_saved: [bool; 4],
    pub last_logout: i64,
    /// How far back the Recent tab goes, in hours; 0: since the last logout.
    /// The Recent Items panel's own filter keeps its "Since Logoff" or its
    /// days and hours between sessions (LLPanelMainInventory, filters.xml).
    pub recent_hours: u32,
    pub warn_task_move: bool,
    pub warn_scripted_task_move: bool,
    /// Ask before moving inventory to the Trash (DeleteItems; its "Do not
    /// show again" box turns this off). Purge from Trash always asks.
    /// On by default (#2344).
    pub confirm_delete: bool,
    /// The rights Aurora's rows show (its "CMT" menu).
    pub rights: super::permissions::Rights,
    /// Aurora's window shows the selection's details: the card at the
    /// bottom of the narrow and medium widths, the pane of the wide one.
    pub show_details: bool,
    /// The wide width's details pane previews the selection (Alt+P): a
    /// texture whole, a notecard's text, a sound to play. Aurora's (Windows
    /// Explorer's preview pane); off by default.
    pub preview_pane: bool,
    /// Aurora's dual-panel layout: two panes side by side in the Inventory
    /// window, each with its own folder, search and selection. Off by
    /// default (the Legacy Viewer has one pane).
    pub dual_panel: bool,
    /// Folder icon colors (`folder_colors.rs`): this viewer only, on by default.
    pub folder_colors_enabled: bool,
    /// A folder created inside a colored one takes its color (off by default).
    pub folder_colors_inherit: bool,
    pub folder_colors: std::collections::BTreeMap<Uuid, [u8; 3]>,
    /// The folders pinned to the explorer's column (Quick access), in their
    /// order. Aurora's.
    pub pinned: Vec<Uuid>,
    /// Each folder keeps the explorer's view it was last shown in (Dolphin's
    /// "Remember display style for each folder"); off, one view for all.
    /// Aurora's; off by default.
    pub view_per_folder: bool,
    /// The views of the folders, with `view_per_folder` (at most
    /// `FOLDER_VIEWS`); the others take `explorer.view`.
    pub folder_views: std::collections::BTreeMap<Uuid, ExplorerView>,
}
impl Default for InventoryPreferences {
    fn default() -> Self {
        Self {
            explorer: ExplorerPreferences::default(),
            creation_permissions: Default::default(),
            context_menus: Default::default(),
            notecard_view: Default::default(),
            protected: HashSet::new(),
            upload_folders: [Uuid::nil(); 5],
            sort: Sort::default(),
            // RecentItemsSortOrder = SO_DATE only (indra/newview/app_settings/settings.xml,
            // indra/newview/llinventoryfilter.h): system folders compete by date too.
            recent_sort: Sort {
                folders_by_name: false,
                system_first: false,
                ..Sort::default()
            },
            received_sort: Sort {
                folders_by_name: false,
                ..Sort::default()
            },
            search_field: SearchField::Name,
            search_trash: false,
            search_library: true,
            search_outfits: true,
            show_library: true,
            show_recent: true,
            show_worn: true,
            show_favorites: true,
            favorites_show_parent_folders: false,
            // off until a better hover card replaces it
            show_hover_tooltips: false,
            // its own switch since #3008, off like the tooltips it used to
            // live in, so nobody gets pictures they never asked for
            thumbnail_tooltips: false,
            separate_searches: false,
            double_click_add_objects: false,
            double_click_add_clothes: false,
            filter_defaults: Filters::default(),
            tab_filter_defaults: Default::default(),
            tab_filters_saved: [false; 4],
            last_logout: 0,
            recent_hours: 0,
            warn_task_move: true,
            warn_scripted_task_move: true,
            confirm_delete: true,
            rights: Default::default(),
            show_details: true,
            preview_pane: false,
            dual_panel: false,
            folder_colors_enabled: true,
            folder_colors_inherit: false,
            folder_colors: Default::default(),
            pinned: Vec::new(),
            view_per_folder: false,
            folder_views: Default::default(),
        }
    }
}

/// Expanded inventory geometry in logical points. Zero widths inherit the
/// layout's defaults; resizing a small window never overwrites saved widths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SavedExplorer")]
pub struct ExplorerPreferences {
    pub sidebar_width: u16,
    /// The details' columns after the name, in their order.
    pub columns: ColumnList,
    /// How the explorer shows its folder: rows, tiles, or both.
    pub view: ExplorerView,
    /// The side of a tile's picture; 0 is the Legacy Viewer's 128.
    pub tile_size: u16,
    /// The height of the tiles above the rows in the combination view; 0
    /// shares the room between them.
    pub gallery_height: u16,
    /// The Details list's groups (`groups.rs`); none by default.
    pub group_by: super::groups::GroupBy,
}

impl Default for ExplorerPreferences {
    fn default() -> Self {
        Self {
            sidebar_width: 0,
            columns: ColumnList::default(),
            view: ExplorerView::List,
            tile_size: 0,
            gallery_height: 0,
            group_by: super::groups::GroupBy::None,
        }
    }
}

/// The saved explorer preferences, those from before the column list
/// included (their three columns' widths and switches).
#[derive(Deserialize)]
#[serde(default)]
struct SavedExplorer {
    sidebar_width: u16,
    columns: Option<ColumnList>,
    kind_width: u16,
    rights_width: u16,
    date_width: u16,
    show_kind: bool,
    show_rights: bool,
    show_date: bool,
    view: ExplorerView,
    tile_size: u16,
    gallery_height: u16,
    group_by: super::groups::GroupBy,
}

impl Default for SavedExplorer {
    fn default() -> Self {
        let now = ExplorerPreferences::default();
        Self {
            sidebar_width: now.sidebar_width,
            columns: None,
            kind_width: 0,
            rights_width: 0,
            date_width: 0,
            show_kind: true,
            show_rights: true,
            show_date: true,
            view: now.view,
            tile_size: now.tile_size,
            gallery_height: now.gallery_height,
            group_by: now.group_by,
        }
    }
}

impl From<SavedExplorer> for ExplorerPreferences {
    fn from(saved: SavedExplorer) -> Self {
        let columns = saved.columns.unwrap_or_else(|| {
            let mut columns = ColumnList::default();
            for (id, show, width) in [
                (ColumnId::Kind, saved.show_kind, saved.kind_width),
                (ColumnId::Rights, saved.show_rights, saved.rights_width),
                (ColumnId::Date, saved.show_date, saved.date_width),
            ] {
                let slot = columns.slot_mut(id);
                slot.show = show;
                slot.width = width;
            }
            columns
        });
        Self {
            sidebar_width: saved.sidebar_width,
            columns,
            view: saved.view,
            tile_size: saved.tile_size,
            gallery_height: saved.gallery_height,
            group_by: saved.group_by,
        }
    }
}

/// A column of the explorer's details, after the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ColumnId {
    Kind,
    Rights,
    Date,
    Creator,
    Description,
    Worn,
    Count,
}

impl ColumnId {
    pub const ALL: [Self; COLUMNS] = [
        Self::Kind,
        Self::Rights,
        Self::Date,
        Self::Creator,
        Self::Description,
        Self::Worn,
        Self::Count,
    ];

    /// The header a click on its title sorts by.
    pub fn header(self) -> SortHeader {
        match self {
            Self::Date => SortHeader::Date,
            Self::Kind => SortHeader::Column(SortColumn::Kind),
            Self::Rights => SortHeader::Column(SortColumn::Rights),
            Self::Creator => SortHeader::Column(SortColumn::Creator),
            Self::Description => SortHeader::Column(SortColumn::Description),
            Self::Worn => SortHeader::Column(SortColumn::Worn),
            Self::Count => SortHeader::Column(SortColumn::Count),
        }
    }
}

pub const COLUMNS: usize = 7;

/// A column's place: shown or not, and its saved width (0: the default).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnSlot {
    pub id: ColumnId,
    pub show: bool,
    #[serde(default)]
    pub width: u16,
}

/// Every column once, in the order they are drawn. Saved as a list, read
/// back whatever it holds: an unknown or repeated column is dropped, a
/// missing one comes back hidden at the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<SavedSlot>", into = "Vec<ColumnSlot>")]
pub struct ColumnList(pub [ColumnSlot; COLUMNS]);

/// A column as saved; `None` for one this version does not know.
#[derive(Deserialize)]
struct SavedSlot {
    #[serde(default, deserialize_with = "known_column")]
    id: Option<ColumnId>,
    #[serde(default)]
    show: bool,
    #[serde(default)]
    width: u16,
}

fn known_column<'de, D: serde::Deserializer<'de>>(de: D) -> Result<Option<ColumnId>, D::Error> {
    Ok(serde_json::Value::deserialize(de)
        .ok()
        .and_then(|value| serde_json::from_value(value).ok()))
}

impl Default for ColumnList {
    /// The type, the rights and the date, as before; the others hidden.
    fn default() -> Self {
        Self(ColumnId::ALL.map(|id| ColumnSlot {
            id,
            show: matches!(id, ColumnId::Kind | ColumnId::Rights | ColumnId::Date),
            width: 0,
        }))
    }
}

impl From<Vec<SavedSlot>> for ColumnList {
    fn from(saved: Vec<SavedSlot>) -> Self {
        let mut slots: Vec<ColumnSlot> = Vec::with_capacity(COLUMNS);
        for slot in saved {
            if let Some(id) = slot.id
                && !slots.iter().any(|s| s.id == id)
            {
                slots.push(ColumnSlot {
                    id,
                    show: slot.show,
                    width: slot.width,
                });
            }
        }
        for id in ColumnId::ALL {
            if !slots.iter().any(|s| s.id == id) {
                slots.push(ColumnSlot { id, show: false, width: 0 });
            }
        }
        let mut list = Self::default();
        list.0.copy_from_slice(&slots[..COLUMNS]);
        list
    }
}

impl From<ColumnList> for Vec<ColumnSlot> {
    fn from(list: ColumnList) -> Self {
        list.0.to_vec()
    }
}

impl ColumnList {
    pub fn slot(&self, id: ColumnId) -> &ColumnSlot {
        self.0.iter().find(|s| s.id == id).expect("every column is in the list")
    }

    pub fn slot_mut(&mut self, id: ColumnId) -> &mut ColumnSlot {
        self.0.iter_mut().find(|s| s.id == id).expect("every column is in the list")
    }

    pub fn shown(&self, id: ColumnId) -> bool {
        self.slot(id).show
    }

    /// Moves `id` to `index` among all the columns, the others keeping their
    /// order.
    pub fn move_to(&mut self, id: ColumnId, index: usize) {
        let mut slots = self.0.to_vec();
        let Some(from) = slots.iter().position(|s| s.id == id) else {
            return;
        };
        let slot = slots.remove(from);
        slots.insert(index.min(slots.len()), slot);
        self.0.copy_from_slice(&slots);
    }

    /// Every width back to its default, the order and the switches kept.
    pub fn reset_widths(&mut self) {
        for slot in &mut self.0 {
            slot.width = 0;
        }
    }
}

/// The views of the Legacy Viewer's single folder mode (LLPanelMainInventory
/// ::setViewMode, indra/newview/llpanelmaininventory.cpp): the list, the
/// gallery of every entry, or the combination of a gallery of the entries
/// that have a picture above a list of the others. Aurora difference: the
/// choice is kept, and the explorer starts with its list as before (the
/// Legacy Viewer starts each single folder mode in the combination view).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplorerView {
    #[default]
    List,
    Gallery,
    Combination,
    /// Dolphin's Compact view, Windows Explorer's List: the names alone,
    /// side by side in as many columns as fit (Aurora's).
    Compact,
    /// Windows Explorer's Tiles: a picture beside the name, the type and
    /// the date (Aurora's).
    Tiles,
}

/// The folders whose view is kept, at most: past it, the entry of the
/// smallest id goes (a cheap choice, not the oldest; the map stays small).
pub const FOLDER_VIEWS: usize = 500;

impl InventoryPreferences {
    /// The explorer's view in `folder`.
    pub fn view_in(&self, folder: Uuid) -> ExplorerView {
        if self.view_per_folder {
            self.folder_views.get(&folder).copied().unwrap_or(self.explorer.view)
        } else {
            self.explorer.view
        }
    }

    /// Shows `folder` in `view`: that folder only with `view_per_folder`,
    /// every folder otherwise.
    pub fn set_view_in(&mut self, folder: Uuid, view: ExplorerView) {
        if !self.view_per_folder {
            self.explorer.view = view;
            return;
        }
        self.folder_views.insert(folder, view);
        while self.folder_views.len() > FOLDER_VIEWS {
            // the smallest id goes, never the folder just set
            let Some(first) = self.folder_views.keys().copied().find(|id| *id != folder) else {
                break;
            };
            self.folder_views.remove(&first);
        }
    }

    pub(super) fn filters_for(&self, tab: usize) -> &Filters {
        if tab == 0 {
            &self.filter_defaults
        } else {
            &self.tab_filter_defaults[tab.min(4) - 1]
        }
    }

    /// The filters a tab starts from: the ones saved for it (Keep by
    /// default, Recent's memory). A Worn slot never saved on purpose (new,
    /// reset, or from settings before the saved marker) leaves links out,
    /// its own default ([`Filters::for_tab`]), and keeps its other fields:
    /// Include there was only the plain default, never a choice to show
    /// links on Worn.
    pub(super) fn start_filters(&self, tab: usize) -> Filters {
        let mut filters = self.filters_for(tab).clone();
        let marked = tab > 0 && self.tab_filters_saved[tab.min(4) - 1];
        if tab == WORN_TAB && !marked && filters.links == Links::Include {
            filters.links = Filters::for_tab(WORN_TAB).links;
        }
        filters
    }

    /// A tab's saved filters, to change: marked saved, so that what is
    /// written there is kept even when it equals the plain defaults.
    pub(super) fn filters_for_mut(&mut self, tab: usize) -> &mut Filters {
        if tab == 0 {
            &mut self.filter_defaults
        } else {
            self.tab_filters_saved[tab.min(4) - 1] = true;
            &mut self.tab_filter_defaults[tab.min(4) - 1]
        }
    }

    // LLPanelMainInventory::setSortBy saves the active panel's order
    // (indra/newview/llpanelmaininventory.cpp). Recent and Received each
    // keep their own order; other tabs share the main-inventory preference.
    pub(super) fn sort_for(&self, tab: usize) -> Sort {
        if tab == super::RECEIVED_TAB {
            self.received_sort
        } else if tab == 2 {
            self.recent_sort
        } else {
            self.sort
        }
    }

    pub(super) fn sort_for_mut(&mut self, tab: usize) -> &mut Sort {
        if tab == super::RECEIVED_TAB {
            &mut self.received_sort
        } else if tab == 2 {
            &mut self.recent_sort
        } else {
            &mut self.sort
        }
    }
}

/// The longest Recent period: the 10000 days of spin_days_ago
/// (floater_inventory_view_finder.xml), plus a day of hours.
pub const RECENT_HOURS_MAX: u32 = 10_000 * 24 + 23;

/// Where "Recent" starts: the period chosen, else the last logout, or a day
/// ago before the first one (relative dates refreshed once a minute).
pub(super) fn recent_cutoff(prefs: &InventoryPreferences, time: i64) -> i64 {
    if prefs.recent_hours > 0 {
        time / 60 * 60 - i64::from(prefs.recent_hours.min(RECENT_HOURS_MAX)) * 3600
    } else if prefs.last_logout > 0 {
        prefs.last_logout
    } else {
        time / 60 * 60 - 86400
    }
}

/// The grid's time now, in seconds: the items' creation dates are the
/// server's, and LLInventoryFilter compares them with time_corrected()
/// (indra/newview/llinventoryfilter.cpp), not the computer's clock. A
/// computer ahead of the grid would otherwise hide the newest items (#5891).
pub fn now() -> i64 {
    crate::ui::bars::clock::grid_time(std::time::SystemTime::now())
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

struct Entry {
    id: Uuid,
    parent: Uuid,
    name: String,
    /// A folder's stored name, lowercase, when its label (`name`) is
    /// localized; empty otherwise. Only Folder rules use it.
    stored: String,
    desc: String,
    date: i64,
    group: u8,
    folder: bool,
    trash: bool,
    outfit: bool,
    library: bool,
    /// What a column sorts by (`Sort::column`): the type's name, or the
    /// description; empty for the name or the date.
    key: String,
    /// The rights held, for the rights column: more rights sort later.
    rank: u32,
}

#[derive(PartialEq, Eq)]
struct Query {
    root: Uuid,
    text: String,
    field: SearchField,
    trash: bool,
    library: bool,
    outfits: bool,
    filters: Filters,
    tab: usize,
    flat_favorites: bool,
    target: Option<Uuid>,
    agent: Uuid,
    cutoff: i64,
    worn: HashSet<Uuid>,
    /// The worn or active tag each worn original's label ends with, as it
    /// is searched: " (worn on left hand)", " (active)"…
    worn_tags: HashMap<Uuid, String>,
    names: HashMap<Uuid, String>,
}

/// What the sorts by creator and by worn read beside the inventory: the
/// creators' names as the column shows them (`None` while unknown) by
/// creator and owner (`resident_scopes`), and the worn or active items.
#[derive(Default, Clone)]
pub struct SortContext {
    pub creators: std::sync::Arc<HashMap<(Uuid, Uuid), Option<String>>>,
    pub worn: std::sync::Arc<HashSet<Uuid>>,
    /// Changes when either changes; the order is rebuilt then.
    pub fingerprint: u64,
}

impl SortContext {
    pub fn new(creators: std::sync::Arc<HashMap<(Uuid, Uuid), Option<String>>>, worn: HashSet<Uuid>) -> Self {
        use std::hash::{Hash, Hasher};
        // order-free: the sum of each entry's hash
        let hash = |value: &dyn Fn(&mut std::collections::hash_map::DefaultHasher)| {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            value(&mut hasher);
            hasher.finish()
        };
        let mut fingerprint = ((creators.len() as u64) << 32) | worn.len() as u64;
        for entry in creators.iter() {
            fingerprint = fingerprint.wrapping_add(hash(&|h| entry.hash(h)));
        }
        for id in &worn {
            fingerprint = fingerprint.wrapping_add(hash(&|h| id.hash(h)).rotate_left(17));
        }
        Self {
            creators,
            worn: std::sync::Arc::new(worn),
            fingerprint,
        }
    }
}

/// What a folder's entry and the scopes read from it: a change of parent,
/// type or Library flag moves whole branches (Trash, outfits, Library),
/// so the view is built again; a new name or star changes its entry only.
#[derive(Clone, PartialEq)]
struct FolderShape {
    parent: Uuid,
    kind: i32,
    library: bool,
    name: String,
    favorite: bool,
}

impl FolderShape {
    fn of(f: &crate::world::inventory::Folder) -> Self {
        Self {
            parent: f.info.parent,
            kind: f.info.type_default,
            library: f.library,
            name: f.info.name.clone(),
            favorite: f.info.favorite,
        }
    }
}

/// Item changes the view follows one by one (`ViewCache::update`); past
/// this many it sorts everything again.
const UPDATE_MAX: usize = 4096;

/// Up to this many entries move one by one in the order; more are merged in
/// one pass.
const FEW: usize = 16;

#[derive(Default)]
pub struct ViewCache {
    /// What the order was built for: the roots, the sort, the language and
    /// the sort context. The inventory's generation is followed apart
    /// (`generation`), each change of it by the records it changed.
    basis: Option<(Uuid, Uuid, Sort, &'static str, u64)>,
    generation: Option<u64>,
    context: SortContext,
    /// Every folder and item, by id.
    entries: IdMap<Entry>,
    /// Every entry, sorted (`compare`).
    order: Vec<Uuid>,
    children: IdMap<Vec<Uuid>>,
    result_children: IdMap<Vec<Uuid>>,
    folders: IdSet,
    /// Each folder as the entries were built from it (`update`).
    shapes: IdMap<FolderShape>,
    /// The item journal's revision the entries follow (`Items::changed_since`).
    items_revision: u64,
    /// The folders in the Trash and in the outfit folders (`within`).
    trash: IdSet,
    outfits: IdSet,
    /// Each folder's newest direct item.
    newest: IdMap<i64>,
    /// A folder's date: its newest descendant's (see `prepare`).
    folder_dates: IdMap<i64>,
    revision: u64,
    /// Bumped at every change of the inventory or of the order (`prepare`).
    built: u64,
    query: Option<Query>,
    pub results: Vec<Uuid>,
    /// With Always show folders, the folders that hold a matching item: the
    /// others it lists start closed (`TreeState::prepare`).
    holding: Option<IdSet>,
}

impl ViewCache {
    /// The name the creator column gives the creator of `it`, if known.
    pub fn creator_name(&self, inv: &Inventory, it: &aurora_net::inventory::InvItem) -> Option<String> {
        self.context
            .creators
            .get(&super::aurora::rows::creator_key(inv, it))
            .cloned()
            .flatten()
    }

    /// Changes when the creators' names or the worn items change.
    pub fn context_fingerprint(&self) -> u64 {
        self.context.fingerprint
    }

    /// The creators' names and the worn items the sorts by them read.
    pub fn set_context(&mut self, context: SortContext) {
        self.context = context;
    }

    /// Bring the sorted entries up to date with the inventory. A change of
    /// the inventory is followed from the records it changed, like the
    /// Second Life viewer's inventory panels, which only add, move or
    /// remove the items an LLInventoryObserver names
    /// (LLInventoryPanel::itemChanged, indra/newview/llinventorypanel.cpp):
    /// each wear or detach of an account of 17,000 folders and 300,000
    /// items rebuilt and sorted every entry, one frame of 100 to 200 ms.
    /// Everything is built again when folders moved, appeared or went (the
    /// Trash, outfit and Library scopes follow them), for a new sort or
    /// language, or when too many records changed to follow.
    pub fn prepare(&mut self, inv: &Inventory, sort: Sort) {
        let context = match sort.column {
            Some(SortColumn::Creator | SortColumn::Worn) => self.context.fingerprint,
            _ => 0,
        };
        let basis = (inv.root, inv.lib_root, sort, aurora_i18n::language(), context);
        if self.basis == Some(basis) && self.generation == Some(inv.generation) {
            return;
        }
        if self.basis == Some(basis) {
            if !self.update(inv, sort) {
                self.rebuild(inv, sort);
            }
        } else if self
            .basis
            .is_some_and(|(root, library, _, language, _)| (root, library, language) == (basis.0, basis.1, basis.3))
            && self.generation == Some(inv.generation)
        {
            // another sort of the same entries
            self.sort_all(inv, sort);
        } else {
            self.rebuild(inv, sort);
        }
        self.basis = Some(basis);
        self.generation = Some(inv.generation);
        // the plain tree reads the folders' states too: it lists again at
        // every change
        self.built = self.built.wrapping_add(1);
    }

    /// The entry of a folder, sort keys apart.
    fn folder_entry(&self, inv: &Inventory, id: Uuid, f: &crate::world::inventory::Folder) -> Entry {
        let kind = f.info.type_default;
        // FT_OUTFIT, merchant folders, obsolete outbox and ensembles are
        // ordinary editable folders, despite having a nonnegative type.
        // 100: OpenSim's My Suitcase (FT_MY_SUITCASE, a protected
        // folder in llfoldertype.cpp), with the other system folders
        let protected = matches!(kind, 0..=3 | 5..=7 | 8 | 10 | 13 | 15 | 16 | 20 | 21 | 23 | 46 | 48 | 49 | 50 | 52 | 56 | 57 | 100);
        let group = if id == inv.lib_root {
            4
        } else if kind == 14 {
            1
        } else if protected {
            0
        } else {
            2
        };
        let name = folder_name(inv, id).to_lowercase();
        let stored = rules::name(inv, id).to_lowercase();
        Entry {
            id,
            parent: f.info.parent,
            stored: if stored == name { String::new() } else { stored },
            name,
            desc: String::new(),
            // dated from its items (`date_folders`)
            date: self.folder_dates.get(&id).copied().unwrap_or(0),
            group,
            folder: true,
            trash: self.trash.contains(&id),
            outfit: self.outfits.contains(&id),
            library: rules::library(inv, id),
            key: String::new(),
            rank: 0,
        }
    }

    /// The entry of an item, sort keys apart: it is where its folder is.
    fn item_entry(&self, inv: &Inventory, id: Uuid, it: &aurora_net::inventory::InvItem) -> Entry {
        Entry {
            id,
            parent: it.parent,
            name: it.name.to_lowercase(),
            stored: String::new(),
            desc: it.desc.to_lowercase(),
            date: it.created_at,
            group: 3,
            folder: false,
            trash: self.trash.contains(&it.parent),
            outfit: self.outfits.contains(&it.parent),
            library: rules::library(inv, id),
            key: String::new(),
            rank: 0,
        }
    }

    /// What a column sorts `e` by (`Entry::key`, `Entry::rank`).
    fn sort_key(&self, inv: &Inventory, column: SortColumn, e: &mut Entry) {
        e.key.clear();
        e.rank = 0;
        if e.folder {
            // a folder counts what it holds, once loaded
            if column == SortColumn::Count
                && let Some(f) = inv.folders.get(&e.id)
                && f.state == crate::world::inventory::FetchState::Fetched
            {
                e.rank = 1 + (f.items.len() + f.children.len()) as u32;
            }
            return;
        }
        match column {
            SortColumn::Kind => e.key = super::aurora::rows::kind_name(inv, e.id).to_lowercase(),
            SortColumn::Description => e.key.clone_from(&e.desc),
            SortColumn::Rights => e.rank = rights_rank(inv, e.id),
            SortColumn::Creator => {
                let name = inv.items.get(&e.id).filter(|it| it.asset_type != 25).and_then(|it| {
                    self.context
                        .creators
                        .get(&super::aurora::rows::creator_key(inv, it))
                        .cloned()
                        .flatten()
                });
                e.rank = u32::from(name.is_none());
                e.key = name.unwrap_or_default().to_lowercase();
            }
            SortColumn::Worn => {
                let original = rules::original(inv, e.id).unwrap_or(e.id);
                e.rank = u32::from(self.context.worn.contains(&original));
            }
            SortColumn::Count => {}
        }
    }

    /// Build every entry again, then sort them.
    fn rebuild(&mut self, inv: &Inventory, sort: Sort) {
        let timed = std::time::Instant::now();
        // Trash and outfits by folder, once each; an item is where its folder is.
        let roots = |kinds: &[i32]| kinds.iter().filter_map(|kind| rules::system(inv, *kind)).collect::<Vec<_>>();
        self.trash = within(inv, &roots(&[14]));
        self.outfits = within(inv, &roots(&[46, 48]));
        let timed = crate::frame_profile::step("view_scopes", timed);
        // A folder has no server creation date: the Legacy Viewer uses its
        // newest descendant. Each folder's newest item climbs its ancestors
        // until one is already as new (they are then all as new above it).
        // The bound also stops malformed parent cycles.
        let mut newest: IdMap<i64> = IdMap::default();
        for it in inv.items.values().filter(|it| inv.folders.contains_key(&it.parent)) {
            newest
                .entry(it.parent)
                .and_modify(|d| *d = (*d).max(it.created_at))
                .or_insert(it.created_at);
        }
        let mut dates: IdMap<i64> = IdMap::default();
        for (folder, date) in &newest {
            let (mut id, date) = (*folder, *date);
            for _ in 0..=inv.folders.len() {
                let Some(f) = inv.folders.get(&id) else { break };
                match dates.get_mut(&id) {
                    Some(d) if *d >= date => break,
                    Some(d) => *d = date,
                    None => {
                        dates.insert(id, date);
                    }
                }
                id = f.info.parent;
            }
        }
        self.newest = newest;
        self.folder_dates = dates;
        let timed = crate::frame_profile::step("view_dates", timed);
        let this = &*self;
        let list: Vec<Entry> = inv
            .folders
            .par_iter()
            .map(|(id, f)| this.folder_entry(inv, *id, f))
            .chain(inv.items.par_iter().map(|(id, it)| this.item_entry(inv, *id, it)))
            .collect();
        let timed = crate::frame_profile::step("view_entries", timed);
        self.shapes = inv.folders.iter().map(|(id, f)| (*id, FolderShape::of(f))).collect();
        self.folders = inv.folders.keys().copied().collect();
        self.items_revision = inv.items.revision();
        self.entries = IdMap::default();
        crate::frame_profile::step("view_shapes", timed);
        self.order_entries(inv, sort, list);
    }

    /// Sort every entry, and list each folder's children in that order.
    fn sort_all(&mut self, inv: &Inventory, sort: Sort) {
        let list = std::mem::take(&mut self.entries).into_values().collect();
        self.order_entries(inv, sort, list);
    }

    /// Sort `list` by `sort` and make it the entries: the order, each
    /// folder's children and the index by id. The list is sorted where it
    /// lies, then indexed: sorting through the index was twice as slow.
    fn order_entries(&mut self, inv: &Inventory, sort: Sort, mut list: Vec<Entry>) {
        let timed = std::time::Instant::now();
        if let Some(column) = sort.column {
            let this = &*self;
            list.par_iter_mut().for_each(|e| this.sort_key(inv, column, e));
        }
        let timed = crate::frame_profile::step("view_keys", timed);
        list.par_sort_unstable_by(|a, b| compare(a, b, sort));
        let timed = crate::frame_profile::step("view_sort", timed);
        self.order = list.iter().map(|e| e.id).collect();
        // Keep the lists' memory: a folder gone keeps an empty list.
        self.children.values_mut().for_each(Vec::clear);
        for e in &list {
            self.children.entry(e.parent).or_default().push(e.id);
        }
        let mut entries = std::mem::take(&mut self.entries);
        entries.clear();
        entries.reserve(list.len());
        entries.extend(list.into_iter().map(|e| (e.id, e)));
        self.entries = entries;
        self.library_last(inv);
        self.query = None;
        crate::frame_profile::step("view_index", timed);
    }

    /// The library stays last, without modifying its server parent or
    /// re-sorting the system folders alphabetically with ordinary folders.
    fn library_last(&mut self, inv: &Inventory) {
        if !inv.lib_root.is_nil() && inv.lib_root != inv.root && inv.folders.contains_key(&inv.lib_root) {
            let root = self.children.entry(inv.root).or_default();
            root.retain(|id| *id != inv.lib_root);
            root.push(inv.lib_root);
        }
    }

    /// Follow the items the inventory wrote since the last call, and the
    /// folders renamed or starred: each changed entry leaves its place and
    /// takes its new one, and the folders that held it are dated again.
    /// False when it cannot: the order is then built again (`rebuild`).
    fn update(&mut self, inv: &Inventory, sort: Sort) -> bool {
        // A sort by type, rights, creator or worn reads a link's original,
        // or a folder's contents: those change with records it does not
        // name.
        if matches!(
            sort.column,
            Some(SortColumn::Kind | SortColumn::Rights | SortColumn::Creator | SortColumn::Worn | SortColumn::Count)
        ) {
            return false;
        }
        let Some(changed) = inv.items.changed_since(self.items_revision) else {
            return false;
        };
        let mut items = IdSet::default();
        for id in changed {
            items.insert(id);
            if items.len() > UPDATE_MAX {
                return false;
            }
        }
        // Folders added (a load's replies, a delivery) or taken away are
        // followed like items; a folder that moved, or changed its kind,
        // changes what its whole subtree is (Trash, outfits, Library).
        let mut added = Vec::new();
        let mut renamed = Vec::new();
        let mut starred = false;
        for (id, f) in &inv.folders {
            let Some(shape) = self.shapes.get(id) else {
                // a new Trash or outfit root moves whole subtrees
                if matches!(f.info.type_default, 14 | 46 | 48) {
                    return false;
                }
                added.push(*id);
                continue;
            };
            if shape.parent != f.info.parent || shape.kind != f.info.type_default || shape.library != f.library {
                return false;
            }
            if shape.name != f.info.name {
                renamed.push(*id);
            } else if shape.favorite != f.info.favorite {
                starred = true;
            }
        }
        // A folder's shown name can depend on the names of the two folders
        // above it (`All` in `Calling Cards/Friends`), so a rename also
        // refreshes the folders one and two levels below, and so does a
        // late `Calling Cards` or `Friends` arriving above folders already
        // listed (other new folders cannot change a label below them).
        let mut above: IdSet = renamed.iter().copied().collect();
        above.extend(added.iter().copied().filter(|id| {
            inv.folders
                .get(id)
                .is_some_and(|f| f.info.type_default == 2 || f.info.name == "Calling Cards" || f.info.name == "Friends")
        }));
        if !above.is_empty() {
            let mut below: Vec<Uuid> = Vec::new();
            for _ in 0..2 {
                let level: Vec<Uuid> = inv
                    .folders
                    .iter()
                    .filter(|(id, f)| above.contains(&f.info.parent) && self.shapes.contains_key(*id))
                    .map(|(id, _)| *id)
                    .collect();
                above = level.iter().copied().collect();
                below.extend(level);
            }
            renamed.extend(below);
            renamed.sort_unstable();
            renamed.dedup();
            if renamed.len() > UPDATE_MAX {
                return false;
            }
        }
        let removed: Vec<Uuid> = if inv.folders.len() == self.shapes.len() + added.len() {
            Vec::new()
        } else {
            self.shapes.keys().filter(|id| !inv.folders.contains_key(id)).copied().collect()
        };
        if items.len() + added.len() + removed.len() > UPDATE_MAX {
            return false;
        }
        // an item id that is a folder's too would be two entries
        if items
            .iter()
            .any(|id| inv.folders.contains_key(id) || self.entries.get(id).is_some_and(|e| e.folder))
        {
            return false;
        }
        self.items_revision = inv.items.revision();
        if !added.is_empty() || !removed.is_empty() {
            self.follow_folders(inv, &added, &removed);
        }
        let mut touched = IdSet::default();
        for id in &removed {
            touched.extend(self.shapes.remove(id).map(|shape| shape.parent));
        }
        touched.extend(added.iter().copied());
        for id in &renamed {
            if let Some(f) = inv.folders.get(id) {
                self.shapes.insert(*id, FolderShape::of(f));
            }
        }
        if starred {
            for (id, f) in &inv.folders {
                if let Some(shape) = self.shapes.get_mut(id) {
                    shape.favorite = f.info.favorite;
                }
            }
        }
        if items.is_empty() && renamed.is_empty() && added.is_empty() && removed.is_empty() {
            // nothing listed changed (fetch states, versions): the results
            // stay, unless a star changed which folders Favorites shows
            if starred {
                self.query = None;
            }
            return true;
        }
        let mut changes: Vec<(Uuid, Option<Entry>)> = Vec::with_capacity(items.len() + renamed.len() + added.len() + removed.len());
        for id in items {
            let new = inv.items.get(&id).map(|it| self.item_entry(inv, id, it));
            match (self.entries.get(&id), &new) {
                (None, None) => continue,
                (old, new) => {
                    touched.extend(old.map(|e| e.parent));
                    touched.extend(new.as_ref().map(|e| e.parent));
                }
            }
            changes.push((id, new));
        }
        for id in renamed.into_iter().chain(added) {
            let Some(f) = inv.folders.get(&id) else { continue };
            changes.push((id, Some(self.folder_entry(inv, id, f))));
        }
        changes.extend(removed.into_iter().map(|id| (id, None)));
        let moving: Vec<Uuid> = changes.iter().map(|(id, _)| *id).collect();
        self.unlist(&moving, sort);
        for (id, entry) in changes {
            match entry {
                Some(mut entry) => {
                    if let Some(column) = sort.column {
                        self.sort_key(inv, column, &mut entry);
                    }
                    self.entries.insert(id, entry);
                }
                None => {
                    self.entries.remove(&id);
                }
            }
        }
        let listed: Vec<Uuid> = moving.into_iter().filter(|id| self.entries.contains_key(id)).collect();
        self.list(&listed, sort);
        // the folders' dates, from the folders that lost or gained an item;
        // a folder whose date changed moves (the date sorts, or breaks the
        // ties of equal names)
        let Some(redated) = self.date_folders(inv, touched) else {
            return false;
        };
        // A folder above several of them is dated once for each: it leaves
        // its place and takes its new one once.
        let mut ids: Vec<Uuid> = redated
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| self.entries.contains_key(id))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        self.unlist(&ids, sort);
        for (id, date) in redated {
            if let Some(e) = self.entries.get_mut(&id) {
                e.date = date;
            }
        }
        self.list(&ids, sort);
        self.library_last(inv);
        self.query = None;
        true
    }

    /// The folder sets of folders added and taken away, before their
    /// entries are listed: a new folder is in the Trash or an outfit folder
    /// when its parent is (parents added in the same batch included).
    fn follow_folders(&mut self, inv: &Inventory, added: &[Uuid], removed: &[Uuid]) {
        for id in removed {
            self.children.remove(id);
            self.folders.remove(id);
            self.trash.remove(id);
            self.outfits.remove(id);
            self.newest.remove(id);
            self.folder_dates.remove(id);
        }
        let new: IdSet = added.iter().copied().collect();
        // Each new folder climbs its new ancestors to a known one; bounded
        // by the batch, so a parent cycle among them ends there.
        let within = |set: &IdSet, start: Uuid| {
            let mut id = start;
            for _ in 0..=new.len() {
                let Some(parent) = inv.folders.get(&id).map(|f| f.info.parent) else {
                    return false;
                };
                if set.contains(&parent) {
                    return true;
                }
                if !new.contains(&parent) {
                    return false;
                }
                id = parent;
            }
            false
        };
        let trash: Vec<Uuid> = added.iter().copied().filter(|id| within(&self.trash, *id)).collect();
        let outfits: Vec<Uuid> = added.iter().copied().filter(|id| within(&self.outfits, *id)).collect();
        self.trash.extend(trash);
        self.outfits.extend(outfits);
        for id in added {
            if let Some(f) = inv.folders.get(id) {
                self.shapes.insert(*id, FolderShape::of(f));
            }
            self.folders.insert(*id);
        }
    }

    /// Where `id` sorts among `ids` (sorted), by its current entry.
    fn place(&self, ids: &[Uuid], id: Uuid, sort: Sort) -> Result<usize, usize> {
        let Some(entry) = self.entries.get(&id) else {
            return Err(ids.len());
        };
        ids.binary_search_by(|other| match self.entries.get(other) {
            Some(other) => compare(other, entry, sort),
            None => Ordering::Less,
        })
    }

    /// Take `ids` out of the order and of their folders' lists, found by
    /// their current entries (a few), or by a pass over the order.
    fn unlist(&mut self, ids: &[Uuid], sort: Sort) {
        if ids.is_empty() {
            return;
        }
        let gone: IdSet = ids.iter().copied().collect();
        let mut order = std::mem::take(&mut self.order);
        if ids.len() <= FEW {
            for id in ids {
                match self.place(&order, *id, sort) {
                    Ok(at) if order[at] == *id => {
                        order.remove(at);
                    }
                    _ => order.retain(|other| other != id),
                }
            }
        } else {
            order.retain(|id| !gone.contains(id));
        }
        self.order = order;
        let parents: IdSet = ids.iter().filter_map(|id| self.entries.get(id)).map(|e| e.parent).collect();
        for parent in parents {
            if let Some(list) = self.children.get_mut(&parent) {
                list.retain(|id| !gone.contains(id));
            }
        }
    }

    /// Put `ids` in the order and in their folders' lists, by their current
    /// entries: one by one (a few), or merged in one pass over the order.
    fn list(&mut self, ids: &[Uuid], sort: Sort) {
        if ids.is_empty() {
            return;
        }
        let mut sorted: Vec<Uuid> = ids.to_vec();
        sorted.sort_unstable_by(|a, b| compare(&self.entries[a], &self.entries[b], sort));
        let order = std::mem::take(&mut self.order);
        self.order = if ids.len() <= FEW {
            let mut order = order;
            for id in &sorted {
                if let Err(at) = self.place(&order, *id, sort) {
                    order.insert(at, *id);
                }
            }
            order
        } else {
            let mut merged = Vec::with_capacity(order.len() + sorted.len());
            let (mut old, mut new) = (order.into_iter().peekable(), sorted.iter().copied().peekable());
            loop {
                let take_new = match (old.peek(), new.peek()) {
                    (Some(a), Some(b)) => compare(&self.entries[b], &self.entries[a], sort) == Ordering::Less,
                    (None, Some(_)) => true,
                    (_, None) => false,
                };
                let next = if take_new { new.next() } else { old.next() };
                match next {
                    Some(id) => merged.push(id),
                    None => break,
                }
            }
            merged
        };
        for id in sorted {
            let parent = self.entries[&id].parent;
            let mut list = self.children.remove(&parent).unwrap_or_default();
            if let Err(at) = self.place(&list, id, sort) {
                list.insert(at, id);
            }
            self.children.insert(parent, list);
        }
    }

    /// Date again the folders in `touched` and their ancestors, from their
    /// direct items and their subfolders. Returns the folders whose date
    /// changed, with their new date, or None on a parent cycle (dated
    /// again from scratch then).
    fn date_folders(&mut self, inv: &Inventory, touched: IdSet) -> Option<Vec<(Uuid, i64)>> {
        let mut redated = Vec::new();
        for folder in &touched {
            if !inv.folders.contains_key(folder) {
                continue;
            }
            let newest = self
                .children
                .get(folder)
                .into_iter()
                .flatten()
                .filter_map(|id| self.entries.get(id))
                .filter(|e| !e.folder)
                .map(|e| e.date)
                .max();
            match newest {
                Some(date) => self.newest.insert(*folder, date),
                None => self.newest.remove(folder),
            };
        }
        let mut seen = IdSet::default();
        for start in touched {
            let mut id = start;
            seen.clear();
            while let Some(f) = inv.folders.get(&id) {
                if !seen.insert(id) {
                    return None;
                }
                let date = self
                    .children
                    .get(&id)
                    .into_iter()
                    .flatten()
                    .filter(|child| self.folders.contains(*child))
                    .filter_map(|child| self.folder_dates.get(child).copied())
                    .chain(self.newest.get(&id).copied())
                    .max();
                let old = self.folder_dates.get(&id).copied();
                if old == date {
                    break;
                }
                match date {
                    Some(date) => self.folder_dates.insert(id, date),
                    None => self.folder_dates.remove(&id),
                };
                redated.push((id, date.unwrap_or(0)));
                id = f.info.parent;
            }
        }
        Some(redated)
    }

    /// Changes whenever the sorted children change (see `prepare`).
    pub fn built(&self) -> u64 {
        self.built
    }

    /// The rendered sort, without the model generation: a late Delete respects
    /// a new sort while ordinary inventory updates keep the same intent.
    pub(super) fn selection_sort(&self) -> Option<Sort> {
        self.basis.map(|(_, _, sort, _, _)| sort)
    }

    /// The date a folder sorts by: its newest descendant's, 0 when it holds
    /// no dated item.
    pub fn folder_date(&self, id: Uuid) -> i64 {
        self.folder_dates.get(&id).copied().unwrap_or(0)
    }

    #[cfg(test)]
    pub fn children(&self, parent: Uuid, prefs: &InventoryPreferences, lib_root: Uuid) -> Vec<Uuid> {
        self.children_iter(parent, prefs.show_library, lib_root).collect()
    }

    pub fn children_iter(&self, parent: Uuid, show_library: bool, lib_root: Uuid) -> impl Iterator<Item = Uuid> + '_ {
        self.children
            .get(&parent)
            .into_iter()
            .flatten()
            .filter(move |id| show_library || **id != lib_root)
            .copied()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn search(
        &mut self,
        inv: &Inventory,
        root: Uuid,
        text: &str,
        prefs: &InventoryPreferences,
        filters: &Filters,
        tab: usize,
        target: Option<Uuid>,
        facts: &Facts,
        agent: Uuid,
        time: i64,
    ) {
        self.prepare(inv, prefs.sort_for(tab));
        let age = if tab == 2 && filters.age == Age::Any {
            Age::SinceLogout
        } else {
            filters.age
        };
        let cutoff = match age {
            Age::Any => 0,
            Age::SinceLogout => recent_cutoff(prefs, time),
            // Refresh relative dates once a minute, not once per frame.
            _ => time / 60 * 60 - i64::from(filters.hours.min(876_000)) * 3600,
        };
        // LLInventoryFilter::setFilterSubString and check (Second Life viewer,
        // Firestorm and Alchemy, llinventoryfilter.cpp) trim only the head of
        // a name query and keep spaces in each + term (#6103).
        let name_search = prefs.search_field == SearchField::Name;
        let text = if name_search { text.trim_start() } else { text.trim() }.to_lowercase();
        let smart = filters.smart.as_ref();
        // Advanced Date rules read the clock (`Matcher` rounds it to the
        // minute): the key follows it, as the age filter's cutoff does.
        let cutoff = match smart {
            Some(q) if q.uses(SmartField::Date) => time / 60 * 60,
            _ => cutoff,
        };
        let uses_creator = match smart {
            Some(q) => q.uses(SmartField::Creator),
            None => matches!(prefs.search_field, SearchField::Creator | SearchField::All) && !text.is_empty(),
        };
        let names = if uses_creator { facts.names.clone() } else { HashMap::new() };
        let worn = if tab == 3 || smart.is_some_and(|q| q.uses(SmartField::Worn)) {
            facts.worn.clone()
        } else {
            HashSet::new()
        };
        // LLItemBridge::buildSearchableName: the name searched is the row's
        // whole label, so it holds the worn tag of LLObjectBridge and
        // LLWearableBridge::getLabelSuffix and the active one of
        // LLGestureBridge::getLabelSuffix (llinventorybridge.cpp): `+worn`
        // finds what the avatar wears (#4423). The same text as the rows'
        // tag (`Facts::worn_label`), lowercase like the searched names.
        let uses_name_label = match smart {
            Some(q) => q.uses_name_label(),
            None => !text.is_empty() && matches!(prefs.search_field, SearchField::Name | SearchField::All),
        };
        let worn_tags = if uses_name_label {
            facts
                .worn
                .iter()
                .chain(&facts.active_gestures)
                .filter_map(|id| Some((*id, format!(" ({})", facts.original_worn_label(*id)?.to_lowercase()))))
                .collect()
        } else {
            HashMap::new()
        };
        let query = Query {
            root,
            text,
            field: prefs.search_field,
            trash: prefs.search_trash,
            library: prefs.search_library,
            outfits: prefs.search_outfits,
            filters: filters.clone(),
            tab,
            flat_favorites: tab == 4 && !prefs.favorites_show_parent_folders,
            target,
            agent,
            cutoff,
            worn,
            worn_tags,
            names,
        };
        if self.query.as_ref() == Some(&query) {
            return;
        }
        // The scope by folder, once (`rules::under` for each entry walked its
        // ancestors again); an item is where its folder is.
        let received = tab == super::RECEIVED_TAB;
        let received_roots = if received {
            crate::world::received_items::roots(inv)
        } else {
            Vec::new()
        };
        let received_root = received.then(|| crate::world::received_items::root(inv)).flatten();
        let scope = if received {
            within(inv, &received_roots)
        } else if root == inv.root {
            within(inv, &[inv.root, inv.lib_root])
        } else {
            within(inv, &[root])
        };
        // A favorite folder shows its whole content, favorite or not
        // (LLInventoryFavoritesItemsPanel::findAndInitRootContent builds the
        // full tree under each favorite folder, llinventorypanel.cpp).
        // Outside those folders, membership uses the record's own flag.
        // Link stars/actions follow the original; Favorites must not also
        // collect every outfit link to that original (#2289).
        let favorites: Vec<Uuid> = if tab == 4 {
            inv.folders.values().filter(|f| f.info.favorite).map(|f| f.info.id).collect()
        } else {
            Vec::new()
        };
        let favored = if favorites.is_empty() {
            IdSet::default()
        } else {
            within(inv, &favorites)
        };
        // Advanced search: patterns and creator names resolved once, then
        // shared by the parallel walk. Its Date rules keep their own clock.
        // The Recent tab keeps its since-logout limit under rules on other
        // fields; a Date rule replaces it, as the finder's hours ago replace
        // "Since Logoff" on the Recent Items panel
        // (LLInventoryFilter::setHoursAgo resets the date range).
        let recent = recent_cutoff(prefs, time);
        let recent_limit = tab == 2 && !smart.is_some_and(|q| q.uses(SmartField::Date));
        let matcher = smart.map(|q| Matcher::new(q, &query.names, recent, time));
        // The rules replace the quick filters, but the Worn tab keeps its
        // links filter (by default leaving them out, `Filters::for_tab`), so
        // an empty query or a name rule does not list the links again; a
        // Link rule of the query says what it wants of them instead.
        let worn_links = (tab == WORN_TAB && !smart.is_some_and(|q| q.uses(SmartField::Link))).then_some(filters.links);
        let folder_names: HashMap<Uuid, (&str, &str)> = if smart.is_some_and(|q| q.uses(SmartField::Folder)) {
            self.entries
                .values()
                .filter(|e| e.folder)
                .map(|e| (e.id, (e.name.as_str(), e.stored.as_str())))
                .collect()
        } else {
            HashMap::new()
        };
        // LLItemBridge::getLabelSuffix: the translated link suffix, lowercase
        // like the searched names.
        let link_suffix = format!(" ({})", aurora_i18n::tr!("inventory-pill-link").to_lowercase());
        let rights_suffixes = [
            (rules::COPY, aurora_i18n::tr!("inventory-search-no-copy")),
            (rules::MODIFY, aurora_i18n::tr!("inventory-search-no-modify")),
            (rules::TRANSFER, aurora_i18n::tr!("inventory-search-no-transfer")),
        ]
        .map(|(bit, words)| (bit, format!(" ({})", words.to_lowercase())));
        self.results = self
            .order
            .par_iter()
            .filter_map(|id| self.entries.get(id))
            .filter(|e| {
                if !scope.contains(if e.folder { &e.id } else { &e.parent }) {
                    return false;
                }
                if e.id == root || e.id == inv.lib_root {
                    return false;
                }
                if received && Some(e.id) == received_root {
                    return false;
                }
                if (!query.trash && e.trash) || (!query.library && e.library) || (!query.outfits && e.outfit) {
                    return false;
                }
                if e.folder {
                    if query.target.is_some() {
                        return false;
                    }
                    // A folder filter must not reintroduce ordinary parents
                    // when Favorites is explicitly shown without them.
                    if query.flat_favorites && !favored.contains(&e.id) {
                        return false;
                    }
                    if filters.always_folders {
                        return true;
                    }
                    if matches!(tab, 2 | 3) || (tab == 4 && !favored.contains(&e.id)) {
                        return false;
                    }
                    if let Some(matcher) = &matcher {
                        return matcher.matches(&Subject {
                            id: e.id,
                            folder: true,
                            name: &e.name,
                            name_label: &e.name,
                            desc: "",
                            parent_name: folder_names.get(&e.parent).map_or("", |n| n.0),
                            parent_stored: folder_names.get(&e.parent).map_or("", |n| n.1),
                            creator: Uuid::nil(),
                            kind: -1,
                            owner_mask: 0,
                            worn: false,
                            linked: false,
                            coalesced: false,
                            date: e.date,
                        });
                    }
                    return !filters.active()
                        && match query.field {
                            SearchField::Name => matches_text(&e.name, &query.text, true),
                            SearchField::Uuid => matches_text(&e.id.to_string(), &query.text, false),
                            SearchField::All => matches_text(&format!("{} {}", e.name, e.id), &query.text, false),
                            SearchField::Description | SearchField::Creator => query.text.is_empty(),
                        };
                }
                let Some(it) = inv.items.get(&e.id) else {
                    return false;
                };
                let linked = matches!(it.asset_type, 24 | 25);
                let original_id = rules::original(inv, e.id).unwrap_or(e.id);
                // LLItemBridge::buildSearchableName: the same label for quick
                // Name searches and Smart Search rules converted from them.
                let name = || {
                    let rights = rules::label_missing_rights(it, inv.owner);
                    let worn = query.worn_tags.get(&original_id);
                    if !linked && rights == 0 && worn.is_none() {
                        return std::borrow::Cow::Borrowed(e.name.as_str());
                    }
                    let mut label = e.name.clone();
                    if linked {
                        label.push_str(&link_suffix);
                    }
                    for (bit, suffix) in &rights_suffixes {
                        if rights & bit != 0 {
                            label.push_str(suffix);
                        }
                    }
                    if let Some(worn) = worn {
                        label.push_str(worn);
                    }
                    std::borrow::Cow::Owned(label)
                };
                if let Some(matcher) = &matcher {
                    if query.target.is_some_and(|target| !linked || it.asset_id != target) {
                        return false;
                    }
                    let original = inv.items.get(&original_id).unwrap_or(it);
                    if recent_limit && (e.date <= 0 || e.date < recent) {
                        return false;
                    }
                    if tab == WORN_TAB && (!query.worn.contains(&original_id) || e.outfit) {
                        return false;
                    }
                    if worn_links.is_some_and(|links| (links == Links::Only && !linked) || (links == Links::Exclude && linked)) {
                        return false;
                    }
                    if tab == 4 && !favored.contains(&e.parent) && !it.favorite {
                        return false;
                    }
                    let name_label = if matcher.uses_name_label {
                        name()
                    } else {
                        std::borrow::Cow::Borrowed(e.name.as_str())
                    };
                    return matcher.matches(&Subject {
                        id: e.id,
                        folder: false,
                        name: &e.name,
                        name_label: &name_label,
                        desc: &e.desc,
                        parent_name: folder_names.get(&e.parent).map_or("", |n| n.0),
                        parent_stored: folder_names.get(&e.parent).map_or("", |n| n.1),
                        creator: original.creator,
                        kind: if original.inv_type == 17 { 6 } else { original.inv_type },
                        owner_mask: rules::held(inv, original),
                        worn: query.worn.contains(&original_id),
                        linked,
                        coalesced: original.asset_type == 6 && original.flags & super::OBJECT_HAS_MULTIPLE_ITEMS != 0,
                        date: e.date,
                    });
                }
                if (filters.links == Links::Only && !linked) || (filters.links == Links::Exclude && linked) {
                    return false;
                }
                if query.target.is_some_and(|target| !linked || it.asset_id != target) {
                    return false;
                }
                let original = inv.items.get(&original_id).unwrap_or(it);
                let kind = if original.inv_type == 17 { 6 } else { original.inv_type };
                if filters.types != u32::MAX && !(0..32).contains(&kind) {
                    return false;
                }
                if filters.types != u32::MAX && filters.types & (1_u32 << kind) == 0 {
                    return false;
                }
                if rules::held(inv, original) & filters.permissions != filters.permissions {
                    return false;
                }
                if filters.coalesced && (original.asset_type != 6 || original.flags & super::OBJECT_HAS_MULTIPLE_ITEMS == 0) {
                    return false;
                }
                if (filters.creator == Creator::Me && original.creator != agent)
                    || (filters.creator == Creator::Others && original.creator == agent)
                {
                    return false;
                }
                if age != Age::Any && (e.date <= 0 || if age == Age::Older { e.date > cutoff } else { e.date < cutoff }) {
                    return false;
                }
                if tab == WORN_TAB && (!query.worn.contains(&original_id) || e.outfit) {
                    return false;
                }
                if tab == 4 && !favored.contains(&e.parent) && !it.favorite {
                    return false;
                }
                let creator = || query.names.get(&original.creator).map(|s| s.to_lowercase()).unwrap_or_default();
                match query.field {
                    SearchField::Name => matches_name_label(&name(), e.name.len(), &query.text),
                    SearchField::Description => matches_text(&e.desc, &query.text, false),
                    SearchField::Creator => matches_text(&creator(), &query.text, false),
                    SearchField::Uuid => matches_text(&e.id.to_string(), &query.text, false),
                    SearchField::All => matches_text(&format!("{} {} {} {}", name(), e.desc, creator(), e.id), &query.text, false),
                }
            })
            .map(|e| e.id)
            .collect();
        // Keep the Marketplace container even when it is empty or filtered.
        // These are presentation parents only; server membership stays intact.
        let inbox = received.then(|| rules::system(inv, 50)).flatten();
        // Favorites starts at starred entries, as in
        // LLInventoryFavoritesItemsPanel::findAndInitRootContent and
        // hasPredecessorsInRootContent (indra/newview/llinventorypanel.cpp).
        // Keep the paths inside a starred folder, even when only a child
        // matches, but no ancestors above it. The optional parent view and
        // other tabs retain every real ancestor. Each path is walked once.
        let mut included = IdSet::default();
        for id in &self.results {
            let mut parent = *id;
            while parent != root && included.insert(parent) {
                if received && received_roots.contains(&parent) {
                    break;
                }
                if parent == inv.lib_root && root == inv.root {
                    break;
                }
                let Some(next) = rules::parent(inv, parent) else { break };
                if query.flat_favorites && !favored.contains(&next) {
                    break;
                }
                parent = next;
            }
        }
        // Always show folders lists every folder: like LLOpenFilteredFolders
        // (indra/newview/llinventoryfunctions.cpp), a folder with no matching
        // item below it is shown closed, the folders of the matches open.
        // Advanced search keeps its own folder rules.
        self.holding = (filters.always_folders && smart.is_none()).then(|| {
            let mut holding = IdSet::default();
            for id in self.results.iter().filter(|id| !self.folders.contains(*id)) {
                let mut parent = rules::parent(inv, *id);
                while let Some(folder) = parent
                    && holding.insert(folder)
                {
                    parent = rules::parent(inv, folder);
                }
            }
            holding
        });
        self.result_children.clear();
        for (parent, children) in &self.children {
            let children: Vec<_> = children.iter().filter(|id| included.contains(id)).copied().collect();
            if !children.is_empty() {
                self.result_children.insert(*parent, children);
            }
        }
        if query.flat_favorites {
            // Nested stars remain inside their favorite folder, never also
            // at the root. Read the record's flag, not a link's original.
            let top = self
                .order
                .iter()
                .filter_map(|id| self.entries.get(id))
                .filter(|e| {
                    included.contains(&e.id)
                        && !favored.contains(&e.parent)
                        && (inv.folders.get(&e.id).is_some_and(|f| f.info.favorite) || inv.items.get(&e.id).is_some_and(|it| it.favorite))
                })
                .map(|e| e.id)
                .collect();
            self.result_children.insert(root, top);
        } else if received {
            let mut top: Vec<Uuid> = inbox.into_iter().collect();
            if let Some(received_root) = received_root {
                top.extend(
                    self.children
                        .get(&received_root)
                        .into_iter()
                        .flatten()
                        .filter(|id| included.contains(id))
                        .copied(),
                );
            }
            if !top.is_empty() {
                self.result_children.insert(root, top);
                if let Some(inbox) = inbox
                    && !self.results.contains(&inbox)
                {
                    self.results.push(inbox);
                }
            }
        }
        self.revision = self.revision.wrapping_add(1);
        self.query = Some(query);
    }
}

impl ViewCache {
    /// The folders that hold results (the branches of the result tree).
    pub fn result_folders(&self) -> impl Iterator<Item = Uuid> + '_ {
        self.result_children.keys().copied()
    }

    /// Whether the result tree lists `id`: under its parent, or at the top
    /// (`root`, where Favorites' flat list and Received Items put theirs).
    pub fn lists(&self, inv: &Inventory, root: Uuid, id: Uuid) -> bool {
        let under = |parent: Uuid| self.result_children.get(&parent).is_some_and(|children| children.contains(&id));
        rules::parent(inv, id).is_some_and(under) || under(root)
    }
}

#[derive(Clone, Copy)]
pub struct TreeRow {
    pub id: Uuid,
    pub depth: usize,
    pub folder: bool,
    pub open: bool,
    /// Whether it has a caret and opens: while results are below it, as the
    /// Legacy Viewer's filtered tree draws the arrow only over a visible
    /// child (`rows::branches`).
    pub branches: bool,
}

/// A number no other rebuild of a row list (`TreeState`, `rows::PlainTree`)
/// has had: a row found in a list stays its row while the list keeps it.
pub fn rebuild_stamp() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// Flatten only the expanded branches for virtual drawing. Collapsed folders
/// belong to each tab, independently of the unfiltered inventory tree.
#[derive(Default)]
pub struct TreeState {
    key: Option<(u64, Uuid, usize, bool)>,
    /// This list's last rebuild (`rebuild_stamp`).
    pub(super) stamp: u64,
    closed: [HashSet<Uuid>; 5],
    /// The folders listed so far with Always show folders, and those of them
    /// closed because no matching item was below them.
    seen: [HashSet<Uuid>; 5],
    hollow_closed: [HashSet<Uuid>; 5],
    pub rows: Vec<TreeRow>,
    pub order: Vec<Uuid>,
}
impl TreeState {
    /// No list: its rows are gone until the next `prepare`.
    pub fn clear(&mut self) {
        if self.key.take().is_some() || !self.order.is_empty() {
            self.rows.clear();
            self.order.clear();
            self.stamp = rebuild_stamp();
        }
    }

    pub fn collapse_folders(&mut self, folders: impl IntoIterator<Item = Uuid>, tab: usize) {
        self.closed[tab.min(4)].extend(folders);
        self.key = None;
    }

    /// The folders closed on a tab: what a search saves and puts back, like
    /// `LLSaveFolderState` (indra/newview/llinventoryfunctions.cpp).
    pub fn closed_folders(&self, tab: usize) -> HashSet<Uuid> {
        self.closed[tab.min(4)].clone()
    }

    /// Put back the folders a search saved (`closed_folders`).
    pub fn restore_closed(&mut self, closed: HashSet<Uuid>, tab: usize) {
        self.closed[tab.min(4)] = closed;
        self.key = None;
    }

    pub fn expand_folder(&mut self, id: Uuid, tab: usize) {
        if self.closed[tab.min(4)].remove(&id) {
            self.key = None;
        }
    }

    pub fn prepare(&mut self, view: &ViewCache, root: Uuid, tab: usize, show_root: bool) -> bool {
        let tab = tab.min(4);
        let show_root = show_root && !view.query.as_ref().is_some_and(|q| q.flat_favorites);
        let key = (view.revision, root, tab, show_root);
        if self.key == Some(key) {
            return false;
        }
        self.stamp = rebuild_stamp();
        self.rows.clear();
        self.order.clear();
        let mut todo = vec![(root, 0)];
        let mut seen = HashSet::new();
        while let Some((id, depth)) = todo.pop() {
            if !seen.insert(id) {
                continue;
            }
            let folder = view.folders.contains(&id);
            // A folder with no matching item starts closed when first listed;
            // closed that way, it opens once a match lands in it.
            if folder
                && id != root
                && let Some(holding) = &view.holding
            {
                let hollow = !holding.contains(&id);
                if self.seen[tab].insert(id) {
                    if hollow && self.closed[tab].insert(id) {
                        self.hollow_closed[tab].insert(id);
                    }
                } else if !hollow && self.hollow_closed[tab].remove(&id) {
                    self.closed[tab].remove(&id);
                }
            }
            let children = view.result_children.get(&id).filter(|children| !children.is_empty());
            let branches = folder && children.is_some();
            let open = branches && !self.closed[tab].contains(&id);
            if id != root || show_root {
                self.rows.push(TreeRow {
                    id,
                    depth,
                    folder,
                    open,
                    branches,
                });
                self.order.push(id);
            }
            if (open || (id == root && !show_root))
                && let Some(children) = children
            {
                let depth = depth + usize::from(id != root || show_root);
                todo.extend(children.iter().rev().map(|id| (*id, depth)));
            }
        }
        if view.results.is_empty() {
            self.rows.clear();
            self.order.clear();
        }
        self.key = Some(key);
        true
    }

    pub fn is_open(&self, id: Uuid, tab: usize) -> bool {
        !self.closed[tab.min(4)].contains(&id)
    }

    /// The last rebuild of the rows (`rebuild_stamp`).
    pub fn stamp(&self) -> u64 {
        self.stamp
    }

    /// Whether the folder's row is listed with a caret.
    pub fn folds(&self, id: Uuid) -> bool {
        self.rows.iter().any(|row| row.id == id && row.branches)
    }

    pub fn set_open(&mut self, id: Uuid, tab: usize, open: bool) {
        if self.is_open(id, tab) != open {
            self.toggle(id, tab);
        }
    }

    pub fn toggle(&mut self, id: Uuid, tab: usize) {
        let closed = &mut self.closed[tab.min(4)];
        if !closed.remove(&id) {
            closed.insert(id);
        }
        self.key = None;
    }

    pub fn reveal(&mut self, inv: &Inventory, id: Uuid, tab: usize) {
        let closed = &mut self.closed[tab.min(4)];
        let mut parent = rules::parent(inv, id);
        let mut seen = HashSet::new();
        let mut changed = false;
        while let Some(id) = parent {
            if !seen.insert(id) {
                break;
            }
            changed |= closed.remove(&id);
            parent = rules::parent(inv, id);
        }
        if changed {
            self.key = None;
        }
    }

    pub fn set_all(&mut self, view: &ViewCache, root: Uuid, tab: usize, open: bool) {
        // Expand all or Collapse all is the user's choice for every folder.
        self.hollow_closed[tab.min(4)].clear();
        let closed = &mut self.closed[tab.min(4)];
        closed.clear();
        if !open {
            closed.extend(view.result_children.keys().filter(|id| **id != root).copied());
        }
        self.key = None;
    }
}

/// The view's maps by inventory id: no protection against chosen keys is
/// needed, so the halves are folded with FxHasher's multiply and finished
/// with MurmurHash3's mixer (synthetic ids differ only in a few bytes), for a
/// fraction of SipHash's cost (a third of a rebuild went to hashing).
#[derive(Default, Clone, Copy)]
pub(super) struct IdHasher(u64);

impl std::hash::Hasher for IdHasher {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.0 = (self.0.rotate_left(5) ^ u64::from_le_bytes(word)).wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }

    fn finish(&self) -> u64 {
        let mut h = self.0;
        h ^= h >> 33;
        h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
        h ^= h >> 33;
        h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        h ^ (h >> 33)
    }
}

type IdMap<V> = HashMap<Uuid, V, std::hash::BuildHasherDefault<IdHasher>>;
pub(super) type IdSet = HashSet<Uuid, std::hash::BuildHasherDefault<IdHasher>>;

/// The folders under one of `roots` (`rules::under`, the roots included),
/// each ancestor chain walked once.
pub(super) fn within(inv: &Inventory, roots: &[Uuid]) -> IdSet {
    let mut known: IdMap<bool> = IdMap::default();
    known.reserve(inv.folders.len());
    let mut path = Vec::new();
    for start in inv.folders.keys() {
        let mut id = *start;
        let found = loop {
            if roots.contains(&id) {
                break true;
            }
            if let Some(found) = known.get(&id) {
                break *found;
            }
            if path.contains(&id) {
                break false;
            }
            path.push(id);
            match rules::parent(inv, id) {
                Some(parent) => id = parent,
                None => break false,
            }
        };
        for id in path.drain(..) {
            known.insert(id, found);
        }
    }
    known
        .into_iter()
        .filter_map(|(id, found)| found.then_some(id))
        .chain(roots.iter().copied())
        .collect()
}

fn compare(a: &Entry, b: &Entry, sort: Sort) -> Ordering {
    // Viewer support folders stay discoverable above system categories,
    // including in date order, as for Firestorm's support folder. #RLV
    // joins them like the Legacy Viewer's FT_RLV (LLFolderBridge::getSortGroup
    // with FSSortFSFoldersToTop, llinventorybridge.cpp).
    let support = |e: &Entry| e.folder && !e.library && matches!(e.name.as_str(), "#aurora" | "#firestorm" | "#rlv");
    let pinned = support(b).cmp(&support(a));
    if pinned != Ordering::Equal {
        return pinned;
    }
    if a.group == 4 || b.group == 4 {
        return a.group.cmp(&b.group).then_with(|| a.id.cmp(&b.id));
    }
    let groups = if sort.system_first {
        a.group.cmp(&b.group)
    } else if sort.by_date && !sort.folders_by_name {
        (a.group == 1).cmp(&(b.group == 1))
    } else {
        b.folder.cmp(&a.folder)
    };
    if let Some(column) = sort.column {
        // Folders have no type, rights or description: they keep their names.
        let key = match column {
            SortColumn::Rights | SortColumn::Count => a.rank.cmp(&b.rank),
            // the worn items first
            SortColumn::Worn => b.rank.cmp(&a.rank),
            SortColumn::Kind | SortColumn::Description | SortColumn::Creator => cmp_folded(&a.key, &b.key),
        };
        let key = if sort.descending { key.reverse() } else { key };
        // the creators not named yet stay last, whichever way
        let key = if column == SortColumn::Creator {
            a.rank.cmp(&b.rank).then(key)
        } else {
            key
        };
        return groups
            .then_with(|| key)
            .then_with(|| cmp_folded(&a.name, &b.name))
            .then_with(|| a.id.cmp(&b.id));
    }
    let by_name = !sort.by_date || (sort.folders_by_name && a.folder && b.folder);
    groups
        .then_with(|| {
            let order = if by_name {
                cmp_folded(&a.name, &b.name).then_with(|| b.date.cmp(&a.date))
            } else {
                b.date.cmp(&a.date).then_with(|| cmp_folded(&a.name, &b.name))
            };
            if sort.descending { order.reverse() } else { order }
        })
        .then_with(|| a.id.cmp(&b.id))
}

/// The rank of an item's rights for the rights column: modify, copy and
/// transfer each count (`actions::held`, the rights the column shows).
fn rights_rank(inv: &Inventory, id: Uuid) -> u32 {
    use crate::world::inventory::actions;
    super::permissions::Permissions::inventory(inv, id)
        .and_then(|p| p.owner())
        .map_or(0, |mask| {
            1 + [actions::MODIFY, actions::COPY, actions::TRANSFER]
                .iter()
                .filter(|bit| mask & **bit != 0)
                .count() as u32
        })
}

/// Inventory text matching on a label and query already folded to the same case.
pub(crate) fn matches_text(value: &str, query: &str, preserve_spaces: bool) -> bool {
    if let Some(exact) = query.trim_end().strip_prefix('"').and_then(|q| q.strip_suffix('"')) {
        return matches_quoted_word(value, exact);
    }
    query
        .split('+')
        .all(|token| value.contains(if preserve_spaces { token } else { token.trim() }))
}

/// Quoted quick Name terms match one complete whitespace-separated word;
/// interior spaces are significant and a multiword term cannot match.
pub(super) fn matches_quoted_word(value: &str, exact: &str) -> bool {
    value.split_whitespace().any(|word| word == exact)
}

/// Preserve literal name spaces, but allow padded + terms to match generated label tags.
fn matches_name_label(value: &str, name_len: usize, query: &str) -> bool {
    let trimmed = query.trim_end();
    if !query.contains('+') || (trimmed.starts_with('"') && trimmed.ends_with('"')) {
        return matches_text(value, query, true);
    }
    query.split('+').all(|token| matches_name_term(value, name_len, token, true))
}

pub(super) fn matches_name_term(value: &str, name_len: usize, term: &str, tags: bool) -> bool {
    value.contains(term) || (tags && !term.trim().is_empty() && value[name_len..].contains(term.trim()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::inventory::{FetchState, Folder};
    use aurora_net::inventory::{InvFolder, InvItem};

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }
    fn folder(inv: &mut Inventory, n: u128, parent: Uuid, kind: i32, name: &str) {
        inv.folders.insert(
            id(n),
            Folder {
                info: InvFolder {
                    id: id(n),
                    parent,
                    type_default: kind,
                    name: name.into(),
                    ..Default::default()
                },
                children: vec![],
                items: vec![],
                state: FetchState::Fetched,
                library: n == 3,
            },
        );
        inv.generation += 1;
    }
    fn item(n: u128, parent: Uuid, name: &str, date: i64) -> InvItem {
        InvItem {
            id: id(n),
            parent,
            name: name.into(),
            created_at: date,
            creator: id(99),
            owner: id(99),
            asset_type: 6,
            inv_type: 6,
            owner_mask: rules::COPY | rules::MODIFY | rules::TRANSFER,
            ..Default::default()
        }
    }

    #[test]
    fn name_plus_link_matches_only_link_rows_in_name_and_all_search() {
        let (mut inv, facts) = fixture();
        let mut link = item(91, id(2), "A older", 100);
        link.asset_type = 24;
        link.asset_id = id(10);
        inv.add_items(vec![link]);
        for search_field in [SearchField::Name, SearchField::All] {
            let prefs = InventoryPreferences {
                search_field,
                ..Default::default()
            };
            let mut view = ViewCache::default();
            view.search(
                &inv,
                inv.root,
                &format!("older+{}", aurora_i18n::tr!("inventory-pill-link").to_lowercase()),
                &prefs,
                &Filters::default(),
                0,
                None,
                &facts,
                facts.agent,
                1000,
            );
            assert!(view.results.contains(&id(91)));
            assert!(!view.results.contains(&id(10)));
        }
    }

    /// The quick search of `text` in `field`, in All of the inventory.
    fn search_text(inv: &Inventory, facts: &Facts, field: SearchField, text: &str) -> Vec<Uuid> {
        let prefs = InventoryPreferences {
            search_field: field,
            ..Default::default()
        };
        let mut view = ViewCache::default();
        view.search(inv, inv.root, text, &prefs, &Filters::default(), 0, None, facts, facts.agent, 1000);
        view.results
    }

    #[test]
    fn name_search_preserves_trailing_spaces_and_invalidates_cached_results() {
        let (mut inv, facts) = fixture();
        inv.add_items(vec![
            item(91, id(2), "Teegle horse", 100),
            item(92, id(2), "Teeglepet horse", 100),
            item(93, id(2), "[Teegle] horse", 100),
            item(94, id(2), "Teegle  horse", 100),
        ]);
        let root = inv.root;
        folder(&mut inv, 95, root, -1, "Teegle folder");
        folder(&mut inv, 96, root, -1, "Teeglepet folder");
        let prefs = InventoryPreferences::default();
        let mut view = ViewCache::default();
        for (text, expected) in [
            ("teegle", &[91, 92, 93, 94, 95, 96][..]),
            ("  TEEGLE ", &[91, 94, 95][..]),
            ("teegle  ", &[94][..]),
            ("teegle +horse", &[91, 94][..]),
            ("teegle+ horse", &[91, 92, 93, 94][..]),
            ("teegle", &[91, 92, 93, 94, 95, 96][..]),
            ("\"teegle\"", &[91, 94, 95][..]),
        ] {
            view.search(
                &inv,
                inv.root,
                text,
                &prefs,
                &Filters::default(),
                0,
                None,
                &facts,
                facts.agent,
                1000,
            );
            let actual: HashSet<_> = view.results.iter().copied().collect();
            assert_eq!(
                actual,
                expected.iter().copied().map(id).collect::<std::collections::HashSet<_>>(),
                "{text:?}"
            );
        }
    }

    #[test]
    fn name_search_preserves_spaces_without_changing_other_search_modes() {
        assert!(matches_text("teeglepet horse", "teegle + horse", false));
        assert!(!matches_text("teeglepet horse", "teegle + horse", true));
        assert!(matches_text("teegle horse", "teegle + horse", true));
        assert!(matches_text("teegle horse", "horse+teegle", true));
        assert!(matches_text("teegle horse", "\"teegle\"", true));
        assert!(matches_text("teegle horse", "\"teegle\" ", true));
        assert!(!matches_text("teeglepet horse", "\"teegle\" ", true));
        assert!(!matches_text("teeglepet horse", "\"teegle\"", true));
        let (mut inv, facts) = fixture();
        let mut entry = item(91, id(2), "Teeglepet", 100);
        entry.desc = "violet horse".into();
        inv.add_items(vec![entry]);
        assert_eq!(search_text(&inv, &facts, SearchField::Description, "  violet + horse  "), [id(91)]);
        assert_eq!(search_text(&inv, &facts, SearchField::All, "  teegle  "), [id(91)]);
    }

    #[test]
    fn name_plus_worn_matches_what_the_avatar_wears_like_the_legacy_label() {
        // #4423: `jacket+worn` finds the worn jacket, its link and an item
        // whose own name says "worn", as the Legacy Viewer's label does
        // (LLItemBridge::buildSearchableName with LLWearableBridge and
        // LLObjectBridge::getLabelSuffix).
        let (mut inv, mut facts) = fixture();
        let mut jacket = item(20, id(2), "Denim Jacket", 100);
        jacket.asset_type = 5;
        jacket.inv_type = 18;
        let spare = item(21, id(2), "Spare Jacket", 100);
        let worn = aurora_i18n::tr!("common-worn").to_lowercase();
        let jacket_query = format!("jacket+{worn}");
        let link_tag = aurora_i18n::tr!("inventory-pill-link").to_lowercase();
        let active = aurora_i18n::tr!("gesture-active").to_lowercase();
        let named = item(22, id(2), &format!("Jacket ({worn})"), 100);
        let mut link = item(23, id(6), "Denim Jacket", 100);
        link.asset_type = 24;
        link.asset_id = id(20);
        let ring = item(24, id(2), "Ring", 100);
        let mut wave = item(25, id(2), "Wave", 100);
        wave.asset_type = 21;
        wave.inv_type = 20;
        inv.add_items(vec![jacket, spare, named, link, ring, wave]);
        facts.worn = [id(20), id(24)].into();
        facts.worn_labels = [(id(24), "Worn on Left Hand".to_owned())].into();
        facts.active_gestures = [id(25)].into();
        for field in [SearchField::Name, SearchField::All] {
            let search = |facts: &Facts, text: &str| {
                let mut found = search_text(&inv, facts, field, text);
                found.sort();
                found
            };
            // The jacket, its link and the item with the tag in its name.
            assert_eq!(search(&facts, &jacket_query), [id(20), id(22), id(23)], "{field:?}");
            if field == SearchField::Name {
                assert_eq!(search(&facts, &format!("jacket + {worn}")), [id(20), id(23)]);
                assert_eq!(search(&facts, &format!("jacket +{worn} ")), [id(20), id(23)]);
                assert_eq!(search(&facts, &format!("jacket + {link_tag}")), [id(23)]);
            }
            assert_eq!(search(&facts, &format!("{jacket_query}+{link_tag}")), [id(23)], "{field:?}");
            assert_eq!(search(&facts, "ring+worn on left hand"), [id(24)], "{field:?}");
            assert_eq!(search(&facts, &format!("wave+{active}")), [id(25)], "{field:?}");
            // taken off: only the name is left
            facts.worn.clear();
            assert_eq!(search(&facts, &jacket_query), [id(22)], "{field:?}");
            facts.worn = [id(20), id(24)].into();
        }
        // the description has no label tags
        assert!(search_text(&inv, &facts, SearchField::Description, &worn).is_empty());
    }

    #[test]
    fn converted_quoted_name_search_tracks_worn_labels() {
        use super::super::smart::SmartQuery;
        let (mut inv, mut facts) = fixture();
        let mut jacket = item(20, id(2), "Denim Jacket", 100);
        jacket.asset_type = 5;
        jacket.inv_type = 18;
        inv.add_items(vec![jacket, item(21, id(2), "Spare Jacket", 100)]);
        facts.worn.insert(id(20));
        // the first word of the label: quotes find a whole word, and some
        // languages write "worn" in two
        let worn = format!("({})", aurora_i18n::tr!("common-worn").to_lowercase());
        let text = format!("\"{}\"", worn.split_whitespace().next().expect("a word"));
        let quick = search_text(&inv, &facts, SearchField::Name, &text);
        assert_eq!(quick, [id(20)]);
        let filters = Filters {
            smart: Some(SmartQuery::from_quick(&text, SearchField::Name)),
            ..Filters::default()
        };
        let prefs = InventoryPreferences::default();
        let mut cache = ViewCache::default();
        cache.search(&inv, inv.root, "", &prefs, &filters, 0, None, &facts, facts.agent, 1000);
        assert_eq!(cache.results, quick);
        facts.worn.clear();
        cache.search(&inv, inv.root, "", &prefs, &filters, 0, None, &facts, facts.agent, 1000);
        assert!(cache.results.is_empty());
    }

    #[test]
    fn converted_quoted_name_search_keeps_empty_and_multiword_queries_unmatched() {
        use super::super::smart::SmartQuery;
        let (mut inv, mut facts) = fixture();
        inv.add_items(vec![
            item(20, id(2), "Photo", 100),
            item(21, id(2), "Photo  x", 100),
            item(22, id(2), "Ring", 100),
        ]);
        facts.worn.insert(id(20));
        facts.worn.insert(id(22));
        facts.worn_labels.insert(id(22), "Worn on Left Hand".into());
        let root = inv.root;
        folder(&mut inv, 23, root, -1, "Photo");
        let prefs = InventoryPreferences::default();
        let mut cache = ViewCache::default();
        for text in ["\"photo\"", "\"photo \"", "\"(worn on left hand)\"", "\"\"", "\" \""] {
            let mut quick = search_text(&inv, &facts, SearchField::Name, text);
            if text == "\"photo\"" {
                assert!(!quick.is_empty());
            } else {
                assert!(quick.is_empty(), "{text:?}");
            }
            let filters = Filters {
                smart: Some(SmartQuery::from_quick(text, SearchField::Name)),
                ..Filters::default()
            };
            cache.search(&inv, inv.root, "", &prefs, &filters, 0, None, &facts, facts.agent, 1000);
            let mut advanced = cache.results.clone();
            quick.sort();
            advanced.sort();
            assert_eq!(advanced, quick, "{text:?}");
        }
    }

    #[test]
    fn the_searched_label_names_the_rights_missing_on_the_agents_own_items() {
        // LLItemBridge::getLabelSuffix: " (no copy)", " (no modify)" and
        // " (no transfer)" on the agent's own items only, never on a link.
        let (mut inv, facts) = fixture();
        inv.owner = id(98);
        let mut no_copy = item(30, id(2), "Sofa", 100);
        no_copy.owner = id(98);
        no_copy.owner_mask = rules::MODIFY | rules::TRANSFER;
        let mut no_mod_no_transfer = item(31, id(2), "Lamp", 100);
        no_mod_no_transfer.owner = id(98);
        no_mod_no_transfer.owner_mask = rules::COPY;
        let mut group = item(32, id(2), "Group Sofa", 100);
        group.owner = id(97);
        group.group_owned = true;
        group.owner_mask = rules::MODIFY;
        let mut link = item(33, id(2), "Sofa", 100);
        link.owner = id(98);
        link.asset_type = 24;
        link.asset_id = id(30);
        let mut full = item(34, id(2), "Table", 100);
        full.owner = id(98);
        inv.add_items(vec![no_copy, no_mod_no_transfer, group, link, full]);
        let no_copy_text = aurora_i18n::tr!("inventory-search-no-copy").to_lowercase();
        let no_modify_text = aurora_i18n::tr!("inventory-search-no-modify").to_lowercase();
        let no_transfer_text = aurora_i18n::tr!("inventory-search-no-transfer").to_lowercase();
        for field in [SearchField::Name, SearchField::All] {
            assert_eq!(search_text(&inv, &facts, field, &no_copy_text), [id(30)], "{field:?}");
            assert_eq!(
                search_text(&inv, &facts, field, &format!("lamp+{no_modify_text}+{no_transfer_text}")),
                [id(31)],
                "{field:?}"
            );
            assert!(
                search_text(&inv, &facts, field, &format!("table+{no_copy_text}")).is_empty(),
                "{field:?}"
            );
        }
    }

    #[test]
    fn outfit_readback_replaces_visible_links_across_repeated_attach_detach_cycles() {
        use crate::world::appearance;
        use aurora_net::inventory::FolderContents;

        let (mut inv, _) = fixture();
        let agent = id(99);
        appearance::seed_demo(&mut inv, agent);
        let cof = appearance::cof(&inv).expect("COF");
        let target = id(717);
        let saved = inv.folders[&id(704)].items.clone();
        // An older viewer has already lost these links from the folder's
        // child list, while the visible inventory still indexes their parent.
        let old = inv.folders[&cof]
            .items
            .iter()
            .find_map(|id| inv.items.get(id).filter(|it| it.asset_id == target))
            .expect("worn attachment link")
            .clone();
        for _ in 0..2 {
            let ghost = InvItem {
                id: Uuid::new_v4(),
                ..old.clone()
            };
            inv.items.insert(ghost.id, ghost);
        }
        let mut view = ViewCache::default();
        for worn in [false, true, false, true, false, true] {
            let action = if worn {
                appearance::Action::Add(target)
            } else {
                appearance::Action::Remove(target)
            };
            let (change, _) = appearance::plan(&inv, action, &HashMap::new()).expect("outfit action");
            // Real AIS readback replaces link UUIDs. Do not use demo_replace,
            // which used to delete the old records before applying the reply.
            let items = change
                .links
                .iter()
                .map(|link| InvItem {
                    id: Uuid::new_v4(),
                    parent: cof,
                    name: link.name.clone(),
                    desc: link.desc.clone(),
                    asset_type: if link.folder { 25 } else { 24 },
                    inv_type: link.inv_type,
                    asset_id: link.target,
                    owner: agent,
                    ..Default::default()
                })
                .collect();
            inv.apply(vec![FolderContents {
                folder_id: cof,
                owner_id: agent,
                version: inv.folders[&cof].info.version + 1,
                folders: Vec::new(),
                items,
            }]);
            view.prepare(&inv, Sort::default());
            let rows: Vec<_> = view.children_iter(cof, true, inv.lib_root).collect();
            assert_eq!(
                rows.len(),
                inv.folders[&cof].items.len(),
                "the tree must reflect the current readback"
            );
            assert_eq!(
                rows.iter().filter(|id| inv.items[*id].asset_id == target).count(),
                usize::from(worn)
            );
            assert!(inv.items.contains_key(&target), "keep the inventory original");
            assert_eq!(inv.folders[&id(704)].items, saved, "keep the saved outfit");
            assert!(saved.iter().all(|id| inv.items.contains_key(id)));
        }
    }

    fn fixture() -> (Inventory, Facts) {
        let mut inv = Inventory {
            root: id(1),
            lib_root: id(3),
            owner: id(99),
            ..Default::default()
        };
        for (n, kind, name) in [
            (1, 8, "root"),
            (2, -1, "A personal"),
            (3, 8, "library"),
            (4, 0, "Textures"),
            (5, 14, "Trash"),
            (6, 47, "A outfit"),
        ] {
            let parent = if n == 1 || n == 3 { Uuid::nil() } else { inv.root };
            folder(&mut inv, n, parent, kind, name);
        }
        inv.add_items(vec![
            item(10, id(2), "A older", 100),
            item(11, id(2), "Z newest", 300),
            item(12, id(2), "Unknown date", 0),
        ]);
        let facts = Facts {
            agent: id(99),
            worn: HashSet::new(),
            worn_labels: Default::default(),
            worn_at: Default::default(),
            points: vec![],
            appearance_busy: false,
            active_gestures: Default::default(),
            touchable: Default::default(),
            names: HashMap::new(),
            ..Default::default()
        };
        (inv, facts)
    }
    fn search(inv: &Inventory, facts: &Facts, prefs: &InventoryPreferences, filters: &Filters, tab: usize) -> Vec<Uuid> {
        let mut cache = ViewCache::default();
        cache.search(inv, inv.root, "", prefs, filters, tab, None, facts, facts.agent, 1000);
        cache.results
    }

    /// #5100: the Worn tab's own default leaves the links out, as the Legacy
    /// Viewer's Worn panel (`FILTERLINK_EXCLUDE_LINKS`); choosing Include or
    /// Only shows them, an advanced Link rule finds them, and that default is
    /// not shown as a filter set by the user.
    #[test]
    fn the_worn_tab_leaves_links_out_by_default_and_shows_them_on_request() {
        use super::super::smart::{Field, Node, Rule};
        let (mut inv, mut facts) = fixture();
        let mut link = item(91, id(4), "A older", 100);
        link.asset_type = 24;
        link.asset_id = id(10);
        inv.add_items(vec![link]);
        facts.worn.insert(id(10));
        let prefs = InventoryPreferences::default();
        let worn = Filters::for_tab(WORN_TAB);
        assert_eq!(worn.links, Links::Exclude);
        assert!(!worn.active_in(WORN_TAB), "its own default is no filter there");
        assert!(worn.active_in(0), "the same filters elsewhere are one");
        assert_eq!(prefs.start_filters(WORN_TAB), worn, "a new window starts from it");
        let shown = search(&inv, &facts, &prefs, &worn, WORN_TAB);
        assert!(shown.contains(&id(10)), "the worn item is listed: {shown:?}");
        assert!(!shown.contains(&id(91)), "its link is not: {shown:?}");
        let include = Filters {
            links: Links::Include,
            ..worn.clone()
        };
        assert!(include.active_in(WORN_TAB));
        let shown = search(&inv, &facts, &prefs, &include, WORN_TAB);
        assert!(shown.contains(&id(10)) && shown.contains(&id(91)), "Include shows both: {shown:?}");
        let only = Filters {
            links: Links::Only,
            ..worn.clone()
        };
        let shown = search(&inv, &facts, &prefs, &only, WORN_TAB);
        assert!(
            shown.contains(&id(91)) && !shown.contains(&id(10)),
            "Only shows the link: {shown:?}"
        );
        let link_rule = smart(
            vec![Node::Rule(Rule {
                field: Field::Link,
                ..Rule::default()
            })],
            false,
        );
        let shown = search(&inv, &facts, &prefs, &link_rule, WORN_TAB);
        assert!(shown.contains(&id(91)), "an advanced Link rule finds it: {shown:?}");
        // the other tabs keep including links
        assert_eq!(Filters::for_tab(0), Filters::default());
    }

    /// #5100 review: in advanced mode the Worn tab keeps its links filter,
    /// so an empty query or a name rule leaves the link out as quick search
    /// does, Only keeps just the link, and a Link rule still finds it.
    #[test]
    fn the_worn_tab_leaves_links_out_in_advanced_search_too() {
        use super::super::smart::{Field, Group, Node, Op, Rule, SmartQuery};
        let (mut inv, mut facts) = fixture();
        let mut link = item(91, id(4), "A older", 100);
        link.asset_type = 24;
        link.asset_id = id(10);
        inv.add_items(vec![link]);
        facts.worn.insert(id(10));
        let prefs = InventoryPreferences::default();
        let advanced = |nodes: Vec<Node>, links: Links| Filters {
            smart: Some(SmartQuery {
                root: Group {
                    any: false,
                    not: false,
                    nodes,
                },
            }),
            links,
            ..Filters::for_tab(WORN_TAB)
        };
        let name = || vec![Node::Rule(Rule::text(Field::Name, Op::Contains, "older"))];
        for (what, nodes) in [("an empty query", Vec::new()), ("a name rule", name())] {
            let shown = search(&inv, &facts, &prefs, &advanced(nodes.clone(), Links::Exclude), WORN_TAB);
            assert!(shown.contains(&id(10)), "{what}: the worn item is listed: {shown:?}");
            assert!(!shown.contains(&id(91)), "{what}: its link is not: {shown:?}");
            let shown = search(&inv, &facts, &prefs, &advanced(nodes.clone(), Links::Include), WORN_TAB);
            assert!(
                shown.contains(&id(10)) && shown.contains(&id(91)),
                "{what}: Include shows both: {shown:?}"
            );
            let shown = search(&inv, &facts, &prefs, &advanced(nodes, Links::Only), WORN_TAB);
            assert!(
                shown.contains(&id(91)) && !shown.contains(&id(10)),
                "{what}: Only shows the link: {shown:?}"
            );
        }
        let link_rule = vec![Node::Rule(Rule {
            field: Field::Link,
            ..Rule::default()
        })];
        let shown = search(&inv, &facts, &prefs, &advanced(link_rule, Links::Exclude), WORN_TAB);
        assert!(shown.contains(&id(91)), "a Link rule finds it: {shown:?}");
        // the other tabs' advanced search is unchanged: the rules alone decide
        let shown = search(&inv, &facts, &prefs, &advanced(Vec::new(), Links::Exclude), 0);
        assert!(shown.contains(&id(91)), "the main tab still lists it: {shown:?}");
    }

    /// #5100 review: a Worn tab saved with links included (Keep by default)
    /// keeps them; an untouched one, and settings from before the saved
    /// marker, start without links; Reset there is the tab's own default,
    /// no filter.
    #[test]
    fn the_worn_tab_keeps_links_saved_on_purpose_and_resets_to_its_default() {
        let untouched = InventoryPreferences::default();
        assert_eq!(untouched.start_filters(WORN_TAB).links, Links::Exclude);
        let old: InventoryPreferences = serde_json::from_str(r#"{"tab_filter_defaults":[{},{},{},{}]}"#).expect("settings from before");
        assert_eq!(old.start_filters(WORN_TAB).links, Links::Exclude, "loads as untouched");
        // a slot from before the marker that differs in another field: its
        // Include was only the plain default, so links stay out, the rest kept
        let mut old = InventoryPreferences::default();
        old.tab_filter_defaults[WORN_TAB - 1] = Filters {
            creator: Creator::Me,
            ..Filters::default()
        };
        let start = old.start_filters(WORN_TAB);
        assert_eq!(start.links, Links::Exclude, "an unmarked Include leaves links out");
        assert_eq!(start.creator, Creator::Me, "and its other fields are kept");
        // a choice of Only from then is a real one and stays
        old.tab_filter_defaults[WORN_TAB - 1].links = Links::Only;
        assert_eq!(old.start_filters(WORN_TAB).links, Links::Only);
        // the other tabs start from their slot as it is
        old.tab_filter_defaults[0].creator = Creator::Me;
        assert_eq!(old.start_filters(1), old.tab_filter_defaults[0]);
        let mut kept = InventoryPreferences::default();
        // Keep by default with Include chosen on Worn
        kept.filters_for_mut(WORN_TAB).clone_from(&Filters {
            links: Links::Include,
            ..Filters::for_tab(WORN_TAB)
        });
        assert_eq!(kept.start_filters(WORN_TAB).links, Links::Include, "saved Include is kept");
        let reloaded: InventoryPreferences = serde_json::from_str(&serde_json::to_string(&kept).expect("save")).expect("reload");
        assert_eq!(reloaded.start_filters(WORN_TAB).links, Links::Include, "and survives a reload");
        // Reset (and Clear) give the tab's own defaults: no filter on Worn
        let reset = Filters::for_tab(WORN_TAB);
        assert_eq!(reset.links, Links::Exclude);
        assert!(!reset.active_in(WORN_TAB));
    }

    #[test]
    fn inventory_favorites_do_not_collect_links_to_favorite_originals() {
        for filters in [Filters::default(), smart(Vec::new(), false)] {
            let (mut inv, facts) = fixture();
            let root = inv.root;
            folder(&mut inv, 20, root, -1, "Favorite folder");
            folder(&mut inv, 21, root, 48, "My Outfits");
            folder(&mut inv, 22, id(21), -1, "Outfit");
            inv.folders.get_mut(&id(20)).expect("favorite folder").info.favorite = true;
            inv.items.get_mut(&id(10)).expect("original").favorite = true;
            let mut link = item(13, id(2), "Link", 100);
            link.asset_type = 24;
            link.asset_id = id(10);
            let mut folder_link = item(14, id(2), "Folder link", 100);
            folder_link.asset_type = 25;
            folder_link.asset_id = id(20);
            inv.add_items(vec![link.clone(), folder_link]);
            // Several outfits can refer to one favorite; none is another
            // favorite root merely because its target has a star.
            inv.add_items(
                (100..200)
                    .map(|n| {
                        let mut alias = link.clone();
                        alias.id = id(n);
                        alias.parent = id(22);
                        alias
                    })
                    .collect(),
            );
            let prefs = InventoryPreferences {
                search_outfits: true,
                ..Default::default()
            };
            let results = search(&inv, &facts, &prefs, &filters, 4);
            assert!(results.contains(&id(10)) && results.contains(&id(20)));
            assert!(results.iter().all(|i| !matches!(i.as_u128(), 13 | 14 | 100..=199)));
            assert!(!results.contains(&id(11)));
            assert!(rules::is_favorite(&inv, id(13)), "the link still shows its original's star");
            assert!(rules::is_favorite(&inv, id(14)), "folder-link actions still address the original");

            // Do not simply hide all links: the Legacy Favorites panel reads
            // an explicitly stored flag, even on a link with a stale target.
            inv.items.get_mut(&id(10)).expect("original").favorite = false;
            inv.items.get_mut(&id(13)).expect("link").favorite = true;
            inv.generation += 1;
            let results = search(&inv, &facts, &prefs, &filters, 4);
            assert!(!results.contains(&id(10)));
            assert!(results.contains(&id(13)), "retain an entry's own favorite flag");
            inv.items.get_mut(&id(13)).expect("link").asset_id = id(9999);
            inv.generation += 1;
            assert!(search(&inv, &facts, &prefs, &filters, 4).contains(&id(13)));
        }
    }

    #[test]
    fn favorites_hide_parent_folders_by_default_and_keep_nested_stars_in_place() {
        let (mut inv, facts) = fixture();
        folder(&mut inv, 20, id(2), -1, "Favorite folder");
        folder(&mut inv, 21, id(20), -1, "Inner folder");
        folder(&mut inv, 22, id(21), -1, "Nested favorite folder");
        for n in [20, 22] {
            inv.folders.get_mut(&id(n)).expect("folder").info.favorite = true;
        }
        inv.items.get_mut(&id(10)).expect("standalone favorite").favorite = true;
        let mut nested = item(23, id(21), "Nested favorite item", 100);
        nested.favorite = true;
        let mut own_flag = item(24, id(2), "Explicitly starred link", 100);
        own_flag.asset_type = 24;
        own_flag.asset_id = id(11); // the original is not a favorite
        own_flag.favorite = true;
        let mut broken = own_flag.clone();
        broken.id = id(25);
        broken.asset_id = id(9999);
        let mut alias = own_flag.clone();
        alias.id = id(26);
        alias.asset_id = id(10);
        alias.favorite = false;
        let mut inside = alias.clone();
        inside.id = id(27);
        inside.parent = id(21);
        inv.add_items(vec![nested, own_flag, broken, alias, inside]);

        for filters in [
            Filters::default(),
            Filters {
                always_folders: true,
                ..Default::default()
            },
            smart(Vec::new(), false),
        ] {
            let mut prefs = InventoryPreferences::default();
            let mut cache = ViewCache::default();
            let mut tree = TreeState::default();
            let run = |cache: &mut ViewCache, prefs: &InventoryPreferences| {
                cache.search(&inv, inv.root, "", prefs, &filters, 4, None, &facts, facts.agent, 1000);
            };
            run(&mut cache, &prefs);
            let top: HashSet<_> = cache.result_children[&inv.root].iter().copied().collect();
            assert_eq!(top, HashSet::from([id(10), id(20), id(24), id(25)]));
            tree.prepare(&cache, inv.root, 4, true);
            assert!(!tree.order.contains(&inv.root) && !tree.order.contains(&id(2)));
            for n in [10, 20, 24, 25] {
                assert_eq!(tree.rows.iter().find(|row| row.id == id(n)).expect("root entry").depth, 0);
            }
            for n in [21, 22, 23, 27] {
                assert!(tree.order.contains(&id(n)), "favorite folder retains content {n}");
            }
            assert!(!tree.order.contains(&id(26)), "an original's star does not include its aliases");
            tree.set_open(id(20), 4, false);
            tree.prepare(&cache, inv.root, 4, true);
            assert_eq!(tree.order.iter().copied().collect::<HashSet<_>>(), top);
            assert_eq!(tree.order.len(), top.len(), "closing the folder does not promote nested stars");

            // Changing only the setting must rebuild the same cache, and its
            // serialized value must survive a restart. Other tabs stay trees.
            prefs.favorites_show_parent_folders = true;
            let saved = serde_json::to_string(&prefs).expect("save preferences");
            prefs = serde_json::from_str(&saved).expect("restore preferences");
            run(&mut cache, &prefs);
            tree.prepare(&cache, inv.root, 4, true);
            assert!(tree.order.contains(&inv.root) && tree.order.contains(&id(2)));
            prefs.favorites_show_parent_folders = false;
            run(&mut cache, &prefs);
            tree.prepare(&cache, inv.root, 4, true);
            assert_eq!(tree.order.iter().copied().collect::<HashSet<_>>(), top);
            cache.search(
                &inv,
                inv.root,
                "older",
                &prefs,
                &Filters::default(),
                0,
                None,
                &facts,
                facts.agent,
                1000,
            );
            tree.prepare(&cache, inv.root, 0, true);
            assert!(tree.order.contains(&inv.root) && tree.order.contains(&id(2)));
        }
    }

    #[test]
    fn favorites_keep_a_starred_folder_when_only_its_descendant_matches() {
        use super::super::smart::{Field, Node, Op, Rule};
        let (mut inv, facts) = fixture();
        folder(&mut inv, 20, id(2), -1, "Favorite folder");
        folder(&mut inv, 21, id(20), -1, "Inner folder");
        inv.folders.get_mut(&id(20)).expect("folder").info.favorite = true;
        inv.add_items(vec![item(22, id(21), "Needle", 100)]);
        for (text, filters) in [
            ("needle", Filters::default()),
            ("", smart(vec![Node::Rule(Rule::text(Field::Name, Op::Contains, "needle"))], false)),
        ] {
            let mut cache = ViewCache::default();
            cache.search(
                &inv,
                inv.root,
                text,
                &InventoryPreferences::default(),
                &filters,
                4,
                None,
                &facts,
                facts.agent,
                1000,
            );
            let mut tree = TreeState::default();
            tree.prepare(&cache, inv.root, 4, true);
            assert_eq!(tree.order, [id(20), id(21), id(22)]);
            assert_eq!(tree.rows.iter().map(|row| row.depth).collect::<Vec<_>>(), [0, 1, 2]);
        }
    }

    #[test]
    fn inventory_favorite_folders_show_their_whole_content() {
        let (mut inv, facts) = fixture();
        folder(&mut inv, 20, id(2), -1, "Sub");
        folder(&mut inv, 21, id(20), -1, "Empty");
        inv.add_items(vec![item(22, id(20), "Deep", 100)]);
        let mut link = item(23, id(20), "Link inside favorite folder", 100);
        link.asset_type = 24;
        link.asset_id = id(10);
        inv.add_items(vec![link]);
        inv.folders.get_mut(&id(2)).expect("folder").info.favorite = true;
        let prefs = InventoryPreferences::default();
        let filters = Filters::default();
        let results = search(&inv, &facts, &prefs, &filters, 4);
        for n in [2, 10, 11, 12, 20, 21, 22, 23] {
            assert!(results.contains(&id(n)), "{n} sits in a favorite folder");
        }
        assert!(!results.contains(&id(4)), "a folder outside stays hidden");
        inv.folders.get_mut(&id(2)).expect("folder").info.favorite = false;
        inv.folders.get_mut(&id(20)).expect("folder").info.favorite = true;
        inv.generation += 1;
        let results = search(&inv, &facts, &prefs, &filters, 4);
        assert!(results.contains(&id(22)) && results.contains(&id(21)));
        assert!(
            results.contains(&id(23)),
            "links inside a favorite folder remain part of its content"
        );
        assert!(!results.contains(&id(10)), "the parent of a favorite folder shows only its path");
        let advanced = search(&inv, &facts, &prefs, &smart(Vec::new(), false), 4);
        assert!(advanced.contains(&id(23)), "advanced Favorites search retains folder content too");
        assert!(!advanced.contains(&id(10)));
    }

    #[test]
    fn defaults_keep_system_folders_first_and_items_newest_even_with_library() {
        let (inv, _) = fixture();
        let prefs = InventoryPreferences::default();
        let mut cache = ViewCache::default();
        cache.prepare(&inv, prefs.sort);
        assert_eq!(cache.children(inv.root, &prefs, inv.lib_root), [id(4), id(5), id(6), id(2), id(3)]);
        assert_eq!(cache.children(id(2), &prefs, inv.lib_root), [id(11), id(10), id(12)]);
        let hidden = InventoryPreferences {
            show_library: false,
            ..prefs
        };
        assert!(!cache.children(inv.root, &hidden, inv.lib_root).contains(&id(3)));
    }

    #[test]
    fn picker_order_tracks_every_inventory_sort_and_invalidates_only_on_changes() {
        let ctx = egui::Context::default();
        let (mut inv, _) = fixture();
        let root = inv.root;
        folder(&mut inv, 30, root, -1, "#Aurora");
        folder(&mut inv, 31, id(2), -1, "Folder 10");
        folder(&mut inv, 32, id(2), -1, "folder 2");
        inv.add_items(vec![
            item(13, id(31), "Nested new item", 700),
            item(14, id(2), "Texture 10", 500),
            item(15, id(2), "texture 2", 400),
            item(16, inv.lib_root, "AAA Library", 900),
        ]);
        for by_date in [false, true] {
            for folders_by_name in [false, true] {
                for system_first in [false, true] {
                    let sort = Sort {
                        by_date,
                        folders_by_name,
                        system_first,
                        ..Default::default()
                    };
                    set_picker_sort(&ctx, sort);
                    let order = picker_order(&ctx, &inv);
                    let mut inventory = ViewCache::default();
                    inventory.prepare(&inv, sort);
                    for folder in inv.folders.keys() {
                        let expected: Vec<_> = inventory.children_iter(*folder, true, inv.lib_root).collect();
                        assert_eq!(order.children(*folder), expected, "{sort:?}, {folder}");
                        let mut flat = expected.clone();
                        flat.sort_by_key(|id| order.rank(*id));
                        assert_eq!(flat, expected);
                    }
                    assert_eq!(order.children(root).first(), Some(&id(30)));
                    assert_eq!(order.children(root).last(), Some(&inv.lib_root));
                    assert!(order.rank(id(15)) < order.rank(id(16)), "Library stays after personal items");
                    assert_eq!(order.rank(id(14)) < order.rank(id(15)), by_date);
                    assert!(
                        std::sync::Arc::ptr_eq(&order, &picker_order(&ctx, &inv)),
                        "reuse the cached projection"
                    );
                }
            }
        }
        let before = picker_order(&ctx, &inv);
        inv.add_items(vec![item(10, id(2), "A older", 1000)]);
        let after = picker_order(&ctx, &inv);
        assert!(!std::sync::Arc::ptr_eq(&before, &after));
        assert!(after.rank(id(10)) < after.rank(id(14)));
        assert!(picker_name_cmp("texture 2", "Texture 10").is_lt());
    }

    #[test]
    fn viewer_support_folders_stay_above_system_folders_with_every_sort() {
        let (mut inv, _) = fixture();
        let root = inv.root;
        folder(&mut inv, 30, root, -1, "#Aurora");
        folder(&mut inv, 31, root, -1, "#Firestorm");
        folder(&mut inv, 32, root, -1, "#RLV");
        for by_date in [false, true] {
            for system_first in [false, true] {
                let prefs = InventoryPreferences {
                    sort: Sort {
                        by_date,
                        system_first,
                        folders_by_name: false,
                        ..Default::default()
                    },
                    ..Default::default()
                };
                let mut cache = ViewCache::default();
                cache.prepare(&inv, prefs.sort);
                assert_eq!(&cache.children(root, &prefs, inv.lib_root)[..3], &[id(30), id(31), id(32)]);
            }
        }
    }

    #[test]
    fn changing_sort_and_inventory_invalidates_the_cached_order() {
        let (mut inv, _) = fixture();
        let mut prefs = InventoryPreferences::default();
        let mut cache = ViewCache::default();
        cache.prepare(&inv, prefs.sort);
        prefs.sort.by_date = false;
        cache.prepare(&inv, prefs.sort);
        assert_eq!(cache.children(id(2), &prefs, inv.lib_root), [id(10), id(12), id(11)]);
        prefs.sort.by_date = true;
        inv.add_items(vec![item(10, id(2), "A older", 400)]);
        cache.prepare(&inv, prefs.sort);
        assert_eq!(cache.children(id(2), &prefs, inv.lib_root)[0], id(10));
        inv.remove(&[id(10)]);
        cache.prepare(&inv, prefs.sort);
        assert!(!cache.children(id(2), &prefs, inv.lib_root).contains(&id(10)));
    }

    #[test]
    fn resorting_a_warm_inventory_matches_a_new_index() {
        let (inv, _) = fixture();
        let mut warm = ViewCache::default();
        for column in [
            Some(SortColumn::Count),
            Some(SortColumn::Creator),
            Some(SortColumn::Description),
            None,
        ] {
            let sort = Sort { column, ..Sort::default() };
            warm.prepare(&inv, sort);
            let mut cold = ViewCache::default();
            cold.prepare(&inv, sort);
            assert_eq!(warm.children, cold.children);
            assert_eq!(warm.folder_dates, cold.folder_dates);
        }
    }

    #[test]
    fn each_folder_keeps_its_view_only_when_asked() {
        let (a, b) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut prefs = InventoryPreferences::default();
        prefs.set_view_in(a, ExplorerView::Tiles);
        assert_eq!(
            (prefs.view_in(a), prefs.view_in(b)),
            (ExplorerView::Tiles, ExplorerView::Tiles),
            "one view for all"
        );
        assert!(prefs.folder_views.is_empty());
        prefs.view_per_folder = true;
        prefs.set_view_in(a, ExplorerView::Compact);
        assert_eq!(prefs.view_in(a), ExplorerView::Compact);
        assert_eq!(prefs.view_in(b), ExplorerView::Tiles, "the others keep the common view");
        prefs.view_per_folder = false;
        assert_eq!(
            prefs.view_in(a),
            ExplorerView::Tiles,
            "off: the common view again, the folders' kept"
        );
        prefs.view_per_folder = true;
        for n in 0..(FOLDER_VIEWS as u128 + 20) {
            prefs.set_view_in(Uuid::from_u128(1000 + n), ExplorerView::Gallery);
        }
        assert_eq!(prefs.folder_views.len(), FOLDER_VIEWS, "bounded");
        // the folder just set stays even with the smallest id
        let smallest = Uuid::from_u128(5);
        prefs.set_view_in(smallest, ExplorerView::Compact);
        assert_eq!(prefs.folder_views.len(), FOLDER_VIEWS, "the next one went");
        assert_eq!(prefs.view_in(smallest), ExplorerView::Compact);
        let saved = serde_json::to_string(&prefs).unwrap();
        let back: InventoryPreferences = serde_json::from_str(&saved).unwrap();
        assert_eq!(back.folder_views, prefs.folder_views);
        assert!(back.view_per_folder);
    }

    #[test]
    fn header_clicks_sort_by_a_column_and_reverse_it() {
        let mut sort = Sort::default();
        assert_eq!(
            sort.header(),
            (SortHeader::Date, false),
            "the Legacy Viewer's default, newest first"
        );
        sort.click(SortHeader::Name);
        assert_eq!((sort.by_date, sort.column, sort.descending), (false, None, false));
        sort.click(SortHeader::Name);
        assert_eq!(sort.header(), (SortHeader::Name, true), "a second click reverses");
        sort.click(SortHeader::Column(SortColumn::Kind));
        assert_eq!(
            sort.header(),
            (SortHeader::Column(SortColumn::Kind), false),
            "another column starts ascending"
        );
        sort.click(SortHeader::Date);
        assert_eq!((sort.by_date, sort.column, sort.descending), (true, None, false));
        sort.click(SortHeader::Column(SortColumn::Rights));
        sort.set_by_date(false);
        assert_eq!(sort.header(), (SortHeader::Name, false), "the menus' orders leave the column");
        sort.click(SortHeader::Column(SortColumn::Description));
        sort.descending = true;
        assert_eq!(
            sort.legacy(),
            Sort {
                by_date: false,
                ..Sort::default()
            },
            "selectors keep the Legacy order"
        );
    }

    #[test]
    fn columns_sort_items_and_keep_folders_and_system_folders_in_place() {
        let (mut inv, _) = fixture();
        folder(&mut inv, 7, id(2), -1, "sub");
        let mut notecard = item(13, id(2), "B notecard", 200);
        (notecard.asset_type, notecard.inv_type) = (7, 7);
        notecard.desc = "zebra".into();
        notecard.owner_mask = rules::COPY;
        let mut texture = item(14, id(2), "C texture", 250);
        (texture.asset_type, texture.inv_type) = (0, 0);
        texture.desc = "apple".into();
        inv.add_items(vec![notecard, texture]);
        let children = |sort: Sort| {
            let mut prefs = InventoryPreferences {
                sort,
                ..Default::default()
            };
            prefs.sort = sort;
            let mut cache = ViewCache::default();
            cache.prepare(&inv, sort);
            cache.children(id(2), &prefs, inv.lib_root)
        };
        let by_name = Sort {
            by_date: false,
            ..Sort::default()
        };
        assert_eq!(children(by_name), [id(7), id(10), id(13), id(14), id(12), id(11)]);
        assert_eq!(
            children(Sort {
                descending: true,
                ..by_name
            }),
            [id(7), id(11), id(12), id(14), id(13), id(10)],
            "reversed, the folder stays above the items"
        );
        let mut kinds: Vec<_> = [10, 11, 12, 13, 14]
            .map(|n| (super::super::aurora::rows::kind_name(&inv, id(n)).to_lowercase(), n))
            .into_iter()
            .collect();
        // the same type keeps the names' order
        let name = |n: u128| inv.items[&id(n)].name.to_lowercase();
        kinds.sort_by(|a, b| cmp_folded(&a.0, &b.0).then_with(|| cmp_folded(&name(a.1), &name(b.1))));
        let kind = Sort {
            column: Some(SortColumn::Kind),
            ..by_name
        };
        let expected: Vec<_> = std::iter::once(id(7)).chain(kinds.iter().map(|(_, n)| id(*n))).collect();
        assert_eq!(children(kind), expected);
        let description = Sort {
            column: Some(SortColumn::Description),
            ..by_name
        };
        // no description first, by name, then "apple" and "zebra"
        assert_eq!(children(description), [id(7), id(10), id(12), id(11), id(14), id(13)]);
        let rights = Sort {
            column: Some(SortColumn::Rights),
            ..by_name
        };
        assert_eq!(
            children(rights)[..2],
            [id(7), id(13)],
            "the copy-only notecard holds the fewest rights"
        );
        let root = |sort: Sort| {
            let prefs = InventoryPreferences::default();
            let mut cache = ViewCache::default();
            cache.prepare(&inv, sort);
            cache.children(inv.root, &prefs, inv.lib_root)
        };
        assert_eq!(
            root(Sort { descending: true, ..kind })[0],
            root(kind)[0],
            "the system folders stay first when reversed"
        );
    }

    #[test]
    fn creators_worn_and_counts_sort_with_their_context() {
        let (mut inv, _) = fixture();
        folder(&mut inv, 7, id(2), -1, "full");
        folder(&mut inv, 8, id(2), -1, "empty");
        inv.add_items(vec![item(30, id(7), "inside", 10), item(31, id(7), "inside too", 10)]);
        inv.folders.get_mut(&id(7)).unwrap().items = vec![id(30), id(31)];
        // 10 by Zed, 11 by Amy, 12 by a creator not named yet
        for (n, creator) in [(10, 50), (11, 51), (12, 52)] {
            let mut it = inv.items[&id(n)].clone();
            it.creator = id(creator);
            it.owner = id(99);
            inv.add_items(vec![it]);
        }
        let creators: HashMap<_, _> = [
            ((id(50), id(99)), Some("Zed".to_owned())),
            ((id(51), id(99)), Some("amy".to_owned())),
            ((id(52), id(99)), None),
        ]
        .into();
        let context = SortContext::new(std::sync::Arc::new(creators), [id(11)].into());
        let children = |sort: Sort, context: &SortContext| {
            let prefs = InventoryPreferences::default();
            let mut cache = ViewCache::default();
            cache.set_context(context.clone());
            cache.prepare(&inv, sort);
            cache.children(id(2), &prefs, inv.lib_root)
        };
        let by = |column| Sort {
            by_date: false,
            column: Some(column),
            ..Sort::default()
        };
        assert_eq!(children(by(SortColumn::Creator), &context)[2..], [id(11), id(10), id(12)]);
        assert_eq!(
            children(
                Sort {
                    descending: true,
                    ..by(SortColumn::Creator)
                },
                &context
            )[2..],
            [id(10), id(11), id(12)],
            "a creator not named yet stays last"
        );
        assert_eq!(children(by(SortColumn::Worn), &context)[2], id(11), "the worn item first");
        assert_eq!(
            children(by(SortColumn::Count), &context)[..2],
            [id(8), id(7)],
            "the fuller folder later"
        );
        // a name that arrives sorts again
        let mut cache = ViewCache::default();
        cache.set_context(context.clone());
        cache.prepare(&inv, by(SortColumn::Creator));
        let built = cache.built();
        cache.set_context(context.clone());
        cache.prepare(&inv, by(SortColumn::Creator));
        assert_eq!(cache.built(), built, "the same names keep the order");
        let named: HashMap<_, _> = [((id(52), id(99)), Some("Bea".to_owned()))].into();
        cache.set_context(SortContext::new(std::sync::Arc::new(named), HashSet::new()));
        cache.prepare(&inv, by(SortColumn::Creator));
        assert_ne!(cache.built(), built);
        cache.set_context(SortContext::default());
        let built = cache.built();
        cache.prepare(&inv, by(SortColumn::Kind));
        cache.set_context(context);
        cache.prepare(&inv, by(SortColumn::Kind));
        assert_eq!(cache.built(), built + 1, "a sort that reads no names ignores them");
    }

    #[test]
    fn folder_dates_use_the_newest_nested_descendant() {
        let (mut inv, _) = fixture();
        folder(&mut inv, 7, id(6), -1, "nested");
        inv.add_items(vec![item(13, id(7), "newer nested", 500)]);
        let prefs = InventoryPreferences {
            sort: Sort {
                folders_by_name: false,
                ..Sort::default()
            },
            ..Default::default()
        };
        let mut cache = ViewCache::default();
        cache.prepare(&inv, prefs.sort);
        let root = cache.children(inv.root, &prefs, inv.lib_root);
        assert!(root.iter().position(|n| *n == id(6)) < root.iter().position(|n| *n == id(2)));
        assert!(cmp_folded("folder 2", "folder 10").is_lt());
    }

    #[test]
    fn folder_dates_climb_past_older_branches_and_stop_on_parent_cycles() {
        let (mut inv, _) = fixture();
        // 2 > 7 > 8: an old item deep down, a newer one in 7, the newest in 8.
        folder(&mut inv, 7, id(2), -1, "nested");
        folder(&mut inv, 8, id(7), -1, "deeper");
        inv.add_items(vec![item(13, id(8), "deep", 900), item(14, id(7), "middle", 50)]);
        // 30 <-> 31, a malformed cycle, with an item.
        folder(&mut inv, 30, id(31), -1, "cycle a");
        folder(&mut inv, 31, id(30), -1, "cycle b");
        inv.add_items(vec![item(15, id(30), "in a cycle", 70)]);
        let mut cache = ViewCache::default();
        cache.prepare(&inv, Sort::default());
        let date = |n| cache.entries.get(&id(n)).map(|e| e.date);
        assert_eq!([date(2), date(7), date(8)], [Some(900); 3]);
        assert_eq!(date(1), Some(900), "the root holds the newest of all");
        assert_eq!([date(30), date(31)], [Some(70); 2]);
        assert_eq!(date(4), Some(0), "an empty folder has no date");
    }

    #[test]
    fn scope_sets_follow_parents_like_under_including_cycles() {
        let (mut inv, _) = fixture();
        folder(&mut inv, 7, id(2), -1, "nested");
        folder(&mut inv, 30, id(31), -1, "cycle a");
        folder(&mut inv, 31, id(30), -1, "cycle b");
        let set = within(&inv, &[id(2)]);
        for n in inv.folders.keys() {
            assert_eq!(set.contains(n), rules::under(&inv, *n, id(2)), "{n}");
        }
        assert!(set.contains(&id(7)) && !set.contains(&id(30)));
    }

    #[test]
    fn type_permissions_creator_and_coalesced_filters_use_link_originals() {
        let (mut inv, facts) = fixture();
        let mut original = item(11, id(2), "Z newest", 300);
        original.flags = 0x200000;
        original.owner_mask = rules::COPY;
        inv.add_items(vec![
            original,
            InvItem {
                id: id(14),
                parent: id(2),
                asset_type: 24,
                inv_type: 6,
                asset_id: id(11),
                name: "link".into(),
                ..Default::default()
            },
        ]);
        let prefs = InventoryPreferences::default();
        let mut filters = Filters {
            types: 1 << 6,
            permissions: rules::COPY,
            links: Links::Only,
            creator: Creator::Me,
            coalesced: true,
            ..Default::default()
        };
        assert_eq!(search(&inv, &facts, &prefs, &filters, 0), [id(14)]);
        filters.permissions |= rules::MODIFY;
        assert!(search(&inv, &facts, &prefs, &filters, 0).is_empty());
        filters.permissions = 0;
        filters.creator = Creator::Others;
        assert!(search(&inv, &facts, &prefs, &filters, 0).is_empty());
        filters.creator = Creator::Me;
        filters.types = 1 << 0;
        assert!(search(&inv, &facts, &prefs, &filters, 0).is_empty());
    }

    #[test]
    fn recent_and_age_filters_exclude_unknown_dates_and_use_last_logout() {
        let (inv, facts) = fixture();
        let prefs = InventoryPreferences {
            last_logout: 200,
            ..Default::default()
        };
        assert_eq!(search(&inv, &facts, &prefs, &Filters::default(), 2), [id(11)]);
        let filters = Filters {
            age: Age::Older,
            hours: 0,
            ..Default::default()
        };
        assert_eq!(search(&inv, &facts, &prefs, &filters, 0), [id(11), id(10)]);
    }

    #[test]
    fn recent_period_replaces_the_last_logout() {
        let now = 10 * 86400 + 30;
        let week = InventoryPreferences {
            last_logout: 200,
            recent_hours: 7 * 24,
            ..Default::default()
        };
        assert_eq!(recent_cutoff(&week, now), 3 * 86400);
        let since_logout = InventoryPreferences {
            recent_hours: 0,
            ..week.clone()
        };
        assert_eq!(recent_cutoff(&since_logout, now), 200);
        let first_launch = InventoryPreferences::default();
        assert_eq!(recent_cutoff(&first_launch, now), 9 * 86400);
        // the Recent tab of the search follows the period: both items are
        // within the last hour of the fixture's clock (1000 s)
        let (inv, facts) = fixture();
        let hour = InventoryPreferences { recent_hours: 1, ..week };
        assert_eq!(search(&inv, &facts, &hour, &Filters::default(), 2), [id(11), id(10)]);
    }

    /// A date filter set on the Recent tab replaces its since-logout limit,
    /// as the finder's hours ago replace "Since Logoff" on the Recent Items
    /// panel (LLInventoryFilter::setHoursAgo resets the date range): in the
    /// quick filters and as a Date rule of the advanced search.
    #[test]
    fn a_date_filter_on_the_recent_tab_replaces_the_since_logout_limit() {
        use super::super::smart::{Field, Node, Rule};
        let (inv, facts) = fixture();
        let prefs = InventoryPreferences {
            last_logout: 200,
            ..Default::default()
        };
        assert_eq!(search(&inv, &facts, &prefs, &Filters::default(), 2), [id(11)], "since logout alone");
        let quick = Filters {
            age: Age::Newer,
            hours: 1,
            ..Default::default()
        };
        assert_eq!(
            search(&inv, &facts, &prefs, &quick, 2),
            [id(11), id(10)],
            "quick filter: the last hour"
        );
        let mut rule = Rule::of(Field::Date);
        rule.age = Age::Newer;
        rule.hours = 1;
        assert_eq!(
            search(&inv, &facts, &prefs, &smart(vec![Node::Rule(rule)], false), 2),
            [id(11), id(10)],
            "advanced search: the same Date rule"
        );
        // a rule on another field keeps the Recent tab's limit
        let mut types = Rule::of(Field::Type);
        types.bits = 1 << 6;
        assert_eq!(search(&inv, &facts, &prefs, &smart(vec![Node::Rule(types)], false), 2), [id(11)]);
    }

    #[test]
    fn filtered_items_keep_all_ancestors_without_unrelated_items() {
        let (mut inv, facts) = fixture();
        folder(&mut inv, 7, id(2), -1, "nested textures");
        let mut texture = item(20, id(7), "texture", 500);
        texture.inv_type = 0;
        texture.asset_type = 0;
        inv.add_items(vec![texture]);
        let prefs = InventoryPreferences::default();
        let filters = Filters {
            types: 1,
            ..Default::default()
        };
        let mut view = ViewCache::default();
        view.search(&inv, inv.root, "", &prefs, &filters, 0, None, &facts, facts.agent, 1000);
        let mut tree = TreeState::default();
        tree.prepare(&view, inv.root, 0, true);
        assert_eq!(view.results, [id(20)]);
        assert_eq!(tree.order, [id(1), id(2), id(7), id(20)]);
        assert_eq!(tree.rows.last().unwrap().depth, 3);
        tree.set_all(&view, inv.root, 0, false);
        tree.prepare(&view, inv.root, 0, true);
        assert_eq!(tree.order, [id(1), id(2)]);
        tree.toggle(id(2), 0);
        tree.prepare(&view, inv.root, 0, true);
        assert_eq!(tree.order, [id(1), id(2), id(7)]);
        tree.reveal(&inv, id(20), 0);
        tree.prepare(&view, inv.root, 0, true);
        assert!(tree.order.contains(&id(20)));
        tree.prepare(&view, id(2), 0, false);
        assert_eq!(tree.order, [id(7), id(20)]);
    }

    #[test]
    fn recent_and_worn_use_real_folders_and_separate_collapse_states() {
        let (mut inv, mut facts) = fixture();
        let mut prefs = InventoryPreferences {
            last_logout: 200,
            ..Default::default()
        };
        let mut view = ViewCache::default();
        let mut tree = TreeState::default();
        view.search(&inv, inv.root, "", &prefs, &Filters::default(), 2, None, &facts, facts.agent, 1000);
        tree.prepare(&view, inv.root, 2, true);
        assert_eq!(tree.order, [id(1), id(2), id(11)]);
        tree.toggle(id(2), 2);
        tree.prepare(&view, inv.root, 2, true);
        assert_eq!(tree.order, [id(1), id(2)]);
        inv.generation += 1;
        view.search(&inv, inv.root, "", &prefs, &Filters::default(), 2, None, &facts, facts.agent, 1000);
        tree.prepare(&view, inv.root, 2, true);
        assert_eq!(tree.order, [id(1), id(2)], "a Recent refresh keeps the user's collapse");
        facts.worn.insert(id(10));
        view.search(&inv, inv.root, "", &prefs, &Filters::default(), 3, None, &facts, facts.agent, 1000);
        tree.prepare(&view, inv.root, 3, true);
        assert_eq!(tree.order, [id(1), id(2), id(10)]);
        assert!(!tree.rows.last().unwrap().folder);

        inv.items.get_mut(&id(11)).expect("favorite item").favorite = true;
        inv.generation += 1;
        view.search(&inv, inv.root, "", &prefs, &Filters::default(), 4, None, &facts, facts.agent, 1000);
        tree.prepare(&view, inv.root, 4, true);
        assert_eq!(tree.order, [id(11)], "Favorites hides the parents by default");
        prefs.favorites_show_parent_folders = true;
        view.search(&inv, inv.root, "", &prefs, &Filters::default(), 4, None, &facts, facts.agent, 1000);
        tree.prepare(&view, inv.root, 4, true);
        assert_eq!(
            tree.order,
            [id(1), id(2), id(11)],
            "the parent-folder option restores the favorite item's ancestors"
        );
        tree.toggle(id(2), 4);
        tree.prepare(&view, inv.root, 4, true);
        assert_eq!(tree.order, [id(1), id(2)]);
        inv.generation += 1;
        view.search(&inv, inv.root, "", &prefs, &Filters::default(), 4, None, &facts, facts.agent, 1000);
        tree.prepare(&view, inv.root, 4, true);
        assert_eq!(tree.order, [id(1), id(2)], "a Favorites refresh keeps the user's collapse");
    }

    /// Recent with Always show folders (#2853): every folder is listed, only
    /// those holding a recent item open, as LLOpenFilteredFolders leaves them.
    #[test]
    fn always_show_folders_opens_only_the_folders_of_the_matches() {
        let (mut inv, facts) = fixture();
        folder(&mut inv, 7, id(4), -1, "Inner");
        let prefs = InventoryPreferences {
            last_logout: 200,
            ..Default::default()
        };
        let filters = Filters {
            always_folders: true,
            ..Default::default()
        };
        let mut view = ViewCache::default();
        let mut tree = TreeState::default();
        let open = |tree: &TreeState, n: u128| tree.rows.iter().find(|row| row.id == id(n)).map(|row| row.open);
        view.search(&inv, inv.root, "", &prefs, &filters, 2, None, &facts, facts.agent, 1000);
        tree.prepare(&view, inv.root, 2, true);
        assert_eq!(open(&tree, 2), Some(true), "the folder of the recent item");
        assert!(tree.order.contains(&id(11)));
        assert_eq!(open(&tree, 4), Some(false), "a folder without recent items is listed closed");
        assert_eq!(open(&tree, 7), None, "its folders wait for it to open");

        // a recent item lands in it: it opens; its own empty folder stays closed
        inv.add_items(vec![item(13, id(4), "New gift", 900)]);
        view.search(&inv, inv.root, "", &prefs, &filters, 2, None, &facts, facts.agent, 1000);
        tree.prepare(&view, inv.root, 2, true);
        assert_eq!(open(&tree, 4), Some(true));
        assert!(tree.order.contains(&id(13)));
        assert_eq!(open(&tree, 7), Some(false));

        // what the user closes stays closed through a refresh
        tree.toggle(id(2), 2);
        inv.generation += 1;
        view.search(&inv, inv.root, "", &prefs, &filters, 2, None, &facts, facts.agent, 1000);
        tree.prepare(&view, inv.root, 2, true);
        assert_eq!(open(&tree, 2), Some(false));
        // Expand all opens everything but Inner: nothing is under it, so it
        // has no caret and stays shut (`rows::branches`)
        tree.set_all(&view, inv.root, 2, true);
        tree.prepare(&view, inv.root, 2, true);
        assert_eq!((open(&tree, 2), open(&tree, 7)), (Some(true), Some(false)));
        assert!(tree.folds(id(2)) && !tree.folds(id(7)));

        // without the option, nothing changes: only the folders of the matches
        let mut view = ViewCache::default();
        let mut tree = TreeState::default();
        view.search(&inv, inv.root, "", &prefs, &Filters::default(), 2, None, &facts, facts.agent, 1000);
        tree.prepare(&view, inv.root, 2, true);
        assert!(tree.rows.iter().all(|row| !row.folder || row.open));
        assert_eq!(open(&tree, 7), None);
    }

    #[test]
    fn scopes_exclude_trash_library_and_outfit_links_and_limit_folder_search() {
        let (mut inv, mut facts) = fixture();
        let root = inv.root;
        folder(&mut inv, 8, root, 48, "Outfits");
        inv.add_items(vec![
            item(15, id(5), "trash", 500),
            item(16, id(3), "library", 600),
            item(17, id(8), "outfit link", 700),
        ]);
        let prefs = InventoryPreferences {
            search_library: false,
            search_outfits: false,
            ..Default::default()
        };
        let filters = Filters {
            types: 1 << 6,
            ..Default::default()
        };
        assert_eq!(search(&inv, &facts, &prefs, &filters, 0), [id(11), id(10), id(12)]);
        let mut cache = ViewCache::default();
        cache.search(
            &inv,
            id(2),
            "",
            &InventoryPreferences::default(),
            &filters,
            0,
            None,
            &facts,
            facts.agent,
            1000,
        );
        assert_eq!(cache.results, [id(11), id(10), id(12)]);
        facts.worn.extend([id(11), id(17)]);
        assert_eq!(
            search(&inv, &facts, &InventoryPreferences::default(), &Filters::default(), 3),
            [id(11)]
        );
    }

    #[test]
    fn search_fields_tokens_and_name_arrival_invalidate_results() {
        let (mut inv, mut facts) = fixture();
        let mut original = inv.items[&id(11)].clone();
        original.desc = "a violet jacket".into();
        inv.add_items(vec![original]);
        let mut prefs = InventoryPreferences {
            search_field: SearchField::Description,
            ..Default::default()
        };
        let mut cache = ViewCache::default();
        cache.search(
            &inv,
            inv.root,
            "violet+jacket",
            &prefs,
            &Filters::default(),
            0,
            None,
            &facts,
            facts.agent,
            1000,
        );
        assert_eq!(cache.results, [id(11)]);
        prefs.search_field = SearchField::Creator;
        cache.search(
            &inv,
            inv.root,
            "alice",
            &prefs,
            &Filters::default(),
            0,
            None,
            &facts,
            facts.agent,
            1000,
        );
        assert!(cache.results.is_empty());
        facts.names.insert(id(99), "Alice Doe".into());
        cache.search(
            &inv,
            inv.root,
            "alice",
            &prefs,
            &Filters::default(),
            0,
            None,
            &facts,
            facts.agent,
            1000,
        );
        assert_eq!(cache.results, [id(11), id(10), id(12)]);
        for field in [SearchField::Uuid, SearchField::All] {
            prefs.search_field = field;
            cache.search(
                &inv,
                inv.root,
                &id(2).to_string(),
                &prefs,
                &Filters::default(),
                0,
                None,
                &facts,
                facts.agent,
                1000,
            );
            assert_eq!(cache.results, [id(2)]);
        }
        let filters = Filters {
            always_folders: true,
            types: 0,
            ..Default::default()
        };
        for tab in [2, 3] {
            assert!(search(&inv, &facts, &prefs, &filters, tab).contains(&id(2)));
        }
        assert!(!search(&inv, &facts, &prefs, &filters, 4).contains(&id(2)));
        prefs.favorites_show_parent_folders = true;
        assert!(search(&inv, &facts, &prefs, &filters, 4).contains(&id(2)));
        assert!(matches_text("a coat", "\"coat\"", false));
        assert!(!matches_text("a raincoat", "\"coat\"", false));
    }

    #[test]
    fn every_match_is_available_beyond_the_old_500_result_limit() {
        let (mut inv, facts) = fixture();
        inv.add_items((100..1600).map(|n| item(n, id(2), "matching item", n as i64)).collect());
        let mut cache = ViewCache::default();
        cache.search(
            &inv,
            inv.root,
            "matching",
            &InventoryPreferences::default(),
            &Filters::default(),
            0,
            None,
            &facts,
            facts.agent,
            2000,
        );
        assert_eq!(cache.results.len(), 1500);
        assert_eq!(cache.results.first(), Some(&id(1599)));
        assert_eq!(cache.results.last(), Some(&id(100)));
    }

    #[test]
    fn old_preferences_keep_protected_and_upload_folders_and_get_new_defaults() {
        let prefs: InventoryPreferences =
            serde_json::from_str(r#"{"protected":["00000000-0000-0000-0000-000000000002"]}"#).expect("old preferences");
        assert!(prefs.protected.contains(&id(2)));
        assert_eq!(prefs.sort, Sort::default());
        assert_eq!(
            prefs.recent_sort,
            Sort {
                folders_by_name: false,
                system_first: false,
                ..Sort::default()
            }
        );
        assert!(prefs.received_sort.by_date);
        assert!(!prefs.received_sort.folders_by_name);
        assert!(prefs.received_sort.system_first);
        assert!(prefs.show_details, "the details stay shown until hidden");
        assert!(
            !prefs.favorites_show_parent_folders,
            "old preferences get the flat Favorites default"
        );
        let changed = InventoryPreferences {
            sort: Sort {
                by_date: false,
                system_first: false,
                folders_by_name: false,
                ..Default::default()
            },
            received_sort: Sort {
                by_date: true,
                folders_by_name: true,
                system_first: false,
                ..Default::default()
            },
            filter_defaults: Filters {
                links: Links::Exclude,
                age: Age::Newer,
                hours: 48,
                ..Default::default()
            },
            show_details: false,
            dual_panel: true,
            ..prefs
        };
        let json = serde_json::to_string(&changed).expect("serialize preferences");
        assert_eq!(
            serde_json::from_str::<InventoryPreferences>(&json).expect("reload preferences"),
            changed
        );
    }

    #[test]
    fn received_sort_migration_preserves_the_saved_main_inventory_order() {
        let prefs: InventoryPreferences = serde_json::from_str(r#"{"sort":{"by_date":false,"folders_by_name":true,"system_first":false}}"#)
            .expect("existing preferences");
        assert_eq!(
            prefs.sort,
            Sort {
                by_date: false,
                folders_by_name: true,
                system_first: false,
                ..Default::default()
            }
        );
        assert_eq!(
            prefs.received_sort,
            Sort {
                by_date: true,
                folders_by_name: false,
                system_first: true,
                ..Default::default()
            }
        );
    }

    #[test]
    fn inventory_tab_filter_defaults_migrate_and_survive_reload() {
        let mut prefs: InventoryPreferences =
            serde_json::from_str(r#"{"filter_defaults":{"links":"Exclude","hours":48}}"#).expect("existing preferences");
        assert_eq!(prefs.filter_defaults.links, Links::Exclude);
        for tab in 1..5 {
            assert_eq!(
                prefs.filters_for(tab),
                &Filters::default(),
                "old shared defaults stay in the main tab"
            );
            let filters = prefs.filters_for_mut(tab);
            filters.types = 1 << tab;
            filters.hours = tab as u32 * 24;
            filters.age = Age::Newer;
        }
        let restored: InventoryPreferences = serde_json::from_str(&serde_json::to_string(&prefs).expect("save")).expect("reload");
        assert_eq!(restored, prefs);
        assert_eq!(restored.filter_defaults.links, Links::Exclude);
        assert_eq!(restored.filter_defaults.hours, 48);
        for tab in 1..5 {
            assert_eq!(restored.filters_for(tab).types, 1 << tab);
            assert_eq!(restored.filters_for(tab).hours, tab as u32 * 24);
        }
    }

    fn recent_tree_order(inv: &Inventory, facts: &Facts, prefs: &InventoryPreferences) -> Vec<Uuid> {
        let mut view = ViewCache::default();
        view.search(inv, inv.root, "", prefs, &Filters::default(), 2, None, facts, facts.agent, 1000);
        let mut tree = TreeState::default();
        tree.prepare(&view, inv.root, 2, true);
        tree.order
    }

    #[test]
    fn recent_ranks_root_folders_by_their_newest_item_unless_system_first_is_chosen() {
        let (mut inv, facts) = fixture();
        let root = inv.root;
        folder(&mut inv, 20, root, -1, "Store delivery");
        inv.add_items(vec![item(30, id(4), "Old texture", 200), item(31, id(20), "New box", 600)]);
        let mut prefs = InventoryPreferences {
            last_logout: 1,
            ..Default::default()
        };
        let root_order = |inv: &Inventory, prefs: &InventoryPreferences| {
            recent_tree_order(inv, &facts, prefs)
                .into_iter()
                .filter(|entry| [id(4), id(20)].contains(entry))
                .collect::<Vec<_>>()
        };
        assert_eq!(root_order(&inv, &prefs), [id(20), id(4)], "newer ordinary folder first");
        prefs.recent_sort.system_first = true;
        assert_eq!(root_order(&inv, &prefs), [id(4), id(20)], "explicit system grouping still works");
        prefs.recent_sort.system_first = false;
        inv.add_items(vec![item(32, id(4), "Newest texture", 800)]);
        assert_eq!(root_order(&inv, &prefs), [id(4), id(20)], "system folders also compete by date");
    }

    #[test]
    fn recent_keeps_support_folders_first_and_trash_last_even_with_newer_contents() {
        let (mut inv, facts) = fixture();
        let root = inv.root;
        folder(&mut inv, 20, root, -1, "Store delivery");
        folder(&mut inv, 21, root, -1, "#Aurora");
        folder(&mut inv, 22, root, -1, "#RLV");
        inv.add_items(vec![
            item(30, id(4), "Old texture", 200),
            item(31, id(20), "New box", 600),
            item(32, id(5), "Newest discarded box", 900),
            item(33, id(21), "Support item", 100),
            item(34, id(22), "Shared item", 100),
        ]);
        let prefs = InventoryPreferences {
            last_logout: 1,
            search_trash: true,
            ..Default::default()
        };
        let order: Vec<_> = recent_tree_order(&inv, &facts, &prefs)
            .into_iter()
            .filter(|entry| [id(4), id(5), id(20), id(21), id(22)].contains(entry))
            .collect();
        assert_eq!(order, [id(21), id(22), id(20), id(4), id(5)]);
    }

    #[test]
    fn recent_sort_is_independent_and_survives_reload() {
        let mut prefs: InventoryPreferences =
            serde_json::from_str(r#"{"sort":{"by_date":false,"folders_by_name":false,"system_first":false}}"#).expect("old preferences");
        assert_eq!(
            prefs.recent_sort,
            Sort {
                folders_by_name: false,
                system_first: false,
                ..Sort::default()
            }
        );
        let main = prefs.sort;
        let received = prefs.received_sort;
        *prefs.sort_for_mut(2) = Sort {
            by_date: false,
            folders_by_name: true,
            system_first: false,
            ..Default::default()
        };
        let saved = serde_json::to_string(&prefs).expect("save");
        let restored: InventoryPreferences = serde_json::from_str(&saved).expect("reload");
        assert_eq!(restored, prefs);
        assert_eq!(restored.sort_for(2), prefs.recent_sort);
        assert_eq!(restored.sort, main);
        assert_eq!(restored.received_sort, received);
    }

    #[test]
    fn recent_sort_refreshes_results_without_changing_other_views() {
        let (inv, facts) = fixture();
        let mut prefs = InventoryPreferences {
            last_logout: 1,
            ..Default::default()
        };
        let mut cache = ViewCache::default();
        let run = |cache: &mut ViewCache, prefs: &InventoryPreferences, tab| {
            cache.search(&inv, inv.root, "", prefs, &Filters::default(), tab, None, &facts, facts.agent, 1000);
            cache
                .results
                .iter()
                .copied()
                .filter(|id| [self::id(10), self::id(11)].contains(id))
                .collect::<Vec<_>>()
        };
        assert_eq!(run(&mut cache, &prefs, 2), [id(11), id(10)]);
        prefs.recent_sort.by_date = false;
        assert_eq!(run(&mut cache, &prefs, 2), [id(10), id(11)]);
        assert_eq!(run(&mut cache, &prefs, 0), [id(11), id(10)]);
        let built = cache.built;
        prefs.recent_sort.system_first = !prefs.recent_sort.system_first;
        assert_eq!(run(&mut cache, &prefs, 0), [id(11), id(10)]);
        assert_eq!(cache.built, built, "Recent changes do not rebuild All");
        assert_eq!(run(&mut cache, &prefs, 2), [id(10), id(11)]);
        let built = cache.built;
        prefs.sort.by_date = false;
        prefs.received_sort.by_date = false;
        assert_eq!(run(&mut cache, &prefs, 2), [id(10), id(11)]);
        assert_eq!(cache.built, built, "other tabs do not rebuild Recent");
    }

    #[test]
    fn received_sort_uses_its_own_folder_dates_and_cache_invalidation() {
        let (mut inv, facts) = fixture();
        let root = inv.root;
        folder(&mut inv, 20, root, 50, "Marketplace");
        folder(&mut inv, 21, id(20), -1, "A older delivery");
        folder(&mut inv, 22, id(20), -1, "Z newer delivery");
        inv.add_items(vec![item(23, id(21), "A gift", 100), item(24, id(22), "Z gift", 300)]);
        let mut prefs = InventoryPreferences::default();
        let mut cache = ViewCache::default();
        let run = |cache: &mut ViewCache, prefs: &InventoryPreferences, tab| {
            cache.search(&inv, root, "", prefs, &Filters::default(), tab, None, &facts, facts.agent, 1000);
            cache
                .results
                .iter()
                .copied()
                .filter(|entry| [id(21), id(22)].contains(entry))
                .collect::<Vec<_>>()
        };
        assert_eq!(run(&mut cache, &prefs, 0), [id(21), id(22)]);
        assert_eq!(run(&mut cache, &prefs, super::super::RECEIVED_TAB), [id(22), id(21)]);
        let built = cache.built;
        prefs.sort.by_date = false;
        prefs.sort.system_first = false;
        assert_eq!(run(&mut cache, &prefs, super::super::RECEIVED_TAB), [id(22), id(21)]);
        assert_eq!(cache.built, built, "main-inventory changes do not rebuild Received");
        prefs.received_sort.folders_by_name = true;
        assert_eq!(run(&mut cache, &prefs, super::super::RECEIVED_TAB), [id(21), id(22)]);
        assert_ne!(cache.built, built, "Received changes refresh the cached order");
        assert_eq!(run(&mut cache, &prefs, 0), [id(21), id(22)]);
        let built = cache.built;
        prefs.received_sort.by_date = false;
        prefs.received_sort.system_first = false;
        assert_eq!(run(&mut cache, &prefs, 0), [id(21), id(22)]);
        assert_eq!(cache.built, built, "Received changes do not rebuild the main inventory");
    }

    #[test]
    fn received_sort_demo_reverses_real_purchase_folders_when_the_option_changes() {
        let (mut inv, facts) = fixture();
        crate::world::inventory::demo::seed_received_sort(&mut inv, facts.agent);
        let inbox = rules::system(&inv, 50).expect("demo inbox");
        let mut cache = ViewCache::default();
        let mut prefs = InventoryPreferences::default();
        for folders_by_name in [false, true, false] {
            prefs.received_sort.folders_by_name = folders_by_name;
            cache.search(
                &inv,
                inv.root,
                "",
                &prefs,
                &Filters::default(),
                super::super::RECEIVED_TAB,
                None,
                &facts,
                facts.agent,
                now(),
            );
            let expected = if folders_by_name {
                [id(8_300_001), id(8_300_010), id(8_300_020)]
            } else {
                [id(8_300_020), id(8_300_010), id(8_300_001)]
            };
            assert_eq!(cache.result_children[&inbox], expected, "the actual demo must visibly change order");
            assert_eq!(cache.result_children[&inv.root][0], inbox, "Marketplace stays above sender folders");
            assert!(expected.iter().all(|id| cache.folder_date(*id) > 0));
        }
    }

    fn smart(nodes: Vec<super::super::smart::Node>, any: bool) -> Filters {
        use super::super::smart::{Group, SmartQuery};
        Filters {
            smart: Some(SmartQuery {
                root: Group { any, not: false, nodes },
            }),
            ..Filters::default()
        }
    }

    #[test]
    fn advanced_search_matches_quick_search_for_a_single_and() {
        use super::super::smart::{Field, Node, Rule, SmartQuery};
        let (inv, facts) = fixture();
        let prefs = InventoryPreferences::default();
        for text in ["older", "a", "date", "zz"] {
            let mut cache = ViewCache::default();
            cache.search(
                &inv,
                inv.root,
                text,
                &prefs,
                &Filters::default(),
                0,
                None,
                &facts,
                facts.agent,
                1000,
            );
            let quick = cache.results.clone();
            let filters = Filters {
                smart: Some(SmartQuery::from_quick(text, SearchField::Name)),
                ..Filters::default()
            };
            assert_eq!(search(&inv, &facts, &prefs, &filters, 0), quick, "{text}");
        }
        // The legacy type filter, as a rule.
        let mut types = Rule::of(Field::Type);
        types.bits = 1 << 6;
        let legacy = Filters {
            types: 1 << 6,
            ..Filters::default()
        };
        assert_eq!(
            search(&inv, &facts, &prefs, &smart(vec![Node::Rule(types)], false), 0),
            search(&inv, &facts, &prefs, &legacy, 0)
        );
    }

    #[test]
    fn advanced_search_ors_across_fields_and_negates() {
        use super::super::smart::{Field, Node, Op, Rule};
        let (mut inv, facts) = fixture();
        let mut gesture = item(13, id(2), "Wave", 200);
        gesture.inv_type = 20;
        gesture.asset_type = 21;
        inv.add_items(vec![gesture]);
        let prefs = InventoryPreferences::default();
        let mut gestures = Rule::of(Field::Type);
        gestures.bits = 1 << 20;
        let either = smart(
            vec![
                Node::Rule(gestures.clone()),
                Node::Rule(Rule::text(Field::Name, Op::StartsWith, "z ")),
            ],
            true,
        );
        let results = search(&inv, &facts, &prefs, &either, 0);
        assert!(results.contains(&id(13)) && results.contains(&id(11)));
        assert!(!results.contains(&id(10)) && !results.contains(&id(2)), "{results:?}");
        gestures.not = true;
        let not_gesture = search(&inv, &facts, &prefs, &smart(vec![Node::Rule(gestures)], false), 0);
        assert!(!not_gesture.contains(&id(13)) && not_gesture.contains(&id(10)));
        assert!(!not_gesture.contains(&id(2)), "folders do not match item-only rules");
        let in_folder = smart(vec![Node::Rule(Rule::text(Field::Folder, Op::Is, "personal"))], false);
        let results = search(&inv, &facts, &prefs, &in_folder, 0);
        assert!(results.contains(&id(10)) && results.contains(&id(13)));
    }

    #[test]
    fn advanced_search_refreshes_when_rules_or_creator_names_change() {
        use super::super::smart::{Field, Node, Op, Rule};
        let (inv, mut facts) = fixture();
        let prefs = InventoryPreferences::default();
        let mut cache = ViewCache::default();
        let mut run = |filters: &Filters, facts: &Facts| {
            cache.search(&inv, inv.root, "", &prefs, filters, 0, None, facts, facts.agent, 1000);
            cache.results.clone()
        };
        let by_alice = smart(vec![Node::Rule(Rule::text(Field::Creator, Op::Contains, "alice"))], false);
        assert!(run(&by_alice, &facts).is_empty());
        facts.names.insert(id(99), "Alice Doe".into());
        assert!(run(&by_alice, &facts).contains(&id(10)), "a name arriving refreshes the results");
        let by_bob = smart(vec![Node::Rule(Rule::text(Field::Creator, Op::Contains, "bob"))], false);
        assert!(run(&by_bob, &facts).is_empty(), "a changed rule refreshes the results");
    }

    /// The order, the folders' lists and dates, and a search, as a cache
    /// built from scratch has them.
    fn assert_same_view(warm: &mut ViewCache, inv: &Inventory, sort: Sort, facts: &Facts, step: usize) {
        let mut cold = ViewCache::default();
        cold.prepare(inv, sort);
        assert_eq!(warm.order, cold.order, "order after step {step} ({sort:?})");
        let lists = |cache: &ViewCache| -> std::collections::BTreeMap<Uuid, Vec<Uuid>> {
            cache
                .children
                .iter()
                .filter(|(_, list)| !list.is_empty())
                .map(|(parent, list)| (*parent, list.clone()))
                .collect()
        };
        assert_eq!(lists(warm), lists(&cold), "lists after step {step}");
        for id in inv.folders.keys() {
            assert_eq!(warm.folder_date(*id), cold.folder_date(*id), "date of {id} after step {step}");
        }
        for id in &cold.order {
            let (a, b) = (&warm.entries[id], &cold.entries[id]);
            assert_eq!(
                (&a.name, &a.stored, &a.desc, a.date, a.parent, a.trash, a.outfit, a.library, a.group),
                (&b.name, &b.stored, &b.desc, b.date, b.parent, b.trash, b.outfit, b.library, b.group),
                "entry {id} after step {step}"
            );
        }
        let prefs = InventoryPreferences {
            sort,
            recent_sort: sort,
            ..Default::default()
        };
        for (text, tab) in [("", 2), ("b", 0), ("", 4)] {
            warm.search(
                inv,
                inv.root,
                text,
                &prefs,
                &Filters::default(),
                tab,
                None,
                facts,
                facts.agent,
                1000,
            );
            cold.search(
                inv,
                inv.root,
                text,
                &prefs,
                &Filters::default(),
                tab,
                None,
                facts,
                facts.agent,
                1000,
            );
            assert_eq!(warm.results, cold.results, "search {text:?} on tab {tab} after step {step}");
            let results = |cache: &ViewCache| -> std::collections::BTreeMap<Uuid, Vec<Uuid>> {
                cache.result_children.iter().map(|(k, v)| (*k, v.clone())).collect()
            };
            assert_eq!(results(warm), results(&cold), "result tree {text:?} on tab {tab} after step {step}");
        }
    }

    #[test]
    fn following_changes_matches_a_view_built_again() {
        let sorts = [
            Sort::default(),
            Sort {
                by_date: false,
                ..Sort::default()
            },
            Sort {
                folders_by_name: false,
                system_first: false,
                ..Sort::default()
            },
            Sort {
                folders_by_name: false,
                descending: true,
                ..Sort::default()
            },
            Sort {
                column: Some(SortColumn::Description),
                ..Sort::default()
            },
        ];
        for sort in sorts {
            let (mut inv, facts) = fixture();
            for n in 20..32 {
                let parent = if n < 24 { inv.root } else { id(20 + (n % 4)) };
                folder(&mut inv, n, parent, -1, &format!("folder {}", n % 5));
            }
            inv.add_items(
                (100..400)
                    .map(|n| item(n, id(20 + n % 12), &format!("b item {}", n % 37), (n as i64 * 7919) % 1000))
                    .collect(),
            );
            inv.generation += 1;
            let mut warm = ViewCache::default();
            warm.prepare(&inv, sort);
            // a small generator: the same steps every run
            let mut seed = 0x2545_f491_u64;
            let mut next = |m: u64| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed % m
            };
            let mut fresh = 1_000_u128;
            let mut created: Vec<Uuid> = Vec::new();
            for step in 0..240 {
                let target = id(100 + u128::from(next(300)));
                // the Trash and an outfit folder too: their entries change scope
                let folder_id = match next(14) {
                    12 => id(5),
                    13 => id(6),
                    k => id(20 + u128::from(k)),
                };
                match next(10) {
                    // a worn attachment's link, then its removal (one AIS reply each)
                    0 => {
                        let mut link = item(fresh, folder_id, "b link", i64::try_from(next(1000)).unwrap_or(0));
                        link.asset_type = 24;
                        link.asset_id = target;
                        inv.remove(&[]);
                        inv.add_items(vec![link]);
                        fresh += 1;
                    }
                    1 => inv.remove(&[target]),
                    2 => {
                        if let Some(it) = inv.items.get_mut(&target) {
                            it.name = format!("b renamed {}", next(50));
                        }
                    }
                    3 => {
                        if let Some(it) = inv.items.get_mut(&target) {
                            it.parent = folder_id;
                        }
                    }
                    4 => {
                        if let Some(it) = inv.items.get_mut(&target) {
                            it.created_at = i64::try_from(next(2000)).unwrap_or(0);
                            it.desc = format!("Desc {}", next(9));
                        }
                    }
                    5 => {
                        // a folder renamed or starred
                        if let Some(f) = inv.folders.get_mut(&folder_id) {
                            if next(2) == 0 {
                                f.info.name = format!("folder {}", next(7));
                            } else {
                                f.info.favorite = !f.info.favorite;
                            }
                        }
                    }
                    6 => {
                        // many records at once (a folder's readback)
                        let items = (0..40)
                            .map(|k| {
                                fresh += 1;
                                item(fresh, id(20 + (k % 12)), "b batch", i64::try_from(next(1000)).unwrap_or(0))
                            })
                            .collect();
                        inv.add_items(items);
                    }
                    7 => {
                        // a delivery: a new folder, a subfolder in it and
                        // their items, in one reply (in the Trash or an
                        // outfit folder too)
                        fresh += 1;
                        let top = fresh;
                        folder(&mut inv, top, folder_id, -1, &format!("box {}", next(5)));
                        fresh += 1;
                        let sub = fresh;
                        folder(&mut inv, sub, id(top), -1, "contents");
                        created.push(id(top));
                        let items = (0..3)
                            .map(|k| {
                                fresh += 1;
                                let parent = if k == 0 { id(top) } else { id(sub) };
                                item(fresh, parent, "b boxed", i64::try_from(next(3000)).unwrap_or(0))
                            })
                            .collect();
                        inv.add_items(items);
                    }
                    8 if !created.is_empty() => {
                        // a folder deleted with what it holds
                        let gone = created.swap_remove(usize::try_from(next(created.len() as u64)).unwrap_or(0));
                        inv.remove(&[gone]);
                    }
                    _ => {}
                }
                inv.generation += 1;
                warm.prepare(&inv, sort);
                assert_same_view(&mut warm, &inv, sort, &facts, step);
            }
        }
    }

    /// `All` in `Calling Cards/Friends` is shown translated; renaming
    /// `Friends` changes the label of `All` below it, so the followed view
    /// must refresh it too. The interface language belongs to the whole
    /// process, so this test runs again, alone, in a test process of its own.
    #[test]
    fn renaming_a_folder_refreshes_the_labels_that_depend_on_it() {
        const ALONE: &str = "AURORA_TEST_FRENCH_RENAME_ALONE";
        if std::env::var_os(ALONE).is_none() {
            let path = concat!(module_path!(), "::renaming_a_folder_refreshes_the_labels_that_depend_on_it");
            let name = path.split_once("::").map_or(path, |(_, rest)| rest);
            let run = std::process::Command::new(std::env::current_exe().expect("the test binary"))
                .args([name, "--exact", "--test-threads=1"])
                .env(ALONE, "1")
                .output()
                .expect("the test binary starts");
            let stdout = String::from_utf8_lossy(&run.stdout);
            let stderr = String::from_utf8_lossy(&run.stderr);
            assert!(run.status.success(), "the French run failed:\n{stdout}\n{stderr}");
            assert!(stdout.contains("1 passed"), "the French run ran this test:\n{stdout}");
            return;
        }
        aurora_i18n::select("fr", Some("fr"));
        let (mut inv, facts) = fixture();
        let root = inv.root;
        folder(&mut inv, 20, root, 2, "Calling Cards");
        folder(&mut inv, 21, id(20), -1, "Friends");
        folder(&mut inv, 22, id(21), -1, "All");
        inv.generation += 1;
        let sort = Sort::default();
        let mut warm = ViewCache::default();
        warm.prepare(&inv, sort);
        assert_eq!(warm.entries[&id(22)].name, "tout");
        if let Some(f) = inv.folders.get_mut(&id(21)) {
            f.info.name = "Buddies".into();
        }
        inv.generation += 1;
        warm.prepare(&inv, sort);
        assert_eq!(warm.entries[&id(21)].name, "buddies");
        assert_eq!(warm.entries[&id(22)].name, "all", "the label of the folder below follows");
        assert_same_view(&mut warm, &inv, sort, &facts, 0);
        // a rename two levels up: Calling Cards loses its standard name,
        // so Friends and All below it lose their labels
        if let Some(f) = inv.folders.get_mut(&id(21)) {
            f.info.name = "Friends".into();
        }
        inv.generation += 1;
        warm.prepare(&inv, sort);
        assert_eq!(warm.entries[&id(22)].name, "tout");
        if let Some(f) = inv.folders.get_mut(&id(20)) {
            f.info.name = "Cards".into();
        }
        inv.generation += 1;
        warm.prepare(&inv, sort);
        assert_eq!(warm.entries[&id(21)].name, "friends");
        assert_eq!(warm.entries[&id(22)].name, "all", "two levels below follow too");
        assert_same_view(&mut warm, &inv, sort, &facts, 1);
        // a parent that arrives after its child: All is listed first,
        // under a Friends the view does not know yet
        let (mut inv, facts) = fixture();
        let root = inv.root;
        folder(&mut inv, 20, root, 2, "Calling Cards");
        folder(&mut inv, 22, id(21), -1, "All");
        let mut warm = ViewCache::default();
        warm.prepare(&inv, sort);
        folder(&mut inv, 21, id(20), -1, "Friends");
        warm.prepare(&inv, sort);
        assert_eq!(warm.entries[&id(22)].name, "tout", "the late parent's child is labelled again");
        assert_same_view(&mut warm, &inv, sort, &facts, 2);
    }

    /// A folder above several folders dated in one change is dated once for
    /// each of them, and still takes one place in the order: past `FEW`
    /// folders the order is merged in one pass, where a folder named twice
    /// was listed twice (a second row in a search and on the Favorites tab).
    #[test]
    fn a_folder_dated_twice_in_one_change_keeps_one_place() {
        let (mut inv, facts) = fixture();
        let root = inv.root;
        folder(&mut inv, 20, root, -1, "shared");
        for n in 40..64 {
            folder(&mut inv, n, id(20), -1, &format!("branch {n}"));
        }
        let sort = Sort::default();
        let mut warm = ViewCache::default();
        warm.prepare(&inv, sort);
        // Two replies fill every branch, the newest item in the last branch
        // then in the first: whichever branch is dated first, a later one
        // dates the folders above them again.
        for (step, newest_last) in [true, false].into_iter().enumerate() {
            let base = 1000 * (step as u128 + 1);
            inv.add_items(
                (40..64_u128)
                    .map(|n| {
                        let date = base + if newest_last { n } else { 200 - n };
                        item(base + n, id(n), "b item", i64::try_from(date).unwrap_or(0))
                    })
                    .collect(),
            );
            inv.generation += 1;
            warm.prepare(&inv, sort);
            assert_same_view(&mut warm, &inv, sort, &facts, step);
        }
    }
}
