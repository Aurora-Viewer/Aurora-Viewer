// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   [Firestorm] newview/fsfloaterpartialinventory.cpp,
//     newview/fsfloaterpartialinventory.h
//     Copyright (c) 2022 Ansariel Hiller @ Second Life
//     originally LGPL 2.1 only
//   [Firestorm] newview/llappearancemgr.cpp, newview/llappearancemgr.h,
//     llcommon/llassettype.cpp, llcommon/llassettype.h,
//     newview/llavataractions.cpp, newview/llavataractions.h,
//     newview/llfloaterchangeitemthumbnail.cpp,
//     newview/llfloaterchangeitemthumbnail.h,
//     newview/llfloatermarketplacelistings.cpp,
//     newview/llfloateropenobject.cpp, newview/llfloaterproperties.cpp,
//     newview/llfloaterproperties.h, llui/llfloaterreg.cpp,
//     llui/llfloaterreg.h, newview/llfloatersidepanelcontainer.cpp,
//     newview/llfloatersidepanelcontainer.h, llui/llfolderview.cpp,
//     llui/llfolderview.h, llui/llfolderviewitem.cpp, llui/llfolderviewitem.h,
//     newview/llgiveinventory.cpp, newview/llgiveinventory.h,
//     newview/llinventorybridge.cpp, newview/llinventoryfilter.cpp,
//     newview/llinventoryfilter.h, newview/llinventoryfunctions.cpp,
//     newview/llinventoryicon.cpp, newview/llinventoryicon.h,
//     newview/llinventorypanel.cpp, newview/llinventorypanel.h,
//     llinventory/llfoldertype.cpp, llinventory/llinventorysettings.cpp,
//     llinventory/llinventorytype.cpp,
//     llinventory/llinventorytype.h, newview/llpanelmaininventory.cpp,
//     newview/llpanelmaininventory.h, newview/llpanelplaces.cpp,
//     newview/llpanelplaces.h, newview/llselectmgr.cpp, newview/llselectmgr.h,
//     newview/llsidepanelinventory.cpp, newview/llsidepanelinventory.h,
//     newview/llsidepaneliteminfo.cpp, newview/llsidepaneliteminfo.h,
//     llui/lltabcontainer.cpp, llui/lltabcontainer.h,
//     newview/llviewerassetupload.cpp, newview/llviewerassetupload.h,
//     newview/llviewerinventory.cpp, newview/llviewertexteditor.cpp,
//     newview/llviewertexteditor.h, llappearance/llwearabletype.cpp,
//     llappearance/llwearabletype.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Ansariel Hiller (FS:Ansariel, filter kept on search
//     clear)
//   [Firestorm] newview/rlvcommon.cpp, newview/rlvcommon.h
//     Copyright (c) 2009-2020, Kitty Barnett
//     originally LGPL 2.1
//   [Firestorm] newview/rlvhandler.cpp
//     Copyright (c) 2009-2018, Kitty Barnett
//     originally LGPL 2.1
//   [Second Life viewer] newview/skins/default/xui/ja/strings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
//   [Firestorm] newview/skins/default/xui/fr/strings.xml,
//     newview/skins/default/xui/ja/strings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Inventory window: lazily fetched folder tree, type icons, search.

use super::icons::Icons;
use super::widgets;
use crate::theme::Palette;
use crate::world::inventory::{FetchState, Inventory};
use crate::world::{World, inventory::actions as rules};
use aurora_net::inventory::operations::{Mutation, NewItem};
use egui::{RichText, Vec2};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

pub struct WearCopyGroup {
    pub replace: bool,
    pub point: u8,
    pub items: Vec<Option<Uuid>>,
    pub pending: usize,
    pub failed: bool,
}
mod aurora;
pub use aurora::marquee::demo_input as marquee_demo_input;
mod bulk_permissions;
pub(crate) mod category;
pub use bulk_permissions::demo_menu as bulk_permissions_demo;
mod clipboard;
pub use clipboard::demo_events as clipboard_demo_events;
pub(crate) use clipboard::return_focus_to;
pub(crate) use clipboard::{
    copy_allowed as clipboard_copy_allowed, holds_marker as clipboard_holds_marker, offer as clipboard_offer, paste as clipboard_paste,
    paste_allowed as clipboard_paste_allowed,
};
mod context;
mod context_catalog;
pub(crate) mod context_customize;
pub(crate) mod context_notecards;
mod controls;
pub(crate) use controls::recent_period;
pub(crate) mod default_permissions;
mod delete;
pub use delete::DeleteRequest;
pub(crate) use delete::DeleteSelection;
pub(crate) use delete::request_from_window as delete_from_window;
pub(crate) use delete::{allowed as delete_allowed, confirm_or_run_from_places as delete_confirm_or_run_from_places};
pub(crate) mod menu_layout;
pub use delete::demo_events as delete_demo_events;
mod dialogs;
mod document;
pub use embedded::save_focused as document_save_focused;
pub(crate) mod drag;
mod embedded;
mod find;
mod folder_colors;
pub(crate) mod groups;
pub use folder_colors::{demo as folder_colors_demo, demo_frame as folder_colors_demo_frame, inherit as folder_colors_inherit};
mod hover;
pub use hover::demo_events as hover_demo_events;
mod key_order;
mod keyboard;
pub(crate) mod listings;
mod markdown;
pub use markdown::View as NotecardView;
mod move_to;
pub use document::document_demo_events;
pub(crate) mod permissions;
pub(crate) mod picker_menu;
pub mod plays;
mod progress;
pub(crate) mod properties;
mod received;
mod replace_links;
mod rows;
mod select_keys;
mod shortcuts;
mod single_folder;
pub(crate) mod smart;
mod smart_builder;
pub(crate) mod smart_store;
pub(crate) mod task_drop;
pub(crate) mod task_selection;
pub mod thumbnail;
pub(crate) mod tree;
pub(crate) mod view;
pub use aurora::{DEMO_FOLDER_WINDOW as AURORA_DEMO_FOLDER_WINDOW, demo_place as aurora_demo};

/// A demo scenario written for the Legacy Viewer's window (its tabs, its
/// footer): every `AURORA_DEMO_INVENTORY` mode but Aurora's own.
pub fn legacy_demo() -> bool {
    (delete::demo_enabled() && !aurora::demo_active())
        || std::env::var("AURORA_DEMO_INVENTORY").is_ok_and(|mode| !mode.starts_with("aurora"))
}

/// Aurora's own demo scenarios show its window whatever the preference.
pub fn aurora_demo_active() -> bool {
    aurora::demo_active()
}
pub use clipboard::appearance_request as appearance_clipboard;
pub use view::InventoryPreferences;

/// Where "Show in inventory" of a rezzed object leads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RezzedOrigin {
    /// The one item it came from.
    Item(Uuid),
    /// Several object items with exactly its name: shown together.
    Items(Vec<Uuid>),
    /// Nothing in inventory has exactly its name (a no-copy object rezzed
    /// out of it, a renamed one): nothing is shown in its place.
    None,
}

/// The inventory item of a rezzed object: the ItemID its full properties
/// carry (LLSelectNode::mItemID, read in LLSelectMgr::processObjectProperties)
/// when inventory still holds it, else the object items whose name has the
/// same stem ("Chair 2" for "Chair", never "Armchair") and, when the
/// properties name one, the same creator. Links are left out: their
/// original is the item.
pub(crate) fn rezzed_origin(inv: &Inventory, item_id: Uuid, name: &str, creator: Uuid) -> RezzedOrigin {
    if !item_id.is_nil() && inv.items.contains_key(&item_id) {
        return RezzedOrigin::Item(item_id);
    }
    let stem = smart::name_stem(name);
    if stem.is_empty() {
        return RezzedOrigin::None;
    }
    // LLAssetType::AT_LINK / AT_LINK_FOLDER, LLInventoryType::IT_OBJECT
    let mut ids: Vec<Uuid> = inv
        .items
        .values()
        .filter(|it| it.inv_type == 6 && !matches!(it.asset_type, 24 | 25))
        .filter(|it| creator.is_nil() || it.creator == creator)
        .filter(|it| smart::name_stem(&it.name) == stem)
        .map(|it| it.id)
        .collect();
    ids.sort_unstable();
    match ids.len() {
        0 => RezzedOrigin::None,
        1 => RezzedOrigin::Item(ids[0]),
        _ => RezzedOrigin::Items(ids),
    }
}

// Keep the existing tab indices: slot 1 was unused after the single-tree layout.
const RECEIVED_TAB: usize = 1;
const RECENT_TAB: usize = 2;

/// Size of the window before the user resizes it: one folder tree, like
/// Firestorm's (floater_my_inventory.xml, 333 x 570 with its smaller font).
const DEFAULT_SIZE: Vec2 = Vec2::new(440.0, 570.0);

/// The shared editor and unsaved-changes confirmation, without an inventory
/// tree. Object notecards keep their own item model and document state.
pub fn show_document(
    ctx: &egui::Context,
    p: &Palette,
    icons: &Icons,
    inv: &Inventory,
    st: &mut InventoryUi,
    drag_inventory: &Inventory,
    images: &std::collections::HashMap<Uuid, egui::TextureHandle>,
    prefs: &mut InventoryPreferences,
    script_settings: &super::scripts::settings::ScriptSettings,
) -> Vec<InvAction> {
    let mut actions = Vec::new();
    let facts = Facts {
        agent: Uuid::nil(),
        worn: Default::default(),
        active_gestures: Default::default(),
        worn_labels: Default::default(),
        worn_at: Default::default(),
        points: Vec::new(),
        appearance_busy: false,
        touchable: Default::default(),
        names: Default::default(),
        ..Default::default()
    };
    dialogs::preview(
        ctx,
        p,
        icons,
        inv,
        drag_inventory,
        st,
        images,
        prefs,
        script_settings,
        facts.god_level,
        &mut actions,
    );
    dialogs::show(ctx, p, icons, inv, st, prefs, &facts, images, &mut actions);
    actions
}

pub enum InvAction {
    DefaultPermissions,
    ExportMenuNotecard {
        name: String,
        text: String,
    },
    LoadMenuNotecard(Uuid),
    TakeTask(Box<crate::build::task_inventory::TransferRequest>),
    TeleportLandmark(Uuid),
    /// "About Landmark" (LLLandmarkBridge "about"): its profile, as
    /// item and asset.
    AboutLandmark(Uuid, Uuid),
    CopyLandmarkSlurl(Uuid),
    ShowLandmarkOnMap(Uuid),
    Edit(Mutation),
    /// A deletion's selection advances only on this request's success.
    Delete(Box<DeleteRequest>),
    /// The same change from a drag dropped on a folder: the listings ask
    /// some questions for a drag only (LLFolderBridge::dragCategoryIntoFolder).
    Drop(Mutation),
    /// Undo (true) or redo the inventory history's next step
    /// (`world::inventory::undo`): Ctrl+Z / Ctrl+Y and the menus. `named`:
    /// from the menu, which named the step it takes (`History::plan`).
    History {
        undo: bool,
        named: bool,
    },
    Create {
        parent: Uuid,
        kind: NewItem,
        name: String,
    },
    PrepareOutfit(Uuid),
    Appearance(crate::world::appearance::Action),
    Animation {
        asset: Uuid,
        local: bool,
        start: bool,
    },
    Sound(Uuid),
    /// The preview pane wants a notecard's text (`InventoryUi::pane_texts`).
    PaneText(Uuid),
    /// Play a sound in the world, heard by everyone around (send_sound_trigger).
    TriggerSound(Uuid),
    /// Copy a Library wearable into the inventory, then wear the copy
    /// (`replace` as for `Action::WearItem`).
    WearCopy {
        item: Uuid,
        replace: bool,
    },
    Restore(Uuid),
    Share {
        items: Vec<Uuid>,
        residents: Vec<Uuid>,
    },
    /// Preview the item and return to its originating inventory list when it closes.
    Preview(Uuid, Option<egui::Id>),
    /// Open a sky or water settings item in its editor (LLSettingsBridgeAction).
    EditEnvironment(Uuid),
    Gesture(crate::ui::gestures::Action),
    Embedded {
        editor: Uuid,
        notecard: Uuid,
        marker: char,
        copy: bool,
    },
    SaveContent {
        editor: Uuid,
        item: Uuid,
        text: String,
        close: bool,
    },
    Environment(Uuid, u32),
    EnvironmentParcel(Uuid),
    /// Apply to myself and keep it for the parcel under the agent.
    EnvironmentSaveParcel(Uuid, u32),
    ExportTextures {
        items: Vec<Uuid>,
        png: bool,
    },
    /// Preferences › Confirmations / Inventory: stop asking before a Trash
    /// move (`DeleteItems` ignore box). Purge still always asks (#2344).
    StopConfirmingDelete,
    /// A line in chat, for an inventory action asked from outside the window.
    Notice(String),
    WearLibrary {
        item: Uuid,
        replace: bool,
        point: u8,
    },
    WearSelection {
        items: Vec<Uuid>,
        replace: bool,
        point: u8,
    },
    RefreshAttachment(Uuid),
    ShowMain(Uuid),
    FindLinks(Uuid),
    MarketplacePaste {
        to: Uuid,
        ids: Vec<Uuid>,
        copy: bool,
    },
    Marketplace(Uuid, crate::ui::marketplace_listings::Command),
    Profile(Uuid),
    /// The item image was copied; `clipboard`: its id is on the system
    /// clipboard too (the asset id rule allows it), else the copy stays in
    /// the viewer (LLFloaterChangeItemThumbnail::onCopyToClipboard).
    ThumbnailCopied {
        item: Uuid,
        asset: Uuid,
        clipboard: bool,
    },
    Thumbnail {
        request: Uuid,
        item: Uuid,
        input: thumbnail::Input,
    },
    /// An action of the dual-panel layout's right pane (`DUAL_PANE`), or an
    /// inventory change of a folder window (its id): the app answers in that
    /// pane (messages, documents, created items).
    Panel {
        editor: Uuid,
        action: Box<InvAction>,
    },
    /// The window's dual-panel button: two panes side by side, or one.
    DualPanel,
}

#[derive(Default)]
pub struct Facts {
    pub agent: Uuid,
    /// We hold a god level (Copy Asset UUID of any item).
    pub god: bool,
    /// The server-granted god level (actions::with_god).
    pub god_level: u8,
    pub worn: HashSet<Uuid>,
    pub active_gestures: std::collections::BTreeSet<Uuid>,
    pub worn_labels: std::collections::HashMap<Uuid, String>,
    /// The attachment point of each worn object, by name ("Pieds" for
    /// Aurora's "Porté · Pieds" pill).
    pub worn_at: std::collections::HashMap<Uuid, String>,
    pub points: Vec<(u8, bool, String)>,
    pub appearance_busy: bool,
    /// Worn objects that handle touches (enable_attachment_touch).
    pub touchable: HashSet<Uuid>,
    pub names: std::collections::HashMap<Uuid, String>,
    pub pane_texts: std::sync::Arc<std::collections::HashMap<PaneKey, PaneText>>,
    /// The creator column's names by creator and owner (`None`: not known
    /// yet), RLVa's `@shownames` stand-ins included.
    pub creator_names: std::sync::Arc<std::collections::HashMap<(Uuid, Uuid), Option<String>>>,
    /// The stand-in of each owner or creator RLVa's `@shownames` hides, by
    /// the field that shows them (`resident_scopes`): it opens no profile.
    pub hidden_names: HiddenNames,
    /// The profile picture of the residents the dialogs show.
    pub pictures: std::collections::HashMap<Uuid, egui::TextureHandle>,
    pub online: HashSet<Uuid>,
    pub parcel_environment: bool,
    /// RLVa @setenv holds the environment: no save for a parcel.
    pub environment_locked: bool,
    /// What RLVa locks leave of wearing and taking off, for the menus.
    pub rlva: std::sync::Arc<crate::world::rlva::WearLocks>,
    /// RLVa @tplm (or @unsit while seated): a landmark's Teleport is greyed
    /// (LLLandmarksPanel "teleport", LLPanelPlaces' Teleport button).
    pub landmark_blocked: bool,
    /// On an OpenSim grid (`World::home_grid`): "Restore to last position"
    /// keeps no-copy items there.
    pub opensim: bool,
}

impl Facts {
    /// The shared permission snapshot for menus and execution. Presentation
    /// data is filled only by `from_world`; new permission fields belong here.
    pub(crate) fn permissions_only(world: &World, appearance_busy: bool) -> Self {
        Self {
            agent: world.agent_id,
            god: world.god_level > 0,
            god_level: world.god_level,
            worn: super::appearance::items::worn_items(world),
            active_gestures: world.active_gestures.clone(),
            worn_labels: Default::default(),
            worn_at: Default::default(),
            points: Default::default(),
            appearance_busy,
            touchable: world.touchable_attachment_items(),
            names: Default::default(),
            pane_texts: Default::default(),
            creator_names: no_creator_names(),
            hidden_names: Default::default(),
            pictures: Default::default(),
            online: world
                .social
                .friends
                .iter()
                .filter(|friend| friend.online)
                .map(|friend| friend.id)
                .collect(),
            environment_locked: world.eep.rlva_locked,
            parcel_environment: world
                .land
                .sel
                .as_ref()
                .and_then(|selection| selection.parcel.as_deref())
                .or(world.parcel.as_deref())
                .is_some_and(|parcel| {
                    crate::world::env_apply::can_update_parcel(
                        parcel,
                        &world.agent_rights(),
                        world
                            .main_region
                            .and_then(|handle| world.regions.get(&handle))
                            .is_some_and(|region| region.caps.contains_key("ExtEnvironment")),
                    )
                }),
            rlva: world.rlva_wear_locks(),
            // (LLLandmarksPanel::isActionEnabled: @tplm only)
            landmark_blocked: !world.rlva_landmark_button_enabled(),
            opensim: world.home_grid.is_some(),
        }
    }

    pub fn from_world(world: &World, appearance_busy: bool) -> Self {
        let base = Self::permissions_only(world, appearance_busy);
        let worn_labels = super::appearance::items::worn_labels_for(world, &base.worn);
        let mut points: Vec<_> = world
            .avatar_lib
            .attach_points
            .iter()
            .map(|(id, ap)| {
                let name = world
                    .avatar_lib
                    .attach_names
                    .get(id)
                    .map(String::as_str)
                    .unwrap_or(aurora_i18n::tr!("ui-inventory-attachment"));
                (*id, ap.hud, super::appearance::items::point_name(name).to_owned())
            })
            .collect();
        points.sort_by_cached_key(|(_, _, name)| crate::natural_order::key(name));
        let worn_at = world
            .worn_attachment_points()
            .into_iter()
            .filter_map(|(id, point)| {
                let name = world.avatar_lib.attach_names.get(&point)?;
                Some((id, super::appearance::items::point_name(name).to_owned()))
            })
            .collect();
        Self {
            worn_labels,
            worn_at,
            points,
            ..base
        }
    }

    /// RLVa: whether the wear button of `id` does something a lock allows:
    /// taking it off when worn, else adding it (`add`) or wearing it in
    /// place of what is worn in its slot.
    pub fn rlva_allows(&self, inv: &Inventory, id: Uuid, add: bool) -> bool {
        let Some(item) = rules::original(inv, id) else {
            return true;
        };
        if self.worn.contains(&item) {
            return self.rlva.can_remove(item);
        }
        // the row itself: a link is worn by its own folder's locks
        let wear = self.rlva.wear(inv, id, 0);
        if add { wear.add } else { wear.replace }
    }

    fn worn_label(&self, inv: &Inventory, id: Uuid) -> Option<&str> {
        self.original_worn_label(rules::original(inv, id)?)
    }

    /// [`Self::worn_label`] of an original item (a link's target).
    fn original_worn_label(&self, original: Uuid) -> Option<&str> {
        if self.active_gestures.contains(&original) {
            return Some(aurora_i18n::tr!("gesture-active"));
        }
        self.worn.contains(&original).then(|| {
            self.worn_labels
                .get(&original)
                .map(String::as_str)
                .unwrap_or(aurora_i18n::tr!("common-worn"))
        })
    }
}

pub enum EditDialog {
    Properties(Uuid),
    Discard(Uuid),
    /// Items to give, then one or more residents (LLAvatarActions::shareWithAvatars).
    Share(Vec<Uuid>, Vec<Uuid>),
    Delete {
        ids: Vec<Uuid>,
        purge: bool,
        from_places: bool,
    },
    /// Delete of a selection holding worn clothing or attachments: take them
    /// off first, then move the selection to the Trash.
    DetachDelete(Vec<Uuid>),
    Empty(Uuid),
    Ungroup(Uuid),
    ReplaceLinks(Box<replace_links::ReplaceLinks>),
    CopyEmbedded(Uuid, char),
    SaveEmbedded(Uuid),
}

struct InlineRename {
    id: Uuid,
    name: String,
    focus: bool,
}

pub struct PropertyEdit {
    pub name: String,
    pub desc: String,
    pub next: u32,
    pub group: u32,
    pub everyone: u32,
    pub sale_type: u8,
    pub price: i32,
    /// Text loses focus on pointer press; commit on release so a clicked
    /// control can join the same mutation before inventory becomes busy.
    commit_name: bool,
    commit_desc: bool,
    commit_price: bool,
}
impl From<&aurora_net::inventory::InvItem> for PropertyEdit {
    fn from(it: &aurora_net::inventory::InvItem) -> Self {
        Self {
            name: it.name.clone(),
            desc: it.desc.clone(),
            next: it.next_owner_mask,
            group: it.group_mask,
            everyone: it.everyone_mask,
            sale_type: it.sale_type,
            price: it.sale_price,
            commit_name: false,
            commit_desc: false,
            commit_price: false,
        }
    }
}

pub struct InventoryWindow {
    pub id: Uuid,
    /// Nil for a standalone document or the additional window, otherwise a
    /// partial inventory tree.
    pub root: Uuid,
    /// The additional inventory window: the whole inventory with its tabs.
    pub additional: bool,
    pub state: Box<InventoryUi>,
    pub open: bool,
}

/// A selection waiting for its row to be drawn (`InventoryUi::
/// show_copied_folder`): LLInventoryPanel::setSelectionByID (Firestorm,
/// indra/newview/llinventorypanel.cpp) keeps it (mSelectThisID) until the
/// item passes the filter, so a hidden row never becomes what Delete acts on.
/// Any change since then of the selection (a click, even on the row
/// already selected, Ctrl+A, the keys) or of the
/// view (tab, search, "Search in", sort, filters, the explorer's folder filter
/// or its folder: the sidebar, Back, a breadcrumb going elsewhere), or a
/// command started on the selection (F2, Delete), cancels it, with its
/// reveal.
struct PendingSelect {
    id: Uuid,
    selected: Option<Uuid>,
    selection: HashSet<Uuid>,
    view: (usize, String, view::Filters),
    /// The text the explorer's folder filter applies (`aurora::filter`).
    folder_filter: String,
    /// `InventoryUi::view_changes` then: the changes of the view the
    /// snapshot does not see (`view_changed`).
    view_changes: u64,
    /// The explorer's folder, moved by the user only: the explorer's own
    /// moves follow it (`browse_moved_itself`).
    browse: Uuid,
    /// "Search in", shared by every inventory window: a change made in
    /// another window changes what this one lists (`sees_shared_view`).
    search_field: view::SearchField,
    /// The tab's sort, also in the preferences (`sees_shared_view`).
    sort: view::Sort,
    /// A command on the selection under way then (`editing`): one started
    /// since (F2's rename, Delete's confirmation or its move to the Trash,
    /// another command's dialog, the Aurora style's menu opened by Shift+F10)
    /// is the user's choice of the selection, even one that follows
    /// another without a frame between them (a menu's Rename). A command
    /// that ends is forgotten (`drop_stale_pending`), so the next one of the
    /// same kind counts too.
    editing: Editing,
}

impl PendingSelect {
    /// `id` waiting, with the selection and view in use now.
    fn of(st: &InventoryUi, id: Uuid) -> Self {
        Self {
            id,
            selected: st.selected,
            selection: st.selection.clone(),
            view: (st.tab, st.search.clone(), st.filters.clone()),
            folder_filter: st.folder_filter.clone().unwrap_or_default(),
            view_changes: st.view_changes,
            browse: st.browse,
            search_field: st.search_field,
            sort: st.sort,
            editing: Editing::of(st),
        }
    }

    /// The selection or the view changed since.
    fn changed(&self, st: &InventoryUi) -> bool {
        st.selected != self.selected
            || st.selection != self.selection
            || self.view.0 != st.tab
            || self.view.1 != st.search
            || self.view.2 != st.filters
            || self.folder_filter != st.folder_filter.as_deref().unwrap_or_default()
            || self.view_changes != st.view_changes
            || self.browse != st.browse
            || self.search_field != st.search_field
            || self.sort != st.sort
            || Editing::of(st).started_since(&self.editing)
    }
}

/// The commands on the selection under way (`PendingSelect::editing`): the
/// row renamed, the kind of dialog open, a Delete waiting for its answer,
/// the row whose menu is open.
#[derive(Clone, Copy, Default, PartialEq)]
struct Editing {
    rename: Option<Uuid>,
    dialog: Option<std::mem::Discriminant<EditDialog>>,
    delete: bool,
    menu: Option<Uuid>,
}

impl Editing {
    fn of(st: &InventoryUi) -> Self {
        Self {
            rename: st.rename.as_ref().map(|edit| edit.id),
            dialog: st.dialog.as_ref().map(std::mem::discriminant),
            delete: st.pending_delete.is_some(),
            menu: st.row_menu.map(|(id, _)| id),
        }
    }

    /// One of them started since `then`: a command not under way then, or
    /// another in place of the one that was. One that ended is not a start.
    fn started_since(&self, then: &Self) -> bool {
        (self.rename.is_some() && self.rename != then.rename)
            || (self.dialog.is_some() && self.dialog != then.dialog)
            || (self.delete && !then.delete)
            || (self.menu.is_some() && self.menu != then.menu)
    }

    /// Forgets the commands that ended by `now`.
    fn keep_under_way(&mut self, now: &Self) {
        self.rename = self.rename.filter(|_| now.rename.is_some());
        self.dialog = self.dialog.filter(|_| now.dialog.is_some());
        self.delete &= now.delete;
        self.menu = self.menu.filter(|_| now.menu.is_some());
    }
}

/// "Copy to inventory"'s folder once selected (`select_copied`). Its items
/// keep arriving, and each one can move it in a date order, a folder
/// sorting by its newest item (`ViewCache::prepare`): the list follows it so
/// that it stays where it was on screen (`pin_copied_folder`), as
/// LLFolderView::update (Firestorm, indra/llui/llfolderview.cpp) pins the selected
/// item's place "when new items arrive". A change of the selection or of the
/// view ends it, as it ends the waiting selection, and so does the wheel, a
/// press or a drag on the list (mouse capture stops LLFolderView's scroll);
/// a folder already out of sight is not brought back.
struct CopiedPin {
    since: PendingSelect,
    /// The selection the folder replaced (`selected`, `selection`,
    /// `keyboard_selection`), during the frame it is made in only: that
    /// frame's inputs come after it (`select_copied` runs first), and a change
    /// of the view among them gives that selection back, as it would have
    /// dropped the waiting one.
    before: Option<(Option<Uuid>, HashSet<Uuid>, bool)>,
}

/// The copied folder's row in the list drawn last, followed from the moment
/// it waits (`PendingSelect`): a batch of items landing in the very frame its
/// selection is made still finds the row it had on screen. Found again only
/// when the list is rebuilt (`stamp`, `view::rebuild_stamp`).
#[derive(Clone, Copy)]
struct CopiedRow {
    key: ListKey,
    stamp: u64,
    index: Option<usize>,
    /// The list's height inside its scroll bars then (`list_viewport`).
    height: Option<f32>,
}

/// The folder a window opened by "Show in a new window" (false) or "Open in
/// a new window" (true) shows, as LLFloaterReg keys the first and
/// LLPanelMainInventory::newFolderWindow looks for the second.
fn shown_folder(w: &InventoryWindow) -> Option<(bool, Uuid)> {
    if w.hosted() || w.additional {
        None
    } else if w.state.single_folder.is_some() {
        Some((true, w.state.browse))
    } else {
        (!w.root.is_nil()).then_some((false, w.root))
    }
}

/// The size of a single folder window in the Legacy style.
const SINGLE_LEGACY: Vec2 = Vec2::new(420.0, 440.0);
/// The size of one opened from a narrow Aurora window: as narrow as the
/// explorer's row of buttons (531 px) lets it, or it would jump wider on
/// its second frame.
const SINGLE_NARROW: Vec2 = Vec2::new(540.0, 440.0);

/// The size a single folder window opens at ("Open in a new window"): the
/// Aurora style's is as wide as the window it came from (`compact`: narrow),
/// the explorer's width otherwise (#6210).
fn single_window_size(classic: bool, compact: bool) -> Vec2 {
    if classic {
        return SINGLE_LEGACY;
    }
    if compact {
        return SINGLE_NARROW;
    }

    Vec2::new(aurora::Layout::MEDIUM + 60.0, 480.0)
}

/// A window just opened on a folder that another window of the same kind
/// already shows is dropped, and that one comes forward (expanded, on top):
/// LLFloaterReg::showInstance for fs_partial_inventory, and the `setFocus`
/// of LLPanelMainInventory::newFolderWindow.
fn bring_forward_shown(ctx: &egui::Context, windows: &mut Vec<InventoryWindow>) {
    if !windows.iter().any(|w| w.state.fresh) {
        return;
    }
    let mut kept: Vec<InventoryWindow> = Vec::with_capacity(windows.len());
    for mut w in windows.drain(..) {
        if std::mem::take(&mut w.state.fresh)
            && let Some(shown) = shown_folder(&w)
            && let Some(old) = kept.iter_mut().find(|old| shown_folder(old) == Some(shown))
        {
            old.open = true;
            super::widgets::expand_floater(ctx, &floater_id(old.id));
            continue;
        }
        kept.push(w);
    }
    *windows = kept;
}

impl InventoryWindow {
    /// A window that lists inventory rows of its own, where a change it asks
    /// for is answered (#4700): a folder's tree ("Show in a new window"),
    /// a single folder ("Open in a new window"), the additional window or
    /// an explorer tab dragged out to a window of its own (`torn_off`).
    /// Every other window (a document, a properties or confirmation
    /// window, a hosted panel) lets the main window answer. A new kind of
    /// list window is added here.
    fn lists_inventory(&self) -> bool {
        !self.hosted() && (!self.root.is_nil() || self.additional || self.state.torn_off || self.state.single_folder.is_some())
    }

    /// The state of a list another window draws (`hosted_panel`): never a
    /// window of its own, always kept, its rows and rename its host's.
    fn hosted(&self) -> bool {
        hosted_panel(self.id)
    }
}

/// The inventory lists other windows draw with the inventory's menus: the
/// Marketplace listings panel (`listings`) and the texture and material
/// picker (`picker_menu`). Their host keeps their selection, shown rows and
/// rename, and their menus offer "Show in Main Panel" (the Legacy Viewer's
/// for a panel other than the inventory's own, LLInvFVBridge::
/// getClipboardEntries).
pub(super) fn hosted_panel(ui_id: Uuid) -> bool {
    ui_id == listings::PANEL || ui_id == picker_menu::PICKER
}

/// The inventory changes a list window asked for (`range` of this frame's
/// actions, `InventoryWindow::lists_inventory`) carry its id, so that the
/// app answers in that window: the folder it created is selected there, on
/// its own tab, and not in the main window (#4700). Done once every window
/// is drawn, so that each one still sees the others' changes as
/// `InvAction::Edit` (one change a frame).
fn tag_window_edits(w: &InventoryWindow, actions: &mut [InvAction], range: std::ops::Range<usize>) {
    if !w.lists_inventory() {
        return;
    }
    for action in &mut actions[range] {
        if matches!(action, InvAction::Edit(_)) {
            let edit = std::mem::replace(action, InvAction::DualPanel);
            *action = InvAction::Panel {
                editor: w.id,
                action: Box::new(edit),
            };
        }
    }
}

/// The windows kept past this frame (`keeps_window`). A window that closes
/// hands its New Folder marks to the main window, which answers for it from
/// then on (`pane_of`), so that a New Folder waiting on the Marketplace
/// listings' question still opens its name once its window is gone.
pub(crate) fn keep_windows(main: &mut InventoryUi, windows: &mut Vec<InventoryWindow>) {
    for w in windows.iter_mut().filter(|w| !w.open) {
        main.new_folders.extend(w.state.new_folders.drain());
    }
    windows.retain(keeps_window);
}

/// Whether an inventory window stays in the list this frame: open, a hosted
/// panel, or closed with a document, confirmation or pending Detach and
/// Delete of its own still running.
fn keeps_window(w: &InventoryWindow) -> bool {
    w.hosted()
        || w.open
        || w.state.preview.is_some()
        || w.state.dialog.is_some()
        || w.state.move_to.is_some()
        || w.state.thumbnail.item.is_some()
        || w.state.bulk_permissions.active()
        || w.state.detach_delete.is_some()
}

/// The additional window's id: one at a time, its place and size kept
/// between openings (`save_rect` of floater_my_inventory.xml).
const ADDITIONAL_WINDOW: Uuid = Uuid::from_u128(0x6b1f_2c4e_9a37_4d58_8e21_0f3c_5a90_1090);

/// Its button's icon: a second inventory briefcase.
const ADDITIONAL_ICON: &str = "briefcase-2-filled";

/// The id of the dual-panel layout's right pane (the left one is the main
/// window, whose id is nil): the app sends that pane's answers back to it.
pub const DUAL_PANE: Uuid = Uuid::from_u128(0x4455_414c_494e_5645_4e54_4f52_5901);

/// The dual-panel button's icon, in the toolbar and in the window.
pub const DUAL_ICON: &str = "columns-2-filled";

/// The size the window takes when it turns to two panes: twice its width
/// (each pane keeps the width of the single one), at least `DUAL_SIZE`;
/// back to one pane, half of it. A size the user sets afterwards stays.
/// A minimized window's is the size it expands to, not its title bar's.
pub fn resize_for_dual(ctx: &egui::Context, dual: bool) {
    let size = super::widgets::floater_expanded_size(ctx, "inventory").unwrap_or(DEFAULT_SIZE);
    let size = if dual {
        Vec2::new((size.x * 2.0).max(DUAL_SIZE.x), size.y.max(DUAL_SIZE.y))
    } else {
        Vec2::new((size.x * 0.5).max(DEFAULT_SIZE.x), size.y)
    };
    super::widgets::size_floater(ctx, "inventory", size);
}

const DUAL_SIZE: Vec2 = Vec2::new(900.0, 600.0);
const DUAL_COMPACT_WIDTH: f32 = 520.0;

/// A window made from a tab: an explorer at the medium width.
const TORN_SIZE: Vec2 = Vec2::new(820.0, 560.0);

fn floater_id(id: Uuid) -> String {
    format!("inventory_{id}")
}

/// One of the additional windows of `st` is in a window of its own outside
/// the viewer's: the photo mode leaves it live (app/photo_inventory.rs).
pub(crate) fn window_outside(ctx: &egui::Context, st: &InventoryUi) -> bool {
    st.windows
        .iter()
        .any(|w| w.open && !w.hosted() && crate::outside::native(ctx, egui::Id::unique(floater_id(w.id).as_str())))
}

/// Closes the windows whose last tab the user dragged to another one
/// (`aurora::tabs::settle`): the additional one opens inside the next time.
fn close_emptied(ctx: &egui::Context, windows: &mut [InventoryWindow]) {
    for w in windows {
        if std::mem::take(&mut w.state.tabs_emptied) {
            w.open = false;
            super::widgets::closed_by_user(ctx, &floater_id(w.id));
        }
    }
}

/// A key the focused inventory list handles itself (its bindings,
/// `shortcuts::list_keeps`), before the viewer's own shortcuts take it.
pub fn list_keeps_chord(ctx: &egui::Context, input: &crate::keybinds::Input, ctrl: bool, shift: bool, alt: bool) -> bool {
    clipboard::list_focused_recently(ctx).is_some_and(|explorer| shortcuts::list_keeps(ctx, input, ctrl, shift, alt, explorer))
}

/// The same for a key given to `window`: a list in another one that keeps
/// its focus meanwhile does not count.
pub fn list_in_window_keeps_chord(
    ctx: &egui::Context,
    window: egui::ViewportId,
    input: &crate::keybinds::Input,
    (ctrl, shift, alt): (bool, bool, bool),
) -> bool {
    clipboard::list_focused_in(ctx, window) && list_keeps_chord(ctx, input, ctrl, shift, alt)
}

/// An inventory list with the keyboard, for the tests of `list_keeps_chord`
/// outside this module.
#[cfg(test)]
pub(crate) fn focus_list_for_test(ctx: &egui::Context, explorer: bool) {
    clipboard::focus_list_for_test(ctx, explorer);
}

/// The events of `window`, one key at a time while an inventory list there
/// has the keyboard: `held` is what its last pass handed on, and keeps what
/// this one hands to the next (`key_order`). None: a dialog is over the
/// window, and its keys go to no list.
pub fn keys_in_order(ctx: &egui::Context, window: Option<egui::ViewportId>, held: &mut Vec<egui::Event>, events: &mut Vec<egui::Event>) {
    key_order::in_order(ctx, window, held, events);
}

/// The user's inventory keys, for this frame's lists (`shortcuts::publish`).
pub fn publish_shortcuts(ctx: &egui::Context, kb: &crate::keybinds::KeyBindings) {
    shortcuts::publish(ctx, kb);
}

/// Inventory cargo shared by world placement and the build contents floater.
#[derive(Debug, Clone, Copy)]
pub struct InvDrag(pub Uuid);

/// A single folder dragged to inventory or Marketplace listings.
#[derive(Debug, Clone, Copy)]
pub struct FolderDrag(pub Uuid);

/// An object embedded in an open notecard, dragged out of its text
/// (LLViewerTextEditor::handleHover, SOURCE_NOTECARD): the editor and the
/// notecard that hold it, and its marker in the text.
#[derive(Debug, Clone, Copy)]
pub struct NotecardDrag {
    pub editor: Uuid,
    pub notecard: Uuid,
    pub marker: char,
}

pub(crate) struct WorldDrag {
    pub item: Uuid,
    pub position: egui::Pos2,
    pub released: bool,
    pub ctrl: bool,
    pub shift: bool,
}

/// Read before egui's end-pass clears released cargo. A dragging widget keeps
/// wants-pointer set even over the world; only the destination area counts.
pub(crate) fn world_drag(ctx: &egui::Context) -> Option<WorldDrag> {
    let item = egui::DragAndDrop::payload::<InvDrag>(ctx)
        .map(|cargo| cargo.0)
        .or_else(|| egui::DragAndDrop::payload::<super::places::drag::PlaceDrag>(ctx).and_then(|cargo| cargo.target.item()))?;
    // (around a bar that takes the item as a button, the drop is the bar's:
    // `toolbar::items`)
    if !drag::over_world(ctx) || super::toolbar::items::claims(ctx) {
        return None;
    }
    ctx.input(|i| {
        Some(WorldDrag {
            item,
            position: i.pointer.interact_pos()?,
            released: i.pointer.button_released(egui::PointerButton::Primary),
            ctrl: i.modifiers.ctrl,
            shift: i.modifiers.shift,
        })
    })
}

/// Finder state follows the selected panel, including the temporary filters
/// restored by Find links / Find similar (LLPanelMainInventory::onFilterSelected,
/// indra/newview/llpanelmaininventory.cpp).
#[derive(Debug, Default)]
struct TabFilters {
    filters_initialized: bool,
    filters: view::Filters,
    saved_filters: Option<view::Filters>,
    advanced: bool,
    quick_text: String,
    active_smart: Option<u64>,
    similar: bool,
    links_filter: Option<Uuid>,
}
/// A search on the Recent tab, as `LLSaveFolderState` keeps it: the folders
/// closed before it started, and those it has already opened.
#[derive(Default)]
struct RecentSearch {
    saved: HashSet<Uuid>,
    opened: HashSet<Uuid>,
}

#[derive(Default)]
pub struct InventoryUi {
    pub default_permissions_open: bool,
    context_folders: std::cell::RefCell<context_catalog::FolderCache>,
    pub marketplace_commands: std::collections::HashMap<Uuid, Vec<crate::ui::marketplace_listings::OptionState>>,
    /// Save live splitter changes once the pointer is released.
    pub preferences_dirty: bool,
    was_open: bool,
    focus_search: bool,
    /// The explorer's folder filter (Ctrl+Alt+F, `aurora::filter`): what it
    /// keeps, `None` while its bar is closed.
    folder_filter: Option<String>,
    focus_folder_filter: bool,
    /// The folder the filter's text was typed for (`None`: the one about to
    /// be shown): another folder empties the text, as Dolphin's unlocked bar.
    folder_filter_at: Option<Uuid>,
    /// The folder tiles' borrowed pictures (`thumbnail::PreviewCache`).
    folder_previews: thumbnail::PreviewCache,
    /// Alt+P was pressed: the preview pane turns on or off.
    toggle_preview: bool,
    /// Ctrl+Shift+1…6 was pressed: the view it gives (`aurora::set_view`).
    view_key: Option<u8>,
    /// The notecards' texts the preview pane asked for, the main window's
    /// for every pane (`Facts::pane_texts`).
    pub pane_texts: std::sync::Arc<std::collections::HashMap<PaneKey, PaneText>>,
    bulk_permissions: bulk_permissions::State,
    menu_editor: context_customize::State,
    menu_notecards: context_notecards::State,
    /// Library wearables being copied to be worn: copy request → replace.
    pub wear_copies: std::collections::HashMap<Uuid, (Uuid, usize)>,
    pub wear_copy_groups: std::collections::HashMap<Uuid, WearCopyGroup>,
    pub filters_open: bool,
    pub preferences_open: bool,
    /// Display owner rights plus next-owner rights in this window only.
    pub show_next_owner: bool,
    filters_initialized: bool,
    tab_filters: [TabFilters; 5],
    filters: view::Filters,
    saved_filters: Option<view::Filters>,
    /// Advanced search in this window: `filters.smart` holds the rules and
    /// the quick search text waits in `quick_text` until it is turned off.
    pub advanced: bool,
    quick_text: String,
    /// The saved smart search shown, highlighted in the sidebar.
    pub active_smart: Option<u64>,
    /// Find similar: the chip that undoes it restores `saved_filters`.
    similar: bool,
    /// The advanced search bar's rule being typed, or name being given.
    smart_draft: aurora::SmartDraft,
    /// The Recent tab's filters last written to the preferences
    /// (`remember_recent_filters`): only this window's own edits write.
    recent_remembered: Option<view::Filters>,
    view: view::ViewCache,
    plain: rows::PlainTree,
    result_tree: view::TreeState,
    /// The list the selection was last kept to (`keyboard::keep_shown`).
    list_drawn: Option<keyboard::DrawnList>,
    result_width: f32,
    creator_generation: Option<u64>,
    creators: HashSet<Uuid>,
    /// The creators and owners of the items, for the creator column
    /// (`CreatorKeys`), followed through the items' journal.
    creator_keys: CreatorKeys,
    /// The creator column's names, built again when the creators or RLVa's
    /// `@shownames` change, soon while some are unknown, and every few
    /// seconds for the renames (`CREATOR_NAMES_REFRESH`).
    creator_names: std::sync::Arc<std::collections::HashMap<(Uuid, Uuid), Option<String>>>,
    creator_names_at: Option<(u64, u64, std::time::Instant)>,
    /// The sort context given to the lists, and the worn items it was made for.
    sort_context: Option<(view::SortContext, HashSet<Uuid>)>,
    /// What each details column showed, for the fit of its divider.
    pub(super) column_fit: aurora::ColumnFit,
    fetch_poll: Option<std::time::Instant>,
    fetch_generation: Option<(Uuid, u64, bool, bool, bool)>,
    /// The search walk's inventory generation and request queue length
    /// (`request_search`): while a load runs, the walk is redone only when
    /// one of them moved, or once a second.
    fetch_walked: Option<(u64, usize)>,
    /// The last `load_tree` walk: its root, inventory generation, request
    /// queue length and time.
    tree_walked: Option<(Uuid, u64, usize, std::time::Instant)>,
    /// The clipboard's folders were all loaded at this inventory generation.
    clipboard_loaded: Option<(u64, Vec<Uuid>)>,
    pub ui_id: Uuid,
    pub demo_menu: Option<Uuid>,
    pub fetch_all: bool,
    pub search: String,
    searches: [String; 5],
    pub tab: usize,
    pub expand_all: Option<bool>,
    pub selected: Option<Uuid>,
    rename: Option<InlineRename>,
    reveal: Option<Uuid>,
    /// A selection waiting for its row to be drawn (`show_copied_folder`).
    pending_select: Option<PendingSelect>,
    /// The copied folder kept in place while its items arrive (`CopiedPin`).
    copied_pin: Option<CopiedPin>,
    /// How many changes of the view the user made that `PendingSelect`
    /// does not see in its snapshot (`view_changed`).
    view_changes: u64,
    /// The "Search in" field this window lists with (`sees_shared_view`).
    search_field: view::SearchField,
    /// The order its tab lists in (`sees_shared_view`).
    sort: view::Sort,
    copied_row: Option<CopiedRow>,
    /// The copied folder's waiting row was drawn last frame
    /// (`forget_visible`), for `select_copied`.
    copied_shown: bool,
    /// The user moved the list (the wheel, a press or a drag on it) since
    /// the copy: the copied folder's place is no longer held
    /// (`pin_copied_folder`), whether it waits or is selected later.
    copied_free: bool,
    /// The copied folder's waiting row was built this frame out of the
    /// list's sight (`note_row_rect`): not shown (`forget_visible`).
    copied_clipped: bool,
    reveal_path: HashSet<Uuid>,
    /// Where the plain list was last scrolled, and that place to go back to
    /// once a search is emptied.
    plain_scroll: f32,
    plain_scroll_restore: Option<f32>,
    /// The offset `list` gives whichever list it draws this frame: a tab's
    /// own place when it comes back, or the place held through an update.
    scroll_restore: Option<f32>,
    scroll_hold: Option<ScrollHold>,
    /// The inventory generation and the list `list` drew last frame.
    last_list: Option<(u64, ListKey)>,
    list_shown: Option<ListShown>,
    /// The height the rows of that list had, inside its scroll bars.
    list_inner: Option<(ListKey, f32)>,
    /// Where each tab's list was left, for its return.
    tab_scroll: [f32; 5],
    /// The explorer's tab just shown (`aurora::tabs`) gives the first list
    /// it draws the place it was left at.
    tab_place: Option<f32>,
    roots_seen: HashSet<Uuid>,
    /// Received Items folders already shown once (closed on their arrival).
    received_shown: HashSet<Uuid>,
    /// Recent folders already shown once (closed on their arrival, #5606).
    recent_shown: HashSet<Uuid>,
    /// A search on Recent in progress: the folders that were closed when it
    /// started, to put back when it is cleared (#5606).
    recent_search: Option<RecentSearch>,
    received_badge: received::Badge,
    pub selection: HashSet<Uuid>,
    anchor: Option<Uuid>,
    keyboard_selection: bool,
    /// The keyboard's place apart from the selection (Ctrl+↑/↓ in the
    /// explorer, `select_keys`), drawn as an outline.
    focus: Option<Uuid>,
    /// The letters typed to find a row (`select_keys`).
    type_ahead: select_keys::TypeAhead,
    /// The explorer's rubber band (`aurora::marquee`).
    marquee: aurora::Marquee,
    /// "Do not show again" on the Delete confirmation (Trash moves only).
    delete_dont_ask: bool,
    pending_delete: Option<Box<delete::PendingDelete>>,
    /// A confirmed Detach and Delete waiting for the items to come off.
    detach_delete: Option<delete::DetachDelete>,
    /// The open Detach and Delete confirmation came from the worn object's menu.
    detach_from_world: bool,
    /// Last actual scroll offset and viewport height of this window's list.
    list_viewport: Option<(f32, f32)>,
    list_focus_frame: Option<u64>,
    /// Which row order the list drew last, for the work done outside it.
    shown_order: keyboard::ShownOrder,
    /// The list's focus target that opened this document window, so closing
    /// it hands the keyboard back there (see `clipboard::return_focus_to`).
    document_owner: Option<egui::Id>,
    visible: Vec<Uuid>,
    pub clipboard: Vec<Uuid>,
    pub cut: bool,
    /// This frame's Esc cancelled a cut (`clipboard_input`).
    cut_cancelled: bool,
    /// A local copy, cut or cancellation changed the shared clipboard in this pane.
    clipboard_edited: bool,
    cut_rows: clipboard::CutRows,
    #[cfg(windows)]
    clipboard_sequence: Option<u32>,
    pub consume_clipboard: bool,
    pub pending_refresh: Vec<Uuid>,
    pub created_selection: Option<Uuid>,
    /// Client folder ID from "+" outside the explorer. A refused or cancelled
    /// Marketplace edit must not change how the next folder is displayed.
    pub new_folder_in_all: Option<Uuid>,
    /// The pending change's folder is shown that way (`show_created`).
    pub created_in_all: bool,
    /// Client folder IDs of New Folder commands (`context::new_folder`, the
    /// Marketplace listings' "+"), Create folder from selection and New
    /// Outfit (`context::submit_named`): the one kind of created folder
    /// whose name opens for editing (`finish_created`). Each is taken by the
    /// change that creates its folder (`take_new_folder`), never by another
    /// one sent first; the ID of a change the Marketplace listings refused
    /// or the user cancelled stays here, matching no other folder.
    pub new_folders: HashSet<Uuid>,
    /// The pending change's folder is one of `new_folders`.
    pub created_rename: bool,
    /// The pending change moves entries into the folder it creates (Create
    /// folder from selection): the tree opens it (`finish_created`).
    created_open: bool,
    /// Client folder IDs a drop creates (`drag::drop_cargo`): a folder
    /// copied or linked by a drop is not selected once it exists, where a
    /// paste's is (`expect_created`). Selecting it took the explorer into
    /// the drop's folder (#6208). Taken like `new_folders`.
    dropped_folders: HashSet<Uuid>,
    pub merchant_requested: bool,
    pub merchant: bool,
    pub pending: Option<Uuid>,
    progress: Option<progress::State>,
    copy_jobs: progress::CopyJobs,
    notice: Option<(String, std::time::Instant)>,
    contents_notice: Option<progress::Notice>,
    thumbnail_notice: Option<progress::Notice>,
    pub message: String,
    pub dialog: Option<EditDialog>,
    folder_color: Option<folder_colors::Picker>,
    /// The folder color sub-menu of the right-click menu.
    folder_color_menu: folder_colors::Submenu,
    move_to: Option<move_to::MoveTo>,
    pub links_filter: Option<Uuid>,
    pub windows: Vec<InventoryWindow>,
    pub thumbnail: thumbnail::ThumbnailUi,
    hover: hover::State,
    pub share_picker: super::avatar_picker::AvatarPicker,
    pub share_items: Vec<Uuid>,
    /// The resident on whose conversation the items of the Share dialog
    /// were dropped, and those whose offer made that way is on its way:
    /// LLGiveInventory::logInventoryOffer writes such a gift in the
    /// conversation whatever RLVa hides (`World::inventory_offer_sent`).
    pub share_in_session: Option<Uuid>,
    pub offers_in_session: std::collections::HashSet<Uuid>,
    pub property_edit: Option<(Uuid, PropertyEdit)>,
    pub preview: Option<Uuid>,
    pub preview_text: Option<Result<String, String>>,
    pub preview_can_edit: bool,
    pub preview_dirty: bool,
    pub save_pending: bool,
    pub preview_source: Option<aurora_net::inventory::notecard::Notecard>,
    /// Seeded from the shared preference on first display, then kept per window.
    pub notecard_view: Option<NotecardView>,
    /// Focus the source on first open, or the window surface when read-only.
    notecard_focus_pending: bool,
    notecard_markdown: markdown::Cache,
    /// The find bar of the notecard (Ctrl+F), with its last text.
    notecard_find: find::Find,
    pub attachment_preview: Option<aurora_net::inventory::InvItem>,
    pub preview_original: String,
    preview_description: Option<document::Description>,
    pub preview_message: String,
    pub content_save: Option<(Uuid, Vec<u8>, String)>,
    pub close_after_save: bool,
    pub wanted_images: HashSet<Uuid>,
    pub wanted_hover_images: HashSet<Uuid>,
    /// Residents whose profile picture the give confirmation wants.
    pub wanted_pics: HashSet<Uuid>,
    /// The animations the previews' Play buttons started (the main state's
    /// list, mirrored to every pane and window).
    pub plays: Vec<plays::PreviewPlay>,
    /// The animation the open preview shows, to stop if its item goes.
    animation_asset: Option<Uuid>,
    pub animation_stats: Option<(Uuid, AnimationStats)>,
    pub animation_description: Option<(Uuid, String)>,
    pub animation_details: bool,
    /// Aurora's window this frame (`aurora`): its width and how its rows
    /// draw; `None` for the Legacy Viewer's window and the folder windows.
    aurora: Option<aurora::Frame>,
    /// The folder the explorer lists (Aurora's medium and wide widths),
    /// nil for the root.
    browse: Uuid,
    /// The dual-panel layout's share of the width for the left pane.
    dual_split: Option<f32>,
    /// The main window shows the dual-panel layout this frame (its button
    /// is lit); `dual_clicked` when that button was pressed.
    dual_layout: bool,
    dual_clicked: bool,
    /// The explorer's rows of `browse`: its folders never open in place.
    flat: rows::PlainTree,
    side: aurora::Sidebar,
    /// Where the explorer has been: Back, Forward (`aurora::history`).
    history: aurora::History,
    /// The explorer's tabs (`aurora::tabs`).
    tabs: aurora::Tabs,
    /// A window made from a tab dragged out of a strip (`aurora::tabs`):
    /// the whole inventory, as the additional window, as many as made.
    torn_off: bool,
    /// Where such a window opens: where its tab was dropped.
    spawn_at: Option<egui::Pos2>,
    /// A single folder window opened from a narrow Aurora window: it opens
    /// narrow too (`single_window_size`).
    spawn_compact: bool,
    /// The Aurora window was narrower than its explorer's width when last
    /// drawn, whatever it drew there (`aurora::contents`).
    narrow_width: bool,
    /// Its last tab went to another window: the window closes.
    tabs_emptied: bool,
    /// In the split view (the dual-panel layout), the folder the other
    /// pane's explorer shows: the menus offer Copy / Move to it.
    other_pane: Option<Uuid>,
    /// A pane of the split view, whatever the other one lists: it is an
    /// explorer at any width, and its search stays in the folder it shows
    /// (`search_root`).
    split: bool,
    /// The breadcrumb while a path is typed in it (`aurora::breadcrumb`).
    path_edit: Option<aurora::PathEdit>,
    counts: aurora::Counts,
    /// A row's "more actions" menu, opened by its button: the row, where.
    row_menu: Option<(Uuid, egui::Pos2)>,
    /// `row_menu` is the menu of the explorer's empty space, for the folder
    /// it shows (a right-click there, or Shift+F10 with nothing selected).
    background_menu: bool,
    /// `AURORA_DEMO_INVENTORY=aurora-explorer…`, waiting for its folder.
    demo_explorer: Option<String>,
    /// A right-button drop waiting for its choice (`drag::drop_menu`).
    drop_menu: Option<drag::DropMenu>,
    /// Where the selected row was drawn last frame, for Shift+F10.
    selected_rect: Option<egui::Rect>,
    /// The folder a folder window shows (nil: the whole inventory). Its
    /// lists, searches, column and breadcrumb stay under it.
    scope: Uuid,
    /// "Open in a new window": the window's single folder mode, its folder
    /// being `browse` (`single_folder`).
    single_folder: Option<single_folder::Nav>,
    /// Opened this frame by "Show in a new window" or "Open in a new
    /// window": a window already showing its folder comes forward instead
    /// (`bring_forward_shown`).
    fresh: bool,
    pending_cleanup: Option<Uuid>,
    cleanup_generation: Option<u64>,
}

#[derive(Clone)]
pub struct AnimationStats {
    pub priority: i32,
    pub duration: f32,
    pub looping: bool,
    pub entry: f32,
    pub exit: f32,
    pub joints: usize,
}

impl InventoryUi {
    /// A successful scene drop gives movement keys back to the world while
    /// keeping inventory windows and their selections open.
    pub fn release_world_drag_focus(&mut self, ctx: &egui::Context) {
        self.list_focus_frame = None;
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        for window in &mut self.windows {
            window.state.release_world_drag_focus(ctx);
        }
    }

    pub(crate) fn open_bulk_permissions(&mut self, roots: Vec<Uuid>) {
        self.bulk_permissions.open(roots);
    }

    pub(crate) fn load_received(&mut self, path: std::path::PathBuf, root: Uuid) {
        self.received_badge = received::Badge::load(path, root);
    }

    /// Returns the Marketplace deliveries discovered this frame (#752).
    pub(crate) fn update_received(&mut self, inv: &mut Inventory, receipts: Vec<crate::world::received_items::Receipt>) -> Vec<Uuid> {
        self.received_badge.receive(receipts);
        self.received_badge.update(inv);
        self.received_badge.take_fresh()
    }

    pub fn begin_move_to(&mut self, id: Uuid) {
        self.move_to = Some(move_to::MoveTo::new(self.selected_ids(id)));
    }

    /// Replace links to `id` (an original), once the whole inventory is
    /// loaded.
    pub fn begin_replace_links(&mut self, id: Uuid) {
        self.dialog = Some(EditDialog::ReplaceLinks(Box::new(replace_links::ReplaceLinks::new(id))));
        self.fetch_all = true;
    }

    pub fn filter_move_to(&mut self, filter: &str) {
        if let Some(picker) = &mut self.move_to {
            picker.filter = filter.into();
        }
    }

    /// "Show in a new window" (show_in_new_window, LLFolderBridge::
    /// performAction, indra/newview/llinventorybridge.cpp): the folder's
    /// tree alone, FSFloaterPartialInventory
    /// (indra/newview/fsfloaterpartialinventory.cpp, LGPL 2.1). One window
    /// per folder, as LLFloaterReg keys it by the folder.
    pub fn open_folder_window(&mut self, root: Uuid) {
        self.windows.push(InventoryWindow {
            id: Uuid::new_v4(),
            root,
            additional: false,
            state: Box::new(InventoryUi {
                fresh: true,
                ..InventoryUi::default()
            }),
            open: true,
        });
    }

    /// "Open in a new window" (Inventory.OpenNewFolderWindow,
    /// LLPanelMainInventory::newFolderWindow, indra/newview/
    /// llpanelmaininventory.cpp): a new whole-inventory window in single
    /// folder mode on `folder`, or the one already showing it.
    pub fn open_single_folder_window(&mut self, folder: Uuid) {
        self.windows.push(InventoryWindow {
            id: Uuid::new_v4(),
            root: Uuid::nil(),
            additional: false,
            state: Box::new(InventoryUi {
                browse: folder,
                single_folder: Some(single_folder::Nav::at(folder)),
                fresh: true,
                spawn_compact: self.aurora.is_some() && self.narrow_width,
                ..InventoryUi::default()
            }),
            open: true,
        });
    }

    /// The main Inventory window; the others (folders, documents, the
    /// additional window) carry the id of their own window.
    pub(crate) fn is_main(&self) -> bool {
        self.ui_id.is_nil()
    }

    /// The dual-panel layout's right pane, with its id from the start: the
    /// app tells the panes apart by it, shown or not.
    pub fn dual_pane() -> Self {
        Self {
            ui_id: DUAL_PANE,
            ..Self::default()
        }
    }

    /// A request from another window must not replace an inventory confirmation
    /// or race an inventory mutation already in flight.
    pub(crate) fn external_edit_ready(&self) -> bool {
        self.pending.is_none() && self.pending_delete.is_none() && self.detach_delete.is_none() && self.dialog.is_none()
    }

    /// A dialog of this pane that stays on screen with the window closed.
    fn has_dialog(&self) -> bool {
        self.dialog.is_some() || self.move_to.is_some() || self.thumbnail.item.is_some() || self.bulk_permissions.active()
    }

    pub(crate) fn additional_open(&self) -> bool {
        self.windows.iter().any(|w| w.additional && w.open)
    }

    /// The main window's "Additional inventory window" button: the
    /// `new_inv_btn` of panel_main_inventory.xml toggles the
    /// `secondary_inventory` floater (LLSidepanelInventory::
    /// createSecondaryInventoryWindow, indra/newview/llsidepanelinventory.cpp),
    /// a second window on the whole inventory without that button. A shown
    /// window closes, a minimized one expands; once closed it is dropped
    /// with its folders and search, as LLFloaterSidePanelContainer::
    /// closeFloater destroys it.
    pub fn toggle_additional_window(&mut self, ctx: &egui::Context) {
        let id = floater_id(ADDITIONAL_WINDOW);
        // Still kept by a document or a dialog it opened: the same window.
        if let Some(w) = self.windows.iter_mut().find(|w| w.additional) {
            super::widgets::toggle_floater(ctx, &id, &mut w.open);
            return;
        }
        let mut open = false;
        super::widgets::open_floater(ctx, &id, &mut open);
        self.windows.push(InventoryWindow {
            id: ADDITIONAL_WINDOW,
            root: Uuid::nil(),
            additional: true,
            state: Box::new(InventoryUi::default()),
            open,
        });
    }

    /// Me › New Inventory Window (Inventory.NewWindow): the additional
    /// window opens, or comes to the front when it is already open (Aurora
    /// keeps one, where the Legacy Viewer adds another).
    pub fn open_additional_window(&mut self, ctx: &egui::Context) {
        if self.additional_open() {
            super::widgets::expand_floater(ctx, &floater_id(ADDITIONAL_WINDOW));
        } else {
            self.toggle_additional_window(ctx);
        }
    }

    /// RLVa's @showinv closes, with the main window, every "inventory"
    /// floater (RlvBehaviourToggleHandler<RLV_BHVR_SHOWINV>::onCommandToggle
    /// and its floater filter, rlvhandler.cpp): the additional window and
    /// the single folder windows of "Open in a new window", run every frame
    /// so that none opens while it holds. Like the Legacy Viewer, the trees
    /// of "Show in a new window" (fs_partial_inventory) are left alone.
    /// The windows made from tabs show the whole inventory: they close too.
    pub fn close_showinv_windows(&mut self) {
        for w in self
            .windows
            .iter_mut()
            .filter(|w| w.additional || w.state.torn_off || w.state.single_folder.is_some())
        {
            w.open = false;
        }
    }

    /// LLFolderView::startRenamingSelectedItem: edit and select the name in place.
    pub fn begin_rename(&mut self, inv: &Inventory, id: Uuid) {
        self.keyboard_selection = false;
        self.selected = Some(id);
        self.selection.clear();
        self.selection.insert(id);
        self.reveal = Some(id);
        let name = rules::name(inv, id);
        self.rename = Some(InlineRename { id, name, focus: true });
        self.message.clear();
    }
    /// Demo (`AURORA_DEMO_INVENTORY=aurora-explorer[-path|-menu|-undo|-tabs|
    /// -split]`): the explorer in the demo folder, come from the root (Back
    /// and Up lit), with the path being typed or the menu of its empty space
    /// open (`-undo`: with its Undo and Redo entries,
    /// `world::inventory::undo`), three tabs behind (`-tabs`), or the split
    /// view with an item's menu (`-split`; the right pane in the subfolder).
    pub fn demo_explorer(&mut self, mode: &str) {
        // applied once the demo folder has arrived (`demo_explorer_now`)
        self.demo_explorer = Some(mode.to_owned());
    }

    fn demo_explorer_now(&mut self, inv: &Inventory) {
        let here = Uuid::from_u128(8000);
        let Some(mode) = self.demo_explorer.take_if(|_| inv.folders.contains_key(&here)) else {
            return;
        };
        let mode = mode.as_str();
        self.history.observe(aurora::Place { tab: 0, folder: inv.root });
        self.history.observe(aurora::Place { tab: 0, folder: here });
        self.browse = here;
        match mode {
            "aurora-explorer-path" => {
                let base = inv.root;
                let mut text = aurora::path_text(inv, base, base);
                text.push(aurora::PATH_SEPARATOR);
                self.path_edit = Some(aurora::PathEdit::new(text));
            }
            "aurora-explorer-tabs" => {
                // three tabs behind the one shown
                let prefs = InventoryPreferences::default();
                for folder in [Uuid::from_u128(8001), inv.root, Uuid::from_u128(8200)] {
                    aurora::tabs::open(self, &prefs, folder, false);
                }
            }
            "aurora-explorer-split" => {
                // the left pane's menu on an item: Copy / Move to the other
                // pane
                let item = Uuid::from_u128(8100);
                self.selection = [item].into();
                self.selected = Some(item);
                self.row_menu = Some((item, egui::pos2(300.0, 300.0)));
                self.background_menu = false;
            }
            "aurora-explorer-split-right" => {
                let sub = Uuid::from_u128(8001);
                if inv.folders.contains_key(&sub) {
                    self.history.observe(aurora::Place { tab: 0, folder: sub });
                    self.browse = sub;
                }
            }
            "aurora-explorer-menu" | "aurora-explorer-undo" => {
                self.selection.clear();
                self.selected = None;
                self.row_menu = Some((here, egui::pos2(760.0, 420.0)));
                self.background_menu = true;
            }
            // the preview pane on the demo's notecard
            "aurora-explorer-preview" => {
                let note = Uuid::from_u128(8103);
                self.selection.clear();
                self.selection.insert(note);
                self.selected = Some(note);
            }
            _ => {}
        }
    }

    /// Demo (`AURORA_DEMO_INVENTORY=aurora-system-folders`): Aurora's
    /// explorer on the root, nothing selected.
    pub fn demo_browse_root(&mut self, inv: &Inventory) {
        self.browse = inv.root;
        self.selected = None;
        self.selection.clear();
        // not the folder of an item revealed earlier
        self.reveal = None;
        self.reveal_path.clear();
    }

    /// AURORA_DEMO_INVENTORY's `menu`: the item menu of `first`, open on a
    /// selection of `ids`, as a right click on a selected row leaves it.
    pub fn demo_menu_on(&mut self, first: Uuid, ids: Vec<Uuid>) {
        self.selection = ids.into_iter().collect();
        self.selected = Some(first);
        self.row_menu = Some((first, egui::pos2(300.0, 300.0)));
        self.background_menu = false;
    }

    /// Demo: `id` selected and scrolled to in the folder that holds it.
    pub fn demo_reveal(&mut self, id: Uuid) {
        self.selection.clear();
        self.selection.insert(id);
        self.selected = Some(id);
        self.reveal = Some(id);
    }

    /// The demo's folder filter (`AURORA_DEMO_INVENTORY=aurora-explorer-filter`).
    pub fn demo_folder_filter(&mut self, text: &str) {
        self.folder_filter = Some(text.to_owned());
        self.folder_filter_at = None;
    }

    /// Demo (`AURORA_DEMO_INVENTORY=aurora-filtered`): only these type
    /// filters on, their list open.
    pub fn demo_type_filters(&mut self, types: u32) {
        self.filters = view::Filters {
            types,
            ..view::Filters::default()
        };
        self.filters_initialized = true;
        self.filters_open = true;
    }

    /// Demo (`AURORA_DEMO_INVENTORY=recent-date-cleared`): the creation
    /// date filter of the tab shown, and a search typed.
    pub fn demo_age_filter(&mut self, age: view::Age, hours: u32, search: &str) {
        self.filters = view::Filters {
            age,
            hours,
            ..view::Filters::default()
        };
        self.filters_initialized = true;
        self.search = search.to_owned();
    }

    /// show_item_original: clear filters, expand ancestors, select and scroll to the original.
    pub fn show_original(&mut self, inv: &Inventory, id: Uuid) {
        self.show_original_in(inv, id, 0);
    }

    /// A file just uploaded, selected where the upload callback of
    /// LLViewerAssetUpload (indra/newview/llviewerassetupload.cpp) selects
    /// it through openInventoryPanelAndSetSelection: on Recent Items, with
    /// its filters kept, when the window `shown` is on that tab; otherwise on
    /// the main tab, its search and filters cleared.
    pub fn show_uploaded(&mut self, inv: &Inventory, id: Uuid, shown: bool) {
        if !(shown && self.tab == RECENT_TAB) {
            self.show_original(inv, id);
            return;
        }
        self.select_here(inv, id);
    }

    /// The folder "Copy to inventory" just made for an object's contents,
    /// selected on the tab in use with its search and filters kept (#5646),
    /// as LLFloaterOpenObject::callbackMoveInventory
    /// (Firestorm, indra/newview/llfloateropenobject.cpp) selects it in the active
    /// inventory panel (setSelection, TAKE_FOCUS_NO). The folder is still
    /// empty, and the filter may leave it out: the selection waits until its
    /// row is drawn (`select_copied`), so Recent Items shows it selected once
    /// its items arrive, and what the filter hides is never selected.
    /// The tab's saved filters are loaded first (`controls::init_filters`),
    /// as the window's first draw would: they are the view the folder waits
    /// in, not a change of it.
    pub fn show_copied_folder(&mut self, inv: &Inventory, prefs: &InventoryPreferences, id: Uuid) {
        controls::init_filters(self, prefs);
        self.sees_shared_view(prefs);
        self.pending_select = Some(PendingSelect::of(self, id));
        self.copied_pin = None;
        self.copied_row = None;
        self.copied_free = false;
        self.reveal_item(inv, id);
    }

    /// "Copy to inventory"'s folder selected in the inventory window in
    /// front (`show_copied_folder`), as LLInventoryPanel::
    /// getActiveInventoryPanel (Firestorm, indra/newview/llinventorypanel.cpp) picks
    /// the topmost visible inventory floater, a minimized one expanded.
    /// The windows that list the whole inventory count (this one, the
    /// additional and torn-off ones); Firestorm's folder windows are left
    /// out, the new folder being outside their tree. True when the main
    /// window is the one: shown in front, or none is shown (auto_open opens
    /// it). `main_open`: the main window is open, as the other windows'
    /// `open`: one just closed still counts as shown until the next draw.
    pub fn show_copied_folder_in_front(
        &mut self,
        ctx: &egui::Context,
        inv: &Inventory,
        prefs: &InventoryPreferences,
        id: Uuid,
        main_open: bool,
    ) -> bool {
        match self.front_inventory(ctx, main_open) {
            Some(index) => {
                let w = &mut self.windows[index];
                w.state.show_copied_folder(inv, prefs, id);
                let window = floater_id(w.id);
                if super::widgets::floater_minimized(ctx, &window) {
                    super::widgets::expand_floater(ctx, &window);
                }
                false
            }
            None => {
                self.show_copied_folder(inv, prefs, id);
                true
            }
        }
    }

    /// The additional or torn-off window drawn in front of the other
    /// inventory windows last frame, the main one included when it is open
    /// (`main_open`); None when the main window is in front or no window is
    /// shown.
    fn front_inventory(&self, ctx: &egui::Context, main_open: bool) -> Option<usize> {
        let main = egui::Id::unique("inventory");
        let others: Vec<(egui::Id, usize)> = self
            .windows
            .iter()
            .enumerate()
            .filter(|(_, w)| w.open && (w.additional || w.state.torn_off))
            .map(|(i, w)| (egui::Id::unique(floater_id(w.id).as_str()), i))
            .collect();
        ctx.memory(|m| {
            m.layer_ids()
                .filter(|layer| m.areas().is_visible(layer))
                .filter_map(|layer| {
                    if layer.id == main {
                        main_open.then_some(None)
                    } else {
                        others.iter().find(|(id, _)| *id == layer.id).map(|(_, i)| Some(*i))
                    }
                })
                .last()
                .flatten()
        })
    }

    /// `take_visible_after` in a frame without input, as the tests draw.
    #[cfg(test)]
    fn take_visible(&mut self) {
        self.take_visible_after(false);
    }

    /// A window's two steps in one, as the tests draw it: the rows drawn
    /// last frame forgotten, then the waiting selection made.
    #[cfg(test)]
    fn take_visible_after(&mut self, input: bool) {
        self.forget_visible();
        self.select_copied(input);
    }

    /// Once a frame, whether the window is drawn or not, before its rows are
    /// drawn again: the rows drawn last frame are forgotten (a rename whose
    /// row is no longer drawn ends, `finish_hidden_rename`), noting whether
    /// the copied folder's waiting row was among them (`select_copied`).
    fn forget_visible(&mut self) {
        let dropped = self.drop_stale_pending();
        // the frame the folder was selected in is over
        if let Some(pin) = &mut self.copied_pin {
            pin.before = None;
        }
        let clipped = std::mem::take(&mut self.copied_clipped);
        self.copied_shown = !dropped
            && !clipped
            && self
                .pending_select
                .as_ref()
                .is_some_and(|pending| self.visible.contains(&pending.id));
        self.visible.clear();
    }

    /// A row built this frame at `rect`, after `visible` notes it: the
    /// copied folder's waiting row is not shown when it lies wholly out of
    /// the list's sight (`ui`'s clip rect). The lists build a row past the
    /// viewport's foot (ScrollArea::show_rows, `rows::scroll`), which the
    /// clip hides; a row in sight in part is shown.
    fn note_row_rect(&mut self, ui: &egui::Ui, id: Uuid, rect: egui::Rect) {
        if self.pending_select.as_ref().is_some_and(|pending| pending.id == id) && out_of_sight(rect, ui.clip_rect()) {
            self.copied_clipped = true;
        }
    }

    /// In the window's own pass, before its rows: a waiting selection whose
    /// row was drawn last frame (`forget_visible`) is made
    /// (`show_copied_folder`), and kept in place from then on (`CopiedPin`).
    /// Not in a frame whose `input` acts on the selection
    /// (`selection_input`): that input was given on the selection drawn
    /// last frame, which a Delete, F2, Ctrl+C, a Ctrl-click or a key must
    /// still find, so the folder waits for the next frame without it.
    fn select_copied(&mut self, input: bool) {
        if !std::mem::take(&mut self.copied_shown) || input || self.drop_stale_pending() {
            return;
        }
        let Some(id) = self.pending_select.take().map(|pending| pending.id) else {
            return;
        };
        let before = (self.selected, std::mem::take(&mut self.selection), self.keyboard_selection);
        self.keyboard_selection = false;
        self.selected = Some(id);
        self.selection.insert(id);
        self.copied_pin = Some(CopiedPin {
            since: PendingSelect::of(self, id),
            before: Some(before),
        });
    }

    /// The user chose or went elsewhere since the folder started waiting
    /// (`PendingSelect`): it is dropped, neither selected nor scrolled to,
    /// and the explorer is not taken back to its folder. Checked once a frame
    /// and again before a list uses the reveal, since a sidebar click and the
    /// list that follows it are drawn in the same frame. True when dropped.
    /// The copied folder's pin (`CopiedPin`) ends the same way; in the frame
    /// the folder was selected in, a change of the view alone gives back the
    /// selection it replaced.
    fn drop_stale_pending(&mut self) -> bool {
        // a command under way when the folder started waiting has ended:
        // the next one started is the user's choice again
        let editing = Editing::of(self);
        for since in self
            .pending_select
            .iter_mut()
            .chain(self.copied_pin.iter_mut().map(|pin| &mut pin.since))
        {
            since.editing.keep_under_way(&editing);
        }
        if let Some(pin) = self.copied_pin.take() {
            if !pin.since.changed(self) {
                self.copied_pin = Some(pin);
            } else if let Some((selected, selection, keyboard)) = pin.before
                && self.selected == pin.since.selected
                && self.selection == pin.since.selection
            {
                self.selected = selected;
                self.selection = selection;
                self.keyboard_selection = keyboard;
                // and a reveal of the folder queued meanwhile goes with it
                // (a search emptied settles this first and reveals the
                // selection given back: `controls::after_search`)
                if self.reveal == Some(pin.since.id) {
                    self.reveal = None;
                    self.reveal_path.clear();
                }
            }
        }
        let stale = self.pending_select.as_ref().is_some_and(|pending| pending.changed(self));
        if stale {
            self.drop_copied();
        }
        stale
    }

    /// Runs a list's selection keys (`keys`: true when they took a key that
    /// moves or chooses, an arrow, Home, the letters of a row found), and the
    /// next row of a Delete just done (`keyboard::navigate`). In the
    /// frame the copied folder was selected in (`CopiedPin::before`), they
    /// were pressed on the selection it replaced, the one drawn last frame:
    /// they act on that one, as they would have done if they had come
    /// before the folder's row, so ArrowDown goes to the row after it, not
    /// after the folder. Keys taken, or a change of the selection or of the
    /// keyboard's place, give up the folder and its reveal, even when they
    /// change nothing (an arrow at the list's end, a fold), as a click on
    /// the row already selected does (`PendingSelect`); when no key is
    /// taken (letters that find no row) the folder stays selected. A folder
    /// still waiting gives way to a key taken the same way. The folder is
    /// only selected in a frame without input (`select_copied`): in
    /// that frame this mostly serves what comes without it, a Delete's
    /// next row.
    pub(super) fn keys_before_copied(&mut self, keys: impl FnOnce(&mut Self) -> bool) -> bool {
        let Some((id, (selected, selection, keyboard))) = self
            .copied_pin
            .as_ref()
            .and_then(|pin| pin.before.clone().map(|before| (pin.since.id, before)))
        else {
            // the user's own keys, even when they change nothing (Home on the
            // first row, a fold): a folder still waiting gives way to them
            let taken = keys(self);
            if taken {
                self.drop_copied();
            }
            return taken;
        };
        let folder = (
            std::mem::replace(&mut self.selected, selected),
            std::mem::replace(&mut self.selection, selection.clone()),
            std::mem::replace(&mut self.keyboard_selection, keyboard),
        );
        let (anchor, focus) = (self.anchor, self.focus);
        let taken = keys(self);
        let untouched = !taken
            && self.selected == selected
            && self.selection == selection
            && self.keyboard_selection == keyboard
            && self.anchor == anchor
            && self.focus == focus;
        // (Ctrl+A ends the pin itself, even over a selection it leaves as
        // it was: `select_keys::select_all`)
        if untouched && self.copied_pin.is_some() {
            (self.selected, self.selection, self.keyboard_selection) = folder;
        } else {
            self.copied_pin = None;
            if self.reveal == Some(id) {
                self.reveal = None;
                self.reveal_path.clear();
            }
        }
        taken
    }

    /// The copied folder's waiting selection, its reveal and its pin, ended
    /// (`drop_stale_pending`, a click on a row).
    fn drop_copied(&mut self) {
        self.copied_pin = None;
        if let Some(pending) = self.pending_select.take()
            && self.reveal == Some(pending.id)
        {
            self.reveal = None;
            self.reveal_path.clear();
        }
    }

    /// The user changed the view in a way the waiting copied folder's
    /// snapshot does not see (`PendingSelect`), which cancels it as a change
    /// of the search does: another "Search in" field (the Aurora menu, the
    /// Legacy combo box), which lives in the preferences, or a sidebar click
    /// in the explorer, which can leave the tab, search and filters as they
    /// were (the reveal would otherwise take the explorer back to the
    /// folder's parent).
    pub(super) fn view_changed(&mut self) {
        self.view_changes = self.view_changes.wrapping_add(1);
    }

    /// The "Search in" field and the tab's sort the lists use now, read
    /// before a list checks the waiting copied folder: both live in the
    /// preferences, shared by every inventory window, so another window's
    /// change cancels it here too. A new sort ends its pin as well: the
    /// user's choice of the order, which can move the folder far from its
    /// place (an update that reorders rows under the same sort does not).
    fn sees_shared_view(&mut self, prefs: &InventoryPreferences) {
        self.search_field = prefs.search_field;
        self.sort = prefs.sort_for(self.tab);
    }

    /// The explorer went to another folder by itself: its reveal going into
    /// the waiting copied folder's parent, or a window's explorer put back
    /// under its folder (the first draw of a window opened for the copy).
    /// Not the user's change of the view: the folder keeps waiting.
    fn browse_moved_itself(&mut self) {
        let browse = self.browse;
        if let Some(pending) = &mut self.pending_select {
            pending.browse = browse;
        }
    }

    /// The explorer emptied its folder filter itself, on going into the
    /// copied folder's parent for its reveal: not the user's change of the
    /// view, the folder keeps waiting.
    fn folder_filter_emptied(&mut self) {
        if let Some(pending) = &mut self.pending_select {
            pending.folder_filter.clear();
        }
    }

    /// `id` selected and revealed on the tab and filters in use, where
    /// `show_original` moves to the All tab and clears them.
    fn select_here(&mut self, inv: &Inventory, id: Uuid) {
        self.pending_select = None;
        self.copied_pin = None;
        self.keyboard_selection = false;
        self.selected = Some(id);
        self.selection.clear();
        self.selection.insert(id);
        self.reveal_item(inv, id);
    }

    /// Toolbar and keyboard use the same destination and reveal policy.
    /// In single-folder mode the displayed folder owns the new one even
    /// when the window is narrow or another row is selected.
    fn new_folder_target(&self, inv: &Inventory, root: Uuid, layout: Option<aurora::Layout>) -> (Uuid, bool) {
        if self.single_folder.is_some() || self.tab == 0 && layout.is_some_and(|layout| layout != aurora::Layout::Compact) {
            return (self.browse, false);
        }
        let parent = self.selected.and_then(|id| {
            if inv.folders.contains_key(&id) {
                Some(id)
            } else {
                rules::parent(inv, id)
            }
        });
        (parent.unwrap_or(root), true)
    }

    /// Whether `change`'s first new folder is a New Folder's (`new_folders`),
    /// its mark taken whether the change is then sent or not: a second New
    /// Folder before the first one is sent, or another change sent while a
    /// New Folder waits on the Marketplace listings' question, leaves it.
    pub fn take_new_folder(&mut self, change: &Mutation) -> bool {
        created_folder(change).is_some_and(|id| self.new_folders.remove(&id))
    }

    /// A change about to be sent from this pane: its first new folder is
    /// selected once the server answers (`finish_created`), unless a drop
    /// made it (`dropped_folders`), shown on the
    /// All tab when it is `in_all`'s (the mark the "+" left, taken whether
    /// the change is sent or not), renamed when it is a New Folder's
    /// (`rename`, from `take_new_folder`).
    pub fn expect_created(&mut self, change: &Mutation, in_all: Option<Uuid>, rename: bool) {
        // a drop's folder is left alone: Firestorm's folder drops select
        // nothing (LLFolderBridge::dragCategoryIntoFolder)
        self.created_selection = created_folder(change).filter(|id| !self.dropped_folders.remove(id));
        self.created_in_all = in_all.is_some() && in_all == self.created_selection;
        self.created_rename = rename && self.created_selection.is_some();
        self.created_open = self.created_selection.is_some_and(|folder| moves_into(change, folder));
    }

    /// The change `expect_created` saw was accepted (`created`: the
    /// server's ids of its new folders): its folder is selected, in the
    /// Marketplace listings window for a listing. Only a New Folder's, a
    /// New Outfit's or Create folder from selection's opens its name for
    /// editing:
    /// Firestorm asks for that (`setNeedsAutoRename`) for what a New menu
    /// creates (menu_create_inventory_item,
    /// indra/newview/llviewerinventory.cpp; the Marketplace listings' "+",
    /// llfloatermarketplacelistings.cpp), never for a pasted, dropped or
    /// copied folder, whatever it holds (#5375).
    pub fn finish_created(&mut self, inv: &Inventory, created: &HashMap<Uuid, Uuid>) {
        let Some(id) = self.created_selection.and_then(|client| created.get(&client).copied()) else {
            return;
        };
        if self.select_created_listing(inv, id, self.created_rename) {
            return;
        }
        self.show_created(inv, id);
        // the moved entries stay in sight while the folder is named (#6829):
        // Firestorm opens it too (move_items_to_folder,
        // indra/newview/llinventoryfunctions.cpp). The tree's folders only,
        // the explorer's list never opens one in place
        if self.created_open {
            self.plain.set_open(id, true);
        }
        if self.created_rename {
            self.begin_rename(inv, id);
        }
    }

    /// A folder this window just created: select it, by the Legacy
    /// Viewer's rule for the command that made it.
    /// - "+" New Folder (toolbar, gear menu, Ctrl+Shift+N) outside the
    ///   explorer (`created_in_all`): on the All tab, search cleared, as
    ///   LLPanelMainInventory::doCreate (indra/newview/llpanelmaininventory.cpp)
    ///   does before it creates (`selectAllItemsPanel`, `onFilterEdit("")`).
    ///   In the explorer, the folder shown, as its single-folder mode.
    /// - Every other one (Create folder from selection, a folder's
    ///   right-click New Folder, a paste): on the tab and filters in use
    ///   (#4700), where `show_original` would move to the All tab. The
    ///   right-click New Folder follows menu_create_inventory_item
    ///   (indra/newview/llviewerinventory.cpp), which selects it in the panel
    ///   that asked. Create folder from selection follows
    ///   move_items_to_folder (indra/newview/llinventoryfunctions.cpp) in the
    ///   main window, which selects it in the main inventory's active panel;
    ///   in a folder or additional window, Aurora answers in that window
    ///   instead, where the Legacy Viewer always answers in the main window
    ///   (a visible difference, so that the result shows where the user is
    ///   working).
    pub fn show_created(&mut self, inv: &Inventory, id: Uuid) {
        self.anchor = Some(id);
        if std::mem::take(&mut self.created_in_all) {
            self.show_original(inv, id);
            return;
        }
        self.select_here(inv, id);
    }

    /// Demo: press the Detach and Delete confirmation's button
    /// (`AURORA_DEMO_WORN=detach-delete-confirm`, `AURORA_DEMO_GESTURES=delete`).
    pub fn demo_confirm_detach_delete(&mut self, inv: &Inventory, prefs: &InventoryPreferences, facts: &Facts) -> Vec<InvAction> {
        let mut actions = Vec::new();
        if let Some(EditDialog::DetachDelete(ids)) = self.dialog.take() {
            delete::start_detach(inv, self, prefs, facts, &mut actions, ids);
        }
        actions
    }

    /// Demo: whether a Detach and Delete still waits for the take-off.
    pub fn demo_detach_waiting(&self) -> bool {
        self.detach_delete.is_some()
    }

    /// "Detach and Delete" from the worn object's menu: ask the same
    /// confirmation as Inventory's own entry, without opening the window.
    /// Nothing opens while another dialog or a delete is under way; the
    /// error says why it cannot be done, for chat.
    pub fn ask_detach_delete(&mut self, inv: &Inventory, prefs: &InventoryPreferences, facts: &Facts, id: Uuid) -> Result<(), String> {
        if self.dialog.is_some() || self.pending.is_some() || self.pending_delete.is_some() || self.detach_delete.is_some() {
            return Err(aurora_i18n::tr!("ui-inventory-delete-detach-busy").into());
        }
        if id.is_nil() || !delete::detach_allowed(inv, &[id], prefs, facts) {
            return Err(aurora_i18n::tr!("ui-inventory-delete-detach-refused").into());
        }
        self.detach_from_world = true;
        self.dialog = Some(EditDialog::DetachDelete(vec![id]));
        Ok(())
    }

    /// Every window's waiting Detach and Delete that asked any of `items` off.
    fn detach_waits<'a>(&'a mut self, items: &'a [Uuid]) -> impl Iterator<Item = &'a mut delete::DetachDelete> + 'a {
        let windows = self.windows.iter_mut().map(|w| &mut w.state.detach_delete);
        std::iter::once(&mut self.detach_delete)
            .chain(windows)
            .flatten()
            .filter(|pending| pending.takes_off(items))
    }

    /// The app detached `items` itself (an incomplete outfit or a temporary
    /// attachment, `World::recover_attachment_removal`): no outfit update
    /// runs, so the wait that asked them off must not read that as refused.
    pub fn take_off_sent(&mut self, items: &[Uuid]) {
        for pending in self.detach_waits(items) {
            pending.take_off_sent();
        }
    }

    /// The take-off of `items` was refused for `reason`, which the app wrote
    /// in this window's message: the wait that asked them off keeps it, so a
    /// secondary window says it too, and this window's message is cleared
    /// when the wait is not its own.
    pub fn detach_refused(&mut self, items: &[Uuid], reason: &str) {
        let own = self.detach_delete.as_ref().is_some_and(|pending| pending.takes_off(items));
        let mut claimed = false;
        for pending in self.detach_waits(items) {
            pending.refused(reason);
            claimed = true;
        }
        if claimed && !own {
            self.message.clear();
        }
    }

    fn show_original_in(&mut self, inv: &Inventory, id: Uuid, tab: usize) {
        self.pending_select = None;
        self.copied_pin = None;
        self.switch_filter_tab(tab);
        self.keyboard_selection = false;
        // first: leaving advanced mode puts the quick-search text back
        self.leave_advanced();
        self.search.clear();
        self.filters = view::Filters::for_tab(tab);
        self.saved_filters = None;
        self.filters_initialized = true;
        self.links_filter = None;
        self.expand_all = None;
        self.selected = Some(id);
        self.selection.clear();
        self.selection.insert(id);
        self.reveal_item(inv, id);
    }

    /// "Show in inventory" from a notification or an inventory link: like
    /// `show_original`, on the Received tab for what sits in the
    /// Marketplace inbox (and the inbox itself), which the main tab leaves
    /// out (#752, #1604).
    pub fn show_notified(&mut self, inv: &Inventory, id: Uuid) {
        let tab = if crate::world::inventory::actions::system(inv, 50)
            .is_some_and(|inbox| crate::world::inventory::actions::under(inv, id, inbox))
        {
            RECEIVED_TAB
        } else {
            0
        };
        self.show_original_in(inv, id, tab);
    }

    /// LLPanelMainInventory::onClearSearch / LLOpenFoldersWithSelection
    /// (indra/newview/llpanelmaininventory.cpp): reopen the selected path
    /// without replacing the selection or the window's current tab/filters.
    fn reveal_item(&mut self, inv: &Inventory, id: Uuid) {
        self.reveal = Some(id);
        self.reveal_path.clear();
        self.open_path(inv, id);
    }

    /// The folders above `id` open with the next list drawn.
    fn open_path(&mut self, inv: &Inventory, id: Uuid) {
        let mut parent = rules::parent(inv, id);
        while let Some(id) = parent {
            if !self.reveal_path.insert(id) {
                break;
            }
            let Some(folder) = inv.folders.get(&id) else {
                break;
            };
            if folder.library {
                self.reveal_path.insert(inv.root);
            }
            parent = (!folder.info.parent.is_nil()).then_some(folder.info.parent);
        }
    }

    /// Open these folders (a demo scenario's starting state).
    pub(crate) fn open_folders(&mut self, ids: impl IntoIterator<Item = Uuid>) {
        self.plain.open_all(ids);
    }

    /// Reveal a folder with its contents expanded for direct inventory management.
    pub fn show_folder(&mut self, inv: &Inventory, id: Uuid) {
        self.show_original(inv, id);
        self.reveal_path.insert(id);
    }

    pub fn selected_ids(&self, id: Uuid) -> Vec<Uuid> {
        let mut ids: Vec<_> = if self.selection.contains(&id) {
            keyboard::shown_selection(self)
        } else {
            vec![id]
        };
        // (the row clicked is shown)
        if !ids.contains(&id) {
            ids.push(id);
        }
        ids.sort();
        ids
    }

    pub(crate) fn find_links(&mut self, id: Uuid) {
        self.switch_filter_tab(0);
        self.search.clear();
        if self.saved_filters.is_none() {
            self.saved_filters = Some(self.filters.clone());
        }
        self.filters.links = view::Links::Only;
        self.filters.always_folders = false;
        self.filters_initialized = true;
        self.links_filter = Some(id);
        self.fetch_all = true;
    }
    /// Advanced search on: what was typed in quick search becomes its rules
    /// (`SmartQuery::from_quick`), so nothing is lost.
    pub(crate) fn enter_advanced(&mut self, field: view::SearchField) {
        if self.advanced {
            return;
        }
        self.advanced = true;
        self.filters_initialized = true;
        self.quick_text = std::mem::take(&mut self.search);
        self.filters.smart = Some(smart::SmartQuery::from_quick(&self.quick_text, field));
    }
    /// Back to quick search, its text as it was left.
    pub(crate) fn leave_advanced(&mut self) {
        if !self.advanced {
            return;
        }
        self.advanced = false;
        self.active_smart = None;
        self.filters.smart = None;
        if self.similar {
            self.end_similar();
        }
        self.search = std::mem::take(&mut self.quick_text);
    }
    /// The filters Find links or Find similar set aside come back. Taken in
    /// advanced mode, they hold its rules: quick search leaves them out.
    pub(crate) fn restore_saved_filters(&mut self) {
        if let Some(filters) = self.saved_filters.take() {
            self.filters = filters;
            if !self.advanced {
                self.filters.smart = None;
            }
        }
    }
    /// The search field's clear button. Typed text goes alone: the filters
    /// stay, the creation date included (#5494), as Firestorm keeps them
    /// (LLPanelMainInventory::onClearSearch, FIRE-5160 "Don't reset inventory
    /// filter when clearing search term", indra/newview/llpanelmaininventory.cpp).
    /// Firestorm is followed over Alchemy and the Second Life viewer, whose
    /// onClearSearch also resets the types and the links: a filter set on
    /// purpose should outlive a search. Find links mode gives back the
    /// filters it set aside. With nothing typed, the button (shown while a
    /// filter is on) resets the filters, as the finder's Reset does.
    pub(crate) fn clear_search_field(&mut self) {
        if self.links_filter.take().is_some() {
            self.restore_saved_filters();
        } else if !self.search.is_empty() {
            self.search.clear();
        } else {
            // The tab's own defaults: the Worn tab leaves the links out.
            self.filters = view::Filters::for_tab(self.tab);
            self.saved_filters = None;
            if self.advanced {
                // Clearing empties the rules; the window stays in advanced mode.
                self.filters.smart = Some(Default::default());
                self.active_smart = None;
                self.similar = false;
            }
        }
    }
    /// Show a saved smart search (`id`) or an unsaved query (None) in this
    /// window, over the whole inventory.
    pub(crate) fn open_smart(&mut self, id: Option<u64>, query: smart::SmartQuery) {
        self.switch_filter_tab(0);
        if !self.advanced {
            self.quick_text = std::mem::take(&mut self.search);
            self.advanced = true;
        }
        self.search.clear();
        self.filters.smart = Some(query);
        self.filters_initialized = true;
        self.links_filter = None;
        self.active_smart = id;
        self.fetch_all = true;
    }

    /// Find similar: like Find all links, the filters in place come back
    /// when its chip is removed.
    pub(crate) fn find_similar(&mut self, query: smart::SmartQuery) {
        self.switch_filter_tab(0);
        if self.saved_filters.is_none() {
            self.saved_filters = Some(self.filters.clone());
        }
        self.filters = view::Filters::default();
        self.open_smart(None, query);
        self.similar = true;
    }
    /// Find similar undone in place: back to the filters it set aside,
    /// still in advanced mode.
    pub(crate) fn end_similar(&mut self) {
        self.similar = false;
        self.restore_saved_filters();
    }
    pub(crate) fn finding_similar(&self) -> bool {
        self.similar
    }
    /// The rules of the advanced search, None in quick search.
    pub(crate) fn smart_query(&mut self) -> Option<&mut smart::SmartQuery> {
        self.filters.smart.as_mut()
    }

    fn switch_filter_tab(&mut self, tab: usize) {
        if self.tab == tab {
            return;
        }
        let mut next = std::mem::take(&mut self.tab_filters[tab.min(4)]);
        self.swap_filters(&mut next);
        self.tab_filters[self.tab.min(4)] = next;
        self.tab = tab;
        self.forget_fetch_walks();
    }

    /// The finder in use changes places with `other`.
    fn swap_filters(&mut self, other: &mut TabFilters) {
        std::mem::swap(&mut self.filters_initialized, &mut other.filters_initialized);
        std::mem::swap(&mut self.filters, &mut other.filters);
        std::mem::swap(&mut self.saved_filters, &mut other.saved_filters);
        std::mem::swap(&mut self.advanced, &mut other.advanced);
        std::mem::swap(&mut self.quick_text, &mut other.quick_text);
        std::mem::swap(&mut self.active_smart, &mut other.active_smart);
        std::mem::swap(&mut self.similar, &mut other.similar);
        std::mem::swap(&mut self.links_filter, &mut other.links_filter);
    }

    /// Another list is about to show: what it needs is asked for again.
    fn forget_fetch_walks(&mut self) {
        self.fetch_generation = None;
        self.fetch_walked = None;
        self.tree_walked = None;
    }
    /// The list is the flattened result tree, drawn row by row in sight only
    /// (`search_scroll`): a search or a filter, and every tab but the plain
    /// inventory — Received Items included, whose purchases pile up into
    /// thousands of rows.
    fn result_view(&self) -> bool {
        !self.search.trim().is_empty() || self.filters.active_in(self.tab) || self.links_filter.is_some() || self.tab >= RECEIVED_TAB
    }

    /// The list shows one folder flat, the Legacy Viewer's single folder
    /// mode: Aurora's explorer, or the Legacy-style window of "Open in a new
    /// window" outside a search. Its folders are gone into, never opened in
    /// place, and its menu has "Open" (LLFolderBridge::
    /// addOpenFolderMenuOptions, with `comb_single_folder_inv` active).
    pub(super) fn lists_flat(&self) -> bool {
        match self.aurora {
            Some(frame) => frame.explorer,
            None => self.single_folder.is_some() && !self.result_view(),
        }
    }

    fn select(&mut self, ui: &egui::Ui, id: Uuid, secondary: bool) {
        // the user's own choice, even of the row already selected: a copied
        // folder still waiting is not selected over it (`PendingSelect`)
        self.drop_copied();
        clipboard::request_focus(ui, self);
        self.keyboard_selection = false;
        self.focus = None;
        if secondary && self.selection.contains(&id) {
            self.selected = Some(id);
            return;
        }
        let mods = ui.input(|i| i.modifiers);
        if mods.shift && !secondary {
            let order = if self.result_view() {
                &self.result_tree.order
            } else {
                &self.plain.order
            };
            if let Some((a, b)) = self
                .anchor
                .and_then(|a| order.iter().position(|id| *id == a))
                .zip(order.iter().position(|row| *row == id))
            {
                if !mods.command {
                    self.selection.clear();
                }
                self.selection.extend(order[a.min(b)..=a.max(b)].iter().copied());
            } else {
                self.selection.insert(id);
            }
        } else if mods.command && !secondary {
            if !self.selection.remove(&id) {
                self.selection.insert(id);
            }
            self.anchor = Some(id);
        } else {
            self.selection.clear();
            self.selection.insert(id);
            self.anchor = Some(id);
        }
        self.selected = Some(id);
    }
}

use tree::folder_icon;

/// The owner and the creator of an item with the place each is named in
/// under RLVa's `@shownames`, as LLSidepanelItemInfo::refreshFromItem and
/// LLFloaterProperties do (indra/newview/llsidepaneliteminfo.cpp,
/// llfloaterproperties.cpp): the owner is hidden unless excepted
/// (canShowName(SNC_DEFAULT, owner)), the creator only when they also own
/// the item or stand in a region around (RlvUtil::isNearbyAgent). The owner
/// first, then the creator; a nil id (no creator sent, a group's item)
/// names no one.
pub(crate) fn resident_scopes(it: &aurora_net::inventory::InvItem) -> [(Uuid, crate::world::names::NameScope); 2] {
    use crate::world::names::NameScope;
    let owner = if it.group_owned { Uuid::nil() } else { it.owner };
    [(it.owner, NameScope::Owner), (it.creator, NameScope::Creator { owner })]
}

/// How often the creator column's names are read again, for the renames,
/// and while some are still unknown.
const CREATOR_NAMES_REFRESH: std::time::Duration = std::time::Duration::from_secs(2);

/// The creator column's names when it shows none: one map shared by every
/// frame, so that a sort context made from it is not made again each frame.
fn no_creator_names() -> std::sync::Arc<std::collections::HashMap<(Uuid, Uuid), Option<String>>> {
    static EMPTY: std::sync::LazyLock<std::sync::Arc<std::collections::HashMap<(Uuid, Uuid), Option<String>>>> =
        std::sync::LazyLock::new(Default::default);
    EMPTY.clone()
}

/// Every creator and owner among the items (each record's own, a link's
/// included: the column's key, `aurora::rows::creator_key`, is its
/// original's, which is a record too, or its own when the original is not
/// loaded), with how many records hold each. Read whole once, then followed
/// record by record through the items' journal (`Items::changed_since`):
/// an inventory of 200,000 items is not read again at each change.
#[derive(Default)]
struct CreatorKeys {
    of: HashMap<Uuid, (Uuid, Uuid)>,
    count: HashMap<(Uuid, Uuid), u32>,
    /// The items' revision read up to.
    revision: Option<u64>,
    /// Bumped when the set of keys changes.
    version: u64,
}

impl CreatorKeys {
    fn key(it: &aurora_net::inventory::InvItem) -> Option<(Uuid, Uuid)> {
        (!it.creator.is_nil()).then_some((it.creator, if it.group_owned { Uuid::nil() } else { it.owner }))
    }

    /// Brings the keys up to the items' revision, `version` bumped when the
    /// set changed.
    fn update(&mut self, items: &crate::world::inventory::items::Items) {
        if self.revision == Some(items.revision()) {
            return;
        }
        let changed: Option<Vec<Uuid>> = self.revision.and_then(|from| items.changed_since(from)).map(Iterator::collect);
        let mut grew_or_shrank = false;
        match changed {
            Some(ids) => {
                for id in ids {
                    let old = self.of.remove(&id);
                    let new = items.get(&id).and_then(Self::key);
                    if old == new {
                        if let Some(key) = new {
                            self.of.insert(id, key);
                        }
                        continue;
                    }
                    if let Some(key) = old
                        && let Some(n) = self.count.get_mut(&key)
                    {
                        *n -= 1;
                        if *n == 0 {
                            self.count.remove(&key);
                            grew_or_shrank = true;
                        }
                    }
                    if let Some(key) = new {
                        self.of.insert(id, key);
                        let n = self.count.entry(key).or_insert(0);
                        grew_or_shrank |= *n == 0;
                        *n += 1;
                    }
                }
            }
            None => {
                let old: HashSet<(Uuid, Uuid)> = self.count.keys().copied().collect();
                self.of.clear();
                self.count.clear();
                for (id, it) in items.iter() {
                    if let Some(key) = Self::key(it) {
                        self.of.insert(*id, key);
                        *self.count.entry(key).or_insert(0) += 1;
                    }
                }
                grew_or_shrank = self.revision.is_none() || self.count.len() != old.len() || self.count.keys().any(|k| !old.contains(k));
            }
        }
        self.revision = Some(items.revision());
        if grew_or_shrank {
            self.version += 1;
        }
    }

    fn keys(&self) -> impl Iterator<Item = (Uuid, Uuid)> + '_ {
        self.count.keys().copied()
    }
}
const CREATOR_NAMES_PENDING: std::time::Duration = std::time::Duration::from_millis(250);

/// What a notecard's text in the preview pane was read for: the notecard
/// (the link's original), its asset, and whether the agent may read it
/// now (`world::inventory::preview::can_read`, RLVa's @viewnote included).
/// A save gives a new asset and a change of rights or of RLVa a new key, so
/// the pane never shows a text read under other terms.
pub type PaneKey = (Uuid, Uuid, bool);

/// The pane's key for `item`, `None` when it is no notecard.
pub fn pane_key(inv: &crate::world::inventory::Inventory, item: Uuid, god_level: u8) -> Option<PaneKey> {
    let original = crate::world::inventory::actions::original(inv, item)?;
    let it = inv.items.get(&original).filter(|it| it.asset_type == 7)?;
    Some((
        original,
        it.asset_id,
        crate::world::inventory::preview::can_read(inv, original, god_level),
    ))
}

/// A notecard's text for the preview pane.
#[derive(Clone, Debug, PartialEq)]
pub enum PaneText {
    Loading,
    Text(String),
    /// Not to be read here (`world::inventory::preview::can_read`), or the
    /// download failed: why.
    Unavailable(String),
}

/// The stand-ins of the owners and creators `@shownames` hides, each by the
/// field that shows it: the Legacy Viewer answers for each field, so a
/// resident hidden as the owner of an item is still named as the creator of
/// another one that they neither own nor stand near.
pub(crate) type HiddenNames = std::collections::HashMap<(Uuid, crate::world::names::NameScope), String>;

/// The name the creator column shows for an item made by `creator` and
/// owned by `owner` (nil for a group's): "You", the stand-in where
/// `@shownames` hides them (`resident_scopes`, as the properties' field),
/// their name, or `None` while it is not known.
pub(crate) fn creator_label(world: &World, creator: Uuid, owner: Uuid) -> Option<String> {
    use crate::world::names::NameScope;
    let scope = NameScope::Creator { owner };
    if creator == world.agent_id {
        Some(aurora_i18n::tr!("inventory-owner-you").to_owned())
    } else if !world.rlva_shows_name(scope, creator) {
        Some(world.social.name_in(scope, &creator))
    } else {
        world
            .social
            .avatar_names
            .complete_in(NameScope::Roster, &creator)
            .or_else(|| world.social.names.get(&creator).cloned())
    }
}

/// Notes in `hidden` the stand-in of the owner and of the creator of `it`
/// where `@shownames` hides them.
pub(crate) fn hide_residents(world: &World, it: &aurora_net::inventory::InvItem, hidden: &mut HiddenNames) {
    for (resident, scope) in resident_scopes(it) {
        if !resident.is_nil() && !world.rlva_shows_name(scope, resident) {
            hidden.insert((resident, scope), world.social.name_in(scope, &resident));
        }
    }
}

/// II_FLAGS_OBJECT_HAS_MULTIPLE_ITEMS / LLInventoryIcon::getIconName
/// (Firestorm indra/{llinventory,newview}, originally LGPL 2.1).
pub const OBJECT_HAS_MULTIPLE_ITEMS: u32 = 0x200000;

pub fn item_icon(asset_type: i32, inv_type: i32, flags: u32) -> &'static str {
    match (asset_type, inv_type) {
        (6, _) if flags & OBJECT_HAS_MULTIPLE_ITEMS != 0 => "Inv_Object_Multi",
        (_, 15) => "Inv_Snapshot",
        (0, _) => "Inv_Texture",
        (1, _) => "Inv_Sound",
        (2, _) => "Inv_CallingCard",
        (3, _) => "Inv_Landmark",
        (5 | 13, _) => wearable_icon(asset_type, flags),
        (6, _) => "Inv_Object",
        (7, _) => "Inv_Notecard",
        // LLInventoryIcon::getIconName: SST_LUA scripts get Inv_Script_Luau
        (10, _) if aurora_net::scripts::is_slua_item(flags) => "Inv_Script_Luau",
        (10, _) => "Inv_Script",
        (20, _) => "Inv_Animation",
        (21, _) => "Inv_Gesture",
        (24, _) => "Inv_LinkItem",
        (25, _) => "Inv_LinkFolder",
        (49, _) => "Inv_Mesh",
        (56, _) => settings_icon(flags),
        (57, _) => "Inv_Material",
        _ => "Inv_Invalid",
    }
}

/// LLSettingsType::fromInventoryFlags / getIconName (indra/llinventory/
/// llinventorysettings.cpp): the low byte of a settings item's flags is its
/// kind, 0 sky, 1 water, 2 day cycle; any other keeps the generic icon.
fn settings_icon(flags: u32) -> &'static str {
    match flags & 0xff {
        0 => "Inv_SettingsSky",
        1 => "Inv_SettingsWater",
        2 => "Inv_SettingsDay",
        _ => "Inv_Settings",
    }
}

/// LLInventoryIcon::assignWearableIcon / LLWearableType::inventoryFlagsToWearableType
/// (indra/newview/llinventoryicon.cpp, indra/llappearance/llwearabletype.cpp).
/// Only the low byte is a wearable type; the remaining inventory flags are independent.
fn wearable_icon(asset_type: i32, flags: u32) -> &'static str {
    match (asset_type, flags & 0xff) {
        (13, 0) => "Inv_BodyShape",
        (13, 1) => "Inv_Skin",
        (13, 2) => "Inv_Hair",
        (13, 3) => "Inv_Eye",
        (5, 4) => "Inv_Shirt",
        (5, 5) => "Inv_Pants",
        (5, 6) => "Inv_Shoe",
        (5, 7) => "Inv_Socks",
        (5, 8) => "Inv_Jacket",
        (5, 9) => "Inv_Gloves",
        (5, 10) => "Inv_Undershirt",
        (5, 11) => "Inv_Underpants",
        (5, 12) => "Inv_Skirt",
        (5, 13) => "Inv_Alpha",
        (5, 14) => "Inv_Tattoo",
        (5, 15) => "Inv_Physics",
        (5, 16) => "Inv_Universal",
        (13, _) => "Inv_BodyShape",
        _ => "Inv_Clothing",
    }
}

/// LLItemBridge::getIcon/getIconOverlay (indra/newview/llinventorybridge.cpp):
/// links retain the original's type, wearable subtype and multi-object flags.
/// Missing and cyclic targets retain the generic link icon until metadata arrives.
pub(crate) fn inventory_item_icon(inv: &Inventory, it: &aurora_net::inventory::InvItem, p: &Palette) -> (&'static str, egui::Color32) {
    if !matches!(it.asset_type, 24 | 25) {
        return (
            item_icon(it.asset_type, it.inv_type, it.flags),
            item_icon_color(it.asset_type, it.inv_type, p),
        );
    }
    if let Some(id) = rules::original(inv, it.id) {
        if let Some(target) = inv.items.get(&id) {
            return (
                super::icons::inventory_link_name(item_icon(target.asset_type, target.inv_type, target.flags)),
                item_icon_color(target.asset_type, target.inv_type, p),
            );
        }
        if let Some(folder) = inv.folders.get(&id) {
            return (
                super::icons::inventory_link_name(tree::folder_icon(folder.info.type_default, false)),
                p.violet_light,
            );
        }
    }
    (if it.asset_type == 25 { "Inv_LinkFolder" } else { "Inv_LinkItem" }, p.muted)
}

fn resolved_item_type_icon(ui: &mut egui::Ui, icons: &Icons, inv: &Inventory, it: &aurora_net::inventory::InvItem, p: &Palette) {
    let (name, color) = inventory_item_icon(inv, it, p);
    tree::icon(ui, icons, name, p, Some(color));
}

/// The height of an item row in Aurora's lists, shared with Appearance.
pub const AURORA_ROW_HEIGHT: f32 = aurora::rows::HEIGHT;

/// The tint of an item's type icon, the same in every window that lists
/// items (inventory, Appearance, contents, properties): one colour per
/// family, so a row's kind reads before its name.
pub fn item_icon_color(asset_type: i32, inv_type: i32, p: &Palette) -> egui::Color32 {
    match (asset_type, inv_type) {
        (_, 15) | (0 | 57, _) => p.indigo_light,
        (6 | 49, _) => p.amber,
        (5, _) => p.rose,
        (2 | 13, _) => p.violet_light,
        (1 | 10 | 20 | 21, _) => p.teal,
        (7, _) => p.success,
        (3 | 56, _) => p.warn,
        _ => p.muted,
    }
}

fn icon(ui: &mut egui::Ui, icons: &Icons, name: &str, p: &Palette) {
    tree::icon(ui, icons, name, p, None);
}

fn item_row(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    inv: &Inventory,
    id: &Uuid,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
) {
    if st.aurora.is_some() {
        aurora::rows::item(ui, p, icons, inv, *id, st, prefs, facts, actions);
        return;
    }
    tree_spacing(ui);
    let Some(it) = inv.items.get(id) else {
        return;
    };
    st.visible.push(*id);
    ui.horizontal(|ui| {
        let opacity = ui.opacity();
        ui.multiply_opacity(clipboard::opacity(inv, st, *id));
        ui.spacing_mut().item_spacing.x = 4.0;
        resolved_item_type_icon(ui, icons, inv, it, p);
        if rename_row(ui, p, inv, *id, st, actions) {
            return;
        }
        let worn = facts.worn_label(inv, *id);
        let font_id = egui::FontId::proportional(13.0);
        let shown = it.name.as_str();
        let mut label = super::widgets::name_with_suffix(shown, "", font_id, p.ink);
        // A link's target type: a link to a gesture is never italic.
        let target_type = rules::original(inv, *id)
            .and_then(|target| inv.items.get(&target))
            .map(|target| target.asset_type);
        let style = rows::label_style(worn.is_some(), it.asset_type, target_type);
        if let Some(section) = label.sections.first_mut() {
            if style.bold {
                super::widgets::embolden(ui, &mut section.format);
            }
            section.format.italics = style.italics;
        }
        // Firestorm's " (link)" and " (worn)" suffixes, in its order, as the
        // tags of Aurora's rows, before the rights.
        let link = style.link.then(|| rows::link_tag(inv, *id));
        let tags: Vec<_> = rows::row_tags(worn, link)
            .into_iter()
            .map(|(text, active)| (p, text, super::widgets::reserve_row_tag(ui, &mut label, text, p), active))
            .collect();
        let permissions = permissions::Permissions::inventory(inv, *id).map(|permissions| permissions.with_next_owner(st.show_next_owner));
        if let Some(permissions) = permissions {
            // Keep each item's rights next to its name: a very long sibling
            // must not push every row's badges outside the horizontal viewport.
            permissions.append_suffix(ui, &mut label, p);
        }
        let r = ui
            .push_id(("inv_item", it.id), |ui| {
                super::widgets::inventory_item_label_tagged(
                    ui,
                    label,
                    st.selection.contains(id),
                    egui::Sense::click_and_drag(),
                    style.bold,
                    &tags,
                )
            })
            .inner;
        ui.set_opacity(opacity);
        item_response(ui, p, inv, it, r, permissions, st, prefs, facts, actions);
    });
}

/// What an item's row does, whichever window draws it: drag and drop, its
/// tooltip, selection, double-click and right-click menu.
#[allow(clippy::too_many_arguments)]
fn item_response(
    ui: &mut egui::Ui,
    p: &Palette,
    inv: &Inventory,
    it: &aurora_net::inventory::InvItem,
    r: egui::Response,
    permissions: Option<permissions::Permissions>,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
) -> egui::Response {
    let id = it.id;
    // One response handles clicks and dragging; a separate drag-source
    // interaction overlay used to consume secondary clicks on the label.
    drag::source(ui, &r, it.id, false, st);
    clipboard::demo_row(&r, st, it.id);
    task_drop::target(ui, p, &r, inv, it.parent, actions);
    // An item's row takes a drop for the folder holding it, as Firestorm's
    // LLFolderViewItem::handleDragAndDrop hands it to mParentFolder
    // (indra/llui/llfolderviewitem.cpp): the folder the row is listed in,
    // or the one above it in a tree. A drop from that same folder moves
    // nothing and is refused (`drag::changes`).
    drag::target(ui, p, &r, inv, it.parent, st, prefs, facts, actions);
    super::widgets::demo::rez_row(&r, it.id);
    super::widgets::demo::worn_row(&r, it.id);
    st.hover.record(&r, id, permissions);
    // A drop that stayed within egui's click distance is no click: the
    // dragged selection stays selected.
    let click = (r.clicked() && !drag::dragged_this_press(ui.ctx())) || r.secondary_clicked();
    row_click_sound(&r, click, st.selection.contains(&id));
    if click {
        st.select(ui, id, r.secondary_clicked());
        reveal_clicked_row(ui, &r, st, id);
    }
    revealed_row(ui, &r, st, it.id);
    if r.double_clicked() {
        context::double_click(inv, id, st, prefs, facts, actions);
    }
    super::menu::context_menu(&r, p, |ui| context::show(ui, p, inv, id, st, prefs, facts, actions));
    r
}

fn folder_row(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    inv: &Inventory,
    id: Uuid,
    open: &mut bool,
    branches: bool,
    state: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
) {
    if state.aurora.is_some() {
        aurora::rows::folder(ui, p, icons, inv, id, open, branches, state, prefs, facts, actions);
        return;
    }
    let Some(folder) = inv.folders.get(&id) else { return };
    let name = folder_name(inv, id);
    let fetch_state = folder.state;
    ui.horizontal(|ui| {
        let opacity = ui.opacity();
        ui.multiply_opacity(clipboard::opacity(inv, state, id));
        ui.spacing_mut().item_spacing.x = 4.0;
        // A single folder list has no carets: its folders are gone into. A
        // folder known to be empty has none either (`rows::branches`). The
        // caret's place stays, so the icons line up.
        let flat = state.lists_flat();
        let lead = if flat || !branches {
            ui.allocate_exact_size(tree::CARET, egui::Sense::hover()).0
        } else {
            let resp = tree::caret(ui, p, *open);
            clipboard::demo_caret(&resp, state, id);
            if resp.clicked() {
                *open = !*open;
            }
            resp.rect
        };
        let tint = folder_colors::tint(prefs, id);
        tree::icon(ui, icons, folder_icon(folder.info.type_default, *open && !flat), p, tint);
        let label = match fetch_state {
            FetchState::Fetching => aurora_i18n::tr!("status-name-loading", name = name.to_string()),
            FetchState::Failed => aurora_i18n::tr!("ui-inventory-failed-2", name = name.to_string()),
            _ => name.clone(),
        };
        state.visible.push(id);
        if rename_row(ui, p, inv, id, state, actions) {
            return;
        }
        let sense = if folder_draggable(inv, id, prefs) {
            egui::Sense::click_and_drag()
        } else {
            egui::Sense::click()
        };
        let mut job = tree::name(&label, p);
        // the " (Protected) " suffix of LLFolderViewItem::drawLabel
        // (indra/llui/llfolderviewitem.cpp), as the rows' tag
        let tag = prefs.protected.contains(&id).then(|| {
            let text = aurora_i18n::tr!("inventory-pill-protected");
            (p, text, super::widgets::reserve_row_tag(ui, &mut job, text, p), false)
        });
        let r = super::widgets::inventory_item_label_tagged(ui, job, state.selection.contains(&id), sense, false, tag.as_slice());
        ui.set_opacity(opacity);
        if folder_response(ui, p, inv, id, r, Some(lead), open, state, prefs, facts, actions).double_clicked() && (branches || flat) {
            *open = !*open;
        }
    });
}

/// Personal folders and saved outfits use the shared move validation on drop.
fn folder_draggable(inv: &Inventory, id: Uuid, prefs: &InventoryPreferences) -> bool {
    rules::relocatable(inv, id, &prefs.protected)
        && inv
            .folders
            .get(&id)
            .is_some_and(|f| f.info.type_default == -1 || crate::world::outfit_folders::in_my_outfits(inv, id))
}

/// What a folder's row does, whichever window draws it: drag and drop (onto
/// the row and `lead`, its caret and icon), selection and right-click menu.
/// The double-click is the caller's: it opens the folder in place or goes
/// into it.
#[allow(clippy::too_many_arguments)]
fn folder_response(
    ui: &mut egui::Ui,
    p: &Palette,
    inv: &Inventory,
    id: Uuid,
    r: egui::Response,
    lead: Option<egui::Rect>,
    open: &mut bool,
    state: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
) -> egui::Response {
    if folder_draggable(inv, id, prefs) {
        drag::source(ui, &r, id, true, state);
    } else {
        drag::record_row(ui.ctx(), state.ui_id, id, r.rect);
    }
    clipboard::demo_row(&r, state, id);
    task_drop::target(ui, p, &r, inv, id, actions);
    // Include the caret and icon while dragging, keeping their normal
    // click gestures independent from selection and drag initiation.
    let mut destination = r.clone();
    if let Some(lead) = lead {
        destination.rect = destination.rect.union(lead);
    }
    drag::target(ui, p, &destination, inv, id, state, prefs, facts, actions);
    drag::navigation::folder(ui, &destination, state.ui_id, id, open);
    state.hover.record(&r, id, None);
    let click = (r.clicked() && !drag::dragged_this_press(ui.ctx())) || r.secondary_clicked();
    row_click_sound(&r, click, state.selection.contains(&id));
    if click {
        state.select(ui, id, r.secondary_clicked());
        reveal_clicked_row(ui, &r, state, id);
    }
    revealed_row(ui, &r, state, id);
    super::menu::context_menu(&r, p, |ui| context::show(ui, p, inv, id, state, prefs, facts, actions));
    r
}

/// The Library and Marketplace inbox already had their own path labels.
fn uses_existing_path_label(inv: &Inventory, id: Uuid) -> bool {
    id == inv.lib_root
        || inv
            .folders
            .get(&id)
            .is_some_and(|folder| category::Category::of_folder(folder.info.type_default) == Some(category::Category::Received))
}

/// Move To and Replace Links keep the same identifying path as Copy Path,
/// even when a translated label matches a resident-created folder.
fn path_component(inv: &Inventory, id: Uuid) -> String {
    if id == inv.root || uses_existing_path_label(inv, id) {
        folder_name(inv, id)
    } else {
        rules::name(inv, id)
    }
}

/// Show the path spelling next to a translated choice before selection.
fn folder_choice(label: String, component: &str) -> String {
    if label == component {
        label
    } else {
        format!("{label} ({component})")
    }
}

pub(crate) fn folder_name(inv: &Inventory, id: Uuid) -> String {
    folder_name_with(inv, id, aurora_i18n::language(), aurora_i18n::text)
}

fn folder_name_with(inv: &Inventory, id: Uuid, language: &str, translate: impl Fn(&'static str) -> &'static str) -> String {
    const FT_TRASH: i32 = 14;
    if id == inv.root {
        return translate("common-my-inventory").to_owned();
    }
    if id == inv.lib_root {
        return translate("common-library").to_owned();
    }
    if let Some(folder) = inv.folders.get(&id) {
        use category::Category;
        let kind = folder.info.type_default;
        let category = Category::of_folder(kind);
        if category == Some(Category::Received) {
            return translate("received-marketplace-folder").to_owned();
        }
        if !matches!(language, "en" | "en-GB" | "en-AU") {
            let name = folder.info.name.as_str();
            let parent = folder.info.parent;
            // Firestorm's buildDisplayName matches a protected type and a
            // recognized stored name, with an exception for Library Accessories.
            // Aurora also recognizes Initial Outfits, Uncompressed Images and
            // Uncompressed Sounds by name at the Library root, even if untyped.
            // Japanese Clothing follows Second Life. Japanese Materials and
            // both the French and Japanese translations of Settings
            // follow Firestorm, which supplies translations missing in Second Life.
            let system_key = if parent == inv.root || folder.library {
                match (category, name) {
                    (Some(Category::Textures), "Textures") => Some("inventory-system-folder-textures"),
                    (Some(Category::Sounds), "Sounds") => Some("inventory-system-folder-sounds"),
                    (Some(Category::CallingCards), "Calling Cards") => Some("inventory-system-folder-calling-cards"),
                    (Some(Category::Landmarks), "Landmarks") => Some("inventory-system-folder-landmarks"),
                    (Some(Category::Clothing), "Clothing") => Some("inventory-system-folder-clothing"),
                    (Some(Category::Objects), "Objects") => Some("inventory-system-folder-objects"),
                    (Some(Category::Notecards), "Notecards") => Some("inventory-system-folder-notecards"),
                    (Some(Category::Scripts), "Scripts") => Some("inventory-system-folder-scripts"),
                    (Some(Category::BodyParts), "Body Parts") => Some("inventory-system-folder-body-parts"),
                    (Some(Category::PhotoAlbum), "Photo Album") => Some("inventory-system-folder-photo-album"),
                    (Some(Category::LostAndFound), "Lost And Found") => Some("inventory-system-folder-lost-and-found"),
                    (Some(Category::Animations), "Animations") => Some("inventory-system-folder-animations"),
                    (Some(Category::Gestures), "Gestures") => Some("inventory-system-folder-gestures"),
                    (Some(Category::Favorites), "Favorite" | "favorite" | "Favorites" | "favorites") => {
                        Some("inventory-system-folder-favorites")
                    }
                    (Some(Category::CurrentOutfit), "Current Outfit") => Some("inventory-system-folder-current-outfit"),
                    (Some(Category::Outfits), "My Outfits") if kind == crate::world::appearance::FT_MY_OUTFITS => {
                        Some("inventory-system-folder-my-outfits")
                    }
                    (Some(Category::Meshes), "Meshes") => Some("inventory-system-folder-meshes"),
                    (Some(Category::Settings), "Settings") => Some("inventory-system-folder-settings"),
                    (Some(Category::Materials), "Material" | "Materials") => Some("inventory-system-folder-materials"),
                    (None, "Trash") if kind == FT_TRASH => Some("inventory-system-folder-trash"),
                    _ => None,
                }
            } else {
                None
            };
            let key = system_key.or_else(|| {
                if folder.library && parent == inv.lib_root {
                    return match name {
                        "Accessories" => Some("inventory-system-folder-accessories"),
                        "Initial Outfits" => Some("inventory-system-folder-initial-outfits"),
                        "Uncompressed Images" => Some("inventory-system-folder-uncompressed-images"),
                        "Uncompressed Sounds" => Some("inventory-system-folder-uncompressed-sounds"),
                        _ => None,
                    };
                }
                // The legacy Friends and All folders may be untyped. Match
                // their names only at the standard locations under Calling Cards.
                let is_calling_cards = |id| {
                    inv.folders.get(&id).is_some_and(|candidate| {
                        (candidate.info.parent == inv.root || (candidate.library && candidate.info.parent == inv.lib_root))
                            && Category::of_folder(candidate.info.type_default) == Some(Category::CallingCards)
                            && candidate.info.name == "Calling Cards"
                    })
                };
                match name {
                    "Friends" if is_calling_cards(parent) => Some("inventory-system-folder-friends"),
                    "All"
                        if is_calling_cards(parent)
                            || inv
                                .folders
                                .get(&parent)
                                .is_some_and(|candidate| candidate.info.name == "Friends" && is_calling_cards(candidate.info.parent)) =>
                    {
                        Some("inventory-system-folder-all")
                    }
                    _ => None,
                }
            });
            if let Some(key) = key {
                let label = translate(key);
                if label != aurora_i18n::text_in("en", key) {
                    return label.to_owned();
                }
            }
        }
    }
    rules::name(inv, id)
}

pub(crate) fn inventory_path(inv: &Inventory, mut id: Uuid) -> String {
    let mut parts = Vec::new();
    let mut seen = HashSet::new();
    while seen.insert(id) && inv.folders.contains_key(&id) {
        parts.push(folder_name(inv, id));
        id = rules::parent(inv, id).unwrap_or(Uuid::nil());
    }
    parts.reverse();
    parts.join(" / ")
}

fn folder_window_contents(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    inv: &mut Inventory,
    root: Uuid,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
) {
    controls::toolbar(ui, p, st, prefs);
    controls::search(ui, p, inv, st, prefs, aurora_i18n::tr!("ui-inventory-filter-inventory-folder"));
    next_owner_control(ui, p, st);
    ui.add_space(3.0);
    let filtered = !st.search.trim().is_empty() || st.links_filter.is_some() || st.filters.active_in(st.tab);
    if filtered {
        request_search(inv, root, st, prefs);
    } else if st.fetch_all {
        load_tree(inv, root, st);
    }
    if filtered {
        st.view.search(
            inv,
            root,
            &st.search,
            prefs,
            &st.filters,
            0,
            st.links_filter,
            facts,
            facts.agent,
            view::now(),
        );
    }
    let list_h = list_height(ui);
    let zone = egui::Frame::new().fill(p.field).show(ui, |ui| {
        clipboard::list_focus(ui, st, list_h);
        if filtered {
            prepare_result_tree(st, inv, root);
            search_scroll(ui, p, icons, inv, st, prefs, facts, actions, list_h);
            return;
        }
        rows::scroll(ui, p, icons, inv, st, prefs, facts, actions, list_h, root, false);
    });
    task_drop::target(ui, p, &zone.response, inv, root, actions);
    drag::target(ui, p, &zone.response, inv, root, st, prefs, facts, actions);
    status(ui, p, inv, root, st, prefs, facts, actions, filtered);
    clipboard::shortcuts(ui, inv, root, st, prefs, facts, actions);
    drag::drop_menu(ui, p, inv, st, prefs, facts, actions);
}

use tree::spacing as tree_spacing;

fn prepare_result_tree(st: &mut InventoryUi, inv: &Inventory, root: Uuid) {
    if let Some(open) = st.expand_all.take() {
        st.result_tree.set_all(&st.view, root, st.tab, open);
        if !open {
            st.scroll_restore = Some(rows::top_after_collapse(st));
        }
    }
    // "Copy to inventory"'s waiting folder opens its path only once the
    // results list it: left out by the search, it would open its parents
    // again every frame while it waits, the user's folding of them undone
    // (LLInventoryPanel::setSelectionByID keeps it until it passes the
    // filter, Firestorm, indra/newview/llinventorypanel.cpp)
    if let Some(id) = st.reveal
        && (!st.pending_select.as_ref().is_some_and(|pending| pending.id == id) || st.view.lists(inv, root, id))
    {
        st.result_tree.reveal(inv, id, st.tab);
    }
    if st.result_tree.prepare(
        &st.view,
        root,
        st.tab,
        st.tab != RECEIVED_TAB && root == inv.root && inv.folders.contains_key(&root),
    ) {
        st.result_width = 0.0;
    }
}

// LLFolderView::arrange/reshape (indra/llui/llfolderview.cpp): long labels
// enlarge the scrollable document, rather than the surrounding floater.
use tree::{height as list_height, scroll as list_scroll};

/// The client ID of the first folder `change` creates: the one selected
/// once it exists (`InventoryUi::expect_created`).
fn created_folder(change: &Mutation) -> Option<Uuid> {
    change.operations.iter().find_map(|op| match op {
        aurora_net::inventory::operations::Operation::Folder { id, .. } => Some(*id),
        _ => None,
    })
}

/// Whether `change` moves an entry into `folder`.
fn moves_into(change: &Mutation, folder: Uuid) -> bool {
    change.operations.iter().any(|op| {
        matches!(op, aurora_net::inventory::operations::Operation::Patch { body, .. }
            if body.has("parent_id") && body["parent_id"].as_uuid() == folder)
    })
}

/// The revealed row, once drawn: centred, and the reveal done. The list's
/// offset already brought it in sight; "Copy to inventory"'s folder takes no
/// scroll animation on top, since one still running when its first items
/// land (up to egui's 0.3 s) would pull the list back from the place
/// `pin_copied_folder` keeps it at.
fn revealed_row(ui: &egui::Ui, row: &egui::Response, st: &mut InventoryUi, id: Uuid) {
    st.note_row_rect(ui, id, row.rect);
    if st.reveal != Some(id) {
        return;
    }
    if !st.pending_select.as_ref().is_some_and(|pending| pending.id == id) {
        scroll_to_row(ui, row, egui::Align::Center);
    }
    st.reveal = None;
    st.reveal_path.clear();
}

fn scroll_to_row(ui: &egui::Ui, row: &egui::Response, align: egui::Align) {
    // Reveal vertically while keeping folder carets and the start of names in
    // view. Aligning a whole, potentially very wide label would also pan right.
    let rect = egui::Rect::from_x_y_ranges(ui.clip_rect().x_range(), row.rect.y_range());
    ui.scroll_to_rect(rect, Some(align));
}

/// The click sound of a row, before `click` selects it: UISndClick for a
/// right click, or a left one on a row not `selected` yet, like
/// LLFolderViewItem::handleRightMouseDown / handleMouseDown (so a
/// double-click sounds once); nothing for a drop within the click distance.
fn row_click_sound(r: &egui::Response, click: bool, selected: bool) {
    let sound = click && (r.secondary_clicked() || !selected);
    super::sound_cues::click_sound(r, sound.then_some(crate::ui_sound::UiSound::Click));
}

/// LLFolderViewItem::handleMouseUp selects on release; like
/// LLFolderView::scrollToShowItem, reveal only what the viewport clips and
/// never interrupt a drag. Aurora also does this for an ordinary row click,
/// without panning horizontally or centring an already visible selection.
fn reveal_clicked_row(ui: &egui::Ui, row: &egui::Response, st: &mut InventoryUi, id: Uuid) {
    if !row.clicked() || !st.selection.contains(&id) {
        return;
    }
    let clip = ui.clip_rect();
    let delta = if row.rect.top() < clip.top() {
        clip.top() - row.rect.top()
    } else if row.rect.bottom() > clip.bottom() {
        clip.bottom() - row.rect.bottom()
    } else {
        return;
    };
    st.scroll_hold = None;
    ui.scroll_with_delta_animation(egui::vec2(0.0, delta), egui::style::ScrollAnimation::none());
}

/// Breakdown of LLPanelMainInventory::updateItemcountText's tooltip
/// (indra/newview/llpanelmaininventory.cpp), shared by both layouts.
fn count_tooltip(inv: &Inventory) -> String {
    aurora_i18n::tr!(
        "inventory-count-tooltip",
        items = aurora_i18n::integer(inv.item_count() as i64),
        folders = aurora_i18n::integer(inv.folders.len() as i64)
    )
}

fn status(
    ui: &mut egui::Ui,
    p: &Palette,
    inv: &Inventory,
    root: Uuid,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
    filtered: bool,
) {
    let (message, color) = st
        .status_message(p, std::time::Instant::now())
        .unwrap_or_else(|| (String::new(), p.muted));
    let count = if filtered {
        aurora_i18n::tr!(
            "ui-inventory-results-objects-loaded",
            value0 = format!("{}", st.view.results.len()),
            value1 = aurora_i18n::integer(inv.total_count() as i64)
        )
    } else {
        aurora_i18n::tr!(
            "ui-inventory-objects-loaded",
            value0 = aurora_i18n::integer(inv.total_count() as i64)
        )
    };
    ui.horizontal(|ui| {
        let (to, in_all) = st.new_folder_target(inv, root, None);
        super::widgets::icon_menu(ui, p, "plus", aurora_i18n::tr!("common-new-folder"), |ui| {
            context::new_menu(
                ui,
                p,
                to,
                st.pending.is_none() && rules::destination(inv, to),
                in_all,
                st,
                prefs,
                actions,
            );
        });
        additional_button(ui, p, st);
        ui.label(
            RichText::new(aurora_i18n::tr!("workspace-inventory-selected", count = st.selection.len()))
                .size(11.0)
                .color(p.muted),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            delete::button(ui, p, inv, st, prefs, facts, actions);
            if st.busy() {
                ui.add(egui::Spinner::new().size(14.0).color(p.violet));
            }
            let label = if message.is_empty() { &count } else { &message };
            ui.add(egui::Label::new(RichText::new(label).size(11.0).color(color)).truncate())
                .on_hover_text(if message.is_empty() {
                    format!("{count}\n{}", count_tooltip(inv))
                } else {
                    format!("{message}\n{count}\n{}", count_tooltip(inv))
                });
        });
    });
}

/// The main window's "Additional inventory window" button, beside "+" as
/// the Legacy Viewer's `new_inv_btn`, lit while that window is open, then
/// the dual-panel button, lit in that layout; the other windows have
/// neither.
fn additional_button(ui: &mut egui::Ui, p: &Palette, st: &mut InventoryUi) {
    if !st.is_main() {
        return;
    }
    let button = ui.scope(|ui| {
        super::widgets::icon_toggle(
            ui,
            p,
            ADDITIONAL_ICON,
            aurora_i18n::tr!("inventory-additional-window"),
            st.additional_open(),
        )
    });
    additional_button_drawn(ui, button.response.rect);
    if button.inner {
        st.toggle_additional_window(ui.ctx());
    }
    let dual = ui.scope(|ui| super::widgets::icon_toggle(ui, p, DUAL_ICON, aurora_i18n::tr!("inventory-dual-panel"), st.dual_layout));
    dual_button_drawn(ui, dual.response.rect);
    st.dual_clicked |= dual.inner;
}

/// Where the dual-panel button was drawn, for the tests to click.
fn dual_button_drawn(ui: &egui::Ui, rect: egui::Rect) {
    if cfg!(test) {
        ui.ctx()
            .data_mut(|data| data.insert_temp(egui::Id::unique("inventory_dual_button"), rect));
    }
}

/// Where the additional window's button was drawn, for the tests to click.
fn additional_button_drawn(ui: &egui::Ui, rect: egui::Rect) {
    if cfg!(test) {
        ui.ctx()
            .data_mut(|data| data.insert_temp(egui::Id::unique("inventory_additional_button"), rect));
    }
}

fn request_search(inv: &mut Inventory, root: Uuid, st: &mut InventoryUi, prefs: &InventoryPreferences) {
    let received = st.tab == RECEIVED_TAB && st.scope.is_nil();
    let library = !received && root == inv.root && prefs.search_library;
    let key = (root, inv.generation, library, prefs.search_trash, prefs.search_outfits);
    if st.fetch_generation == Some(key) && !st.fetch_all {
        return;
    }
    if st
        .fetch_poll
        .is_some_and(|poll| poll.elapsed() < std::time::Duration::from_millis(250))
    {
        return;
    }
    // A load still running: walk again only when a reply moved the tree or
    // emptied a request slot. The walk visits every folder of the scope
    // (17,000 on a large account), and a folder that never loads (too big,
    // the Marketplace's) kept it going four times a second. Once a second
    // whatever happens, for a read that failed and is asked again.
    if st.fetch_all
        && st.fetch_generation == Some(key)
        && st.fetch_walked == Some((inv.generation, inv.queue.len()))
        && st.fetch_poll.is_some_and(|poll| poll.elapsed() < std::time::Duration::from_secs(1))
    {
        return;
    }
    // Same bounded FetchInventoryDescendents2 batches as request_tree, with
    // explicit search scopes. Hidden trash/outfit subtrees aren't fetched.
    let mut todo = if received {
        crate::world::received_items::roots(inv)
    } else {
        vec![root]
    };
    if library {
        todo.push(inv.lib_root);
    }
    let mut seen = HashSet::new();
    let mut requests = Vec::new();
    let mut complete = true;
    while let Some(id) = todo.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(folder) = inv.folders.get(&id) else {
            continue;
        };
        let kind = folder.info.type_default;
        if (kind == 50 && id != root && !received)
            || (kind == 14 && !prefs.search_trash)
            || (matches!(kind, 46 | 48) && !prefs.search_outfits)
        {
            continue;
        }
        complete &= folder.state == FetchState::Fetched;
        if !inv.too_big.contains(&id) && folder.state == FetchState::Unknown && inv.queue.len() + requests.len() < 16 {
            requests.push(id);
        }
        todo.extend(folder.children.iter().copied());
    }
    for id in requests {
        inv.request(id);
    }
    st.fetch_all = !complete;
    st.fetch_generation = Some(key);
    st.fetch_walked = Some((inv.generation, inv.queue.len()));
    st.fetch_poll = Some(std::time::Instant::now());
}

#[allow(clippy::too_many_arguments)]
fn search_scroll(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    inv: &mut Inventory,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
    height: f32,
) -> egui::scroll_area::ScrollAreaOutput<()> {
    tree_spacing(ui);
    let navigated = keyboard::navigate(ui, inv, st, true);
    // the keys chose a row, or changed the selection without choosing one
    // (Esc, Invert selection): a copied folder still waiting gives up its
    // reveal before it would override the keys' scroll or scroll to it
    st.drop_stale_pending();
    let total = st.result_tree.rows.len();
    let mut scroll = list_scroll(ui, height);
    let restore = st.scroll_restore.take();
    let restored = restore.is_some();
    let held = held_place(restore, st.scroll_hold);
    if let Some(offset) = restore {
        scroll = scroll.vertical_scroll_offset(offset);
    }
    let row_height = rows::row_height(ui, p, st);
    if navigated {
        st.scroll_hold = None;
    }
    if navigated && let Some(index) = st.selected.and_then(|id| st.result_tree.order.iter().position(|row| *row == id)) {
        let pitch = row_height + ui.spacing().item_spacing.y;
        scroll = scroll.vertical_scroll_offset(keyboard::scroll_offset(st, index, row_height, pitch, height));
    }
    let pitch = row_height + ui.spacing().item_spacing.y;
    let room = list_room(st, height);
    let end = list_end(0..total, pitch, ui.spacing().item_spacing.y, room);
    if let Some(index) = st.reveal.and_then(|id| st.result_tree.order.iter().position(|row| *row == id)) {
        scroll = scroll.vertical_scroll_offset((index as f32 * pitch - room / 2.0).clamp(0.0, end));
    }
    // a restored place, the keys and a reveal set the offset first; a
    // place only held through an update gives way (`held_place`)
    let stamp = st.result_tree.stamp();
    let pinned = pin_copied_folder(
        st,
        stamp,
        |st, id| st.result_tree.order.iter().position(|row| *row == id),
        (pitch, row_height),
    );
    if let Some(offset) = pinned.filter(|_| (!restored || held) && !navigated) {
        st.scroll_hold = None;
        scroll = scroll.vertical_scroll_offset(offset.min(end));
    }
    let out = if total == 0 {
        scroll.show(ui, |ui| {
            ui.label(
                RichText::new(aurora_i18n::tr!("ui-inventory-no-results-in-the-loaded-folders"))
                    .size(12.0)
                    .color(p.muted),
            );
        })
    } else {
        scroll.show_rows(ui, row_height, total, |ui, range| {
            ui.set_min_width(st.result_width);
            search_rows(ui, p, icons, inv, st, prefs, facts, actions, range);
            ui.set_min_width(st.result_width);
        })
    };
    st.list_viewport = Some((out.state.unclamped_offset().y, out.inner_rect.height()));
    record_list_shown(ui, st, &out);
    drag::navigation::scroll(ui, &out, st.ui_id);
    out
}

#[allow(clippy::too_many_arguments)]
fn search_rows(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    inv: &mut Inventory,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
    range: std::ops::Range<usize>,
) {
    tree_spacing(ui);
    let row_height = rows::row_height(ui, p, st);
    // Keep the complete order for Shift selection, while drawing only rows
    // intersecting the viewport. No arbitrary 500-item result limit.
    let rows = st.result_tree.rows[range].to_vec();
    for row in rows {
        // Measure only viewport rows. Retain their natural width while scrolling
        // vertically, so the horizontal range doesn't vanish with a long label.
        // A rebuilt tree clears it; the viewport width itself is never retained.
        if st.aurora.is_none() {
            let width = row_width(
                ui,
                p,
                inv,
                facts,
                row.id,
                row.folder,
                prefs.protected.contains(&row.id),
                row.depth,
                st.show_next_owner,
            );
            st.result_width = st.result_width.max(width);
        }
        // A Legacy row's own row centres its contents; this one places it at
        // the top, so the row is as tall as it. Centred here, a row that starts
        // at the theme's interact height sits lower and grows past `row_height`.
        let legacy = st.aurora.is_none();
        let draw = |ui: &mut egui::Ui| {
            ui.set_min_height(row_height);
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(row.depth.min(24) as f32 * ui.spacing().indent);
            if row.folder {
                let mut open = row.open;
                folder_row(ui, p, icons, inv, row.id, &mut open, row.branches, st, prefs, facts, actions);
                if open != row.open && row.branches {
                    st.result_tree.toggle(row.id, st.tab);
                }
            } else {
                item_row(ui, p, icons, inv, &row.id, st, prefs, facts, actions);
            }
        };
        if legacy {
            ui.horizontal_top(draw);
        } else {
            ui.horizontal(draw);
        }
    }
}

/// The natural width of a row of the virtual lists: its indentation, its
/// label with the worn or loading suffix and the permissions, the caret and
/// the icon.
fn row_width(
    ui: &mut egui::Ui,
    p: &Palette,
    inv: &Inventory,
    facts: &Facts,
    id: Uuid,
    folder: bool,
    locked: bool,
    depth: usize,
    show_next_owner: bool,
) -> f32 {
    let mut label = rules::name(inv, id);
    if folder {
        label = folder_name(inv, id);
        match inv.folders.get(&id).map(|folder| folder.state) {
            Some(FetchState::Fetching) => label.push_str(aurora_i18n::tr!("status-loading-3")),
            Some(FetchState::Failed) => label.push_str(aurora_i18n::tr!("ui-inventory-failed")),
            _ => {}
        }
    }
    let mut label = super::widgets::name_with_suffix(&label, "", egui::FontId::proportional(13.0), p.ink);
    if !folder {
        let link = inv
            .items
            .get(&id)
            .is_some_and(|it| matches!(it.asset_type, 24 | 25))
            .then(|| rows::link_tag(inv, id));
        for (text, _) in rows::row_tags(facts.worn_label(inv, id), link) {
            super::widgets::reserve_row_tag(ui, &mut label, text, p);
        }
    }
    if folder && locked {
        super::widgets::reserve_row_tag(ui, &mut label, aurora_i18n::tr!("inventory-pill-protected"), p);
    }
    if !folder && let Some(permissions) = permissions::Permissions::inventory(inv, id) {
        permissions.with_next_owner(show_next_owner).append_suffix(ui, &mut label, p);
    }
    let label_width = ui.fonts_mut(|fonts| fonts.layout_job(label).size().x);
    depth.min(24) as f32 * ui.spacing().indent + label_width + 40.0
}

fn rename_row(ui: &mut egui::Ui, p: &Palette, inv: &Inventory, id: Uuid, st: &mut InventoryUi, actions: &mut Vec<InvAction>) -> bool {
    if st.rename.is_none()
        && st.selected == Some(id)
        && st.selection.len() == 1
        && st.pending.is_none()
        && clipboard::list_has_focus(ui, st)
        && rules::renameable(inv, id)
        && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F2))
    {
        st.begin_rename(inv, id);
    }
    let Some(mut edit) = st.rename.take() else {
        return false;
    };
    if edit.id != id {
        st.rename = Some(edit);
        return false;
    }
    if !rules::renameable(inv, id) {
        return false;
    }
    let r = widgets::restricted_text_field(ui, true, &mut edit.name, widgets::TextPolicy::PrintableNoPipe, |b, ui| {
        egui::TextEdit::singleline(b)
            .id(ui.make_persistent_id(("inventory_rename", id)))
            .font(egui::FontId::proportional(13.0))
            .text_color(p.ink)
            .char_limit(63)
            .desired_width(ui.available_width())
            .min_size(egui::vec2(0.0, 20.0))
    });
    if st.reveal == Some(id) {
        scroll_to_row(ui, &r, egui::Align::Center);
        st.reveal = None;
        st.reveal_path.clear();
    }
    // egui releases the editor on Enter/Escape before returning its response.
    let keyboard_owner = r.has_focus() || (r.lost_focus() && ui.memory(|m| m.focused().is_none()));
    if edit.focus {
        r.request_focus();
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), r.id) {
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(0),
                egui::text::CCursor::new(edit.name.chars().count()),
            )));
            state.store(ui.ctx(), r.id);
        }
        edit.focus = false;
    } else if keyboard_owner && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
        clipboard::request_focus(ui, st);
        return true;
    } else if !r.has_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        // LLFolderView::handleKeyHere / onRenamerLost (indra/llui/llfolderview.cpp):
        // completing a rename keeps navigation in this list. A click that
        // moved focus elsewhere keeps its new destination instead. Windows
        // Explorer: Tab goes on to rename the next row, Shift+Tab the one
        // before (Aurora difference: the Legacy Viewer's Tab ends the
        // rename only).
        let submitted = keyboard_owner && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
        // Tab's own Shift, not the pass's last
        let tab = ui.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key {
                    key: egui::Key::Tab,
                    pressed: true,
                    modifiers,
                    ..
                } => Some(modifiers.shift),
                _ => None,
            })
        });
        st.rename = Some(edit);
        finish_rename(inv, st, actions);
        if let Some(back) = tab
            && st.rename.is_none()
        {
            rename_next(inv, st, id, back);
        } else if submitted && st.rename.is_none() {
            clipboard::request_focus(ui, st);
        }
        return true;
    }
    st.rename = Some(edit);
    true
}

/// Renames the row after `id` in the list (before it with `back`) that
/// can be renamed, as Tab does in Windows Explorer's rename.
fn rename_next(inv: &Inventory, st: &mut InventoryUi, id: Uuid, back: bool) {
    let order = keyboard::shown_order(st);
    let Some(at) = order.iter().position(|row| *row == id) else {
        return;
    };
    let next = if back {
        order[..at].iter().rev().find(|row| rules::renameable(inv, **row)).copied()
    } else {
        order[at + 1..].iter().find(|row| rules::renameable(inv, **row)).copied()
    };
    if let Some(next) = next {
        st.selection.clear();
        st.selection.insert(next);
        st.selected = Some(next);
        st.anchor = Some(next);
        st.begin_rename(inv, next);
        st.reveal = Some(next);
    }
}

fn finish_rename(inv: &Inventory, st: &mut InventoryUi, actions: &mut Vec<InvAction>) {
    let Some(mut edit) = st.rename.take() else {
        return;
    };
    if !rules::renameable(inv, edit.id) {
        return;
    }
    let typed = rules::clean_name(&edit.name);
    match typed {
        Ok(name) if name == rules::name(inv, edit.id) => return,
        Ok(name) if st.pending.is_none() => match rules::patch(inv, edit.id, aurora_llsd::llsd_map! { "name" => name }) {
            Ok(change) => {
                actions.push(InvAction::Edit(change));
                st.reveal = Some(edit.id);
                return;
            }
            Err(reason) => st.message = reason,
        },
        Ok(_) => st.message = aurora_i18n::tr!("ui-inventory-wait-for-the-current-change-to-finish").into(),
        Err(reason) => st.message = reason,
    }
    edit.focus = true;
    st.rename = Some(edit);
}

fn finish_hidden_rename(inv: &Inventory, st: &mut InventoryUi, actions: &mut Vec<InvAction>) {
    // Closing the window, filtering or collapsing a parent also ends editing.
    if st.rename.as_ref().is_some_and(|edit| !st.visible.contains(&edit.id)) {
        finish_rename(inv, st, actions);
        st.rename = None;
    }
}

fn next_owner_control(ui: &mut egui::Ui, p: &Palette, st: &mut InventoryUi) {
    if permissions::next_owner_toggle(ui, p, &mut st.show_next_owner) {
        // Re-measure the virtual lists when changing the suffix length.
        st.plain.width = 0.0;
        st.result_width = 0.0;
    }
}

/// Each tab keeps its finder; sharing the quick-search text is optional.
fn set_tab(st: &mut InventoryUi, prefs: &InventoryPreferences, tab: usize) {
    if st.tab == tab {
        return;
    }
    let text = if st.advanced { st.quick_text.clone() } else { st.search.clone() };
    st.searches[st.tab.min(4)] = text.clone();
    st.switch_filter_tab(tab);
    controls::init_filters(st, prefs);
    if !st.advanced {
        st.search = if prefs.separate_searches {
            st.searches[tab.min(4)].clone()
        } else {
            text
        };
    } else {
        st.search.clear();
    }
}

/// The Recent tab keeps its filters between sessions on its own, as the
/// Legacy Viewer keeps its "Recent Items" filter in filters.xml
/// (LLPanelMainInventory::postBuild and ~LLPanelMainInventory,
/// indra/newview/llpanelmaininventory.cpp): the filters it shows become its
/// saved defaults, which the next session starts from (`init_filters`). Its
/// sort order and period are preferences already (`recent_sort`,
/// `recent_hours`). The other tabs keep "Keep by default", as the Legacy
/// Viewer's All Items filter does not persist.
///
/// A window writes only when its own Recent filters change, so two windows
/// (dual pane, extra inventory windows) never overwrite each other every
/// frame: the last one edited wins, like the last panel closed in the Legacy
/// Viewer. A tab never shown has nothing to write.
fn remember_recent_filters(st: &mut InventoryUi, prefs: &mut InventoryPreferences) {
    let live = if st.tab == RECENT_TAB {
        st.filters_initialized.then_some(&st.filters)
    } else {
        let tab = &st.tab_filters[RECENT_TAB];
        tab.filters_initialized.then_some(&tab.filters)
    };
    let Some(live) = live else {
        return;
    };
    if st.recent_remembered.as_ref() == Some(live) {
        return;
    }
    if prefs.filters_for(RECENT_TAB) != live {
        prefs.filters_for_mut(RECENT_TAB).clone_from(live);
    }
    st.recent_remembered = Some(live.clone());
}

/// The combined Received view has no writable background folder. Individual
/// real folder rows still accept the ordinary inventory actions.
fn list_destination(st: &InventoryUi, root: Uuid) -> Uuid {
    if st.tab == RECEIVED_TAB && st.scope.is_nil() {
        Uuid::nil()
    } else {
        root
    }
}

/// Where a typed search looks: under `root`, or, in a pane of the split
/// view's explorer, under the folder the pane shows. A word found only
/// elsewhere then lists nothing, and the pane stays where it is, as each
/// pane of a dual-panel file manager. What is not a typed word (Recent,
/// Worn, an item's links) keeps the whole inventory.
fn search_root(inv: &Inventory, st: &InventoryUi, root: Uuid) -> Uuid {
    let explorer = st.aurora.is_some_and(|frame| frame.layout != aurora::Layout::Compact);
    let typed = !st.search.trim().is_empty() && st.links_filter.is_none();
    if !st.split || !explorer || !typed || st.tab != 0 || !inv.folders.contains_key(&st.browse) {
        return root;
    }

    st.browse
}

/// The root of the tab shown and whether its list is the result tree (a
/// search, a filter or a tab other than the plain inventory), searched and
/// its folders fetched.
fn list_scope(inv: &mut Inventory, st: &mut InventoryUi, prefs: &InventoryPreferences, facts: &Facts) -> (Uuid, bool) {
    let _timed = crate::frame_profile::Scope::new("inv_scope");
    // LLSidepanelInventory::observeInboxModifications/onInboxChanged
    // (indra/newview/llsidepanelinventory.cpp): scope and fetch the full FT_INBOX.
    // Aurora presents it as a tab, as requested, instead of a second bottom pane.
    // A folder window has no tabs: its folder is its root.
    let root = if !st.scope.is_nil() {
        set_tab(st, prefs, 0);
        st.scope
    } else {
        inv.root
    };
    let filtered = st.result_view();
    let root = search_root(inv, st, root);
    if root.is_nil() {
        st.fetch_all = false;
        st.view.results.clear();
    } else if !filtered && st.fetch_all && !st.scope.is_nil() {
        // a folder window loads its whole tree when an operation asks (the
        // main window does it for the root in `show`)
        load_tree(inv, root, st);
    } else if filtered {
        request_search(inv, root, st, prefs);
        st.view.search(
            inv,
            root,
            &st.search,
            prefs,
            &st.filters,
            st.tab,
            st.links_filter,
            facts,
            facts.agent,
            view::now(),
        );
    }
    (root, filtered)
}

/// The list of the tab: the result tree when `filtered`, otherwise the plain
/// tree from `root` (shown as its first row or not).
#[allow(clippy::too_many_arguments)]
fn list(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    inv: &mut Inventory,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
    list_h: f32,
    root: Uuid,
    filtered: bool,
    show_root: bool,
) -> egui::scroll_area::ScrollAreaOutput<()> {
    let _timed = crate::frame_profile::Scope::new("inv_list");
    st.sees_shared_view(prefs);
    st.drop_stale_pending();
    let key = ListKey {
        tab: st.tab,
        filtered,
        root,
    };
    let user = st.list_shown.is_some_and(|shown| user_on_list(ui, shown.rect));
    if user {
        st.copied_pin = None;
        st.copied_free = true;
    }
    hold_list_scroll(st, inv.generation, key, user, ui.input(|i| i.time));
    clipboard::list_focus(ui, st, list_h);
    if root.is_nil() {
        keyboard::nothing_shown(ui, st);
        return list_scroll(ui, list_h).show(ui, |ui| {
            let text = if st.tab == RECEIVED_TAB {
                aurora_i18n::tr!("ui-inventory-no-received-purchases")
            } else {
                aurora_i18n::tr!("ui-inventory-inventory-unavailable")
            };
            ui.label(RichText::new(text).color(p.muted));
        });
    }
    if filtered {
        if st.tab == RECEIVED_TAB {
            // LLInboxInventoryPanel: the purchases are ordinary folder
            // views, closed until opened; each one closes once, when it
            // first shows up, and then keeps what the resident chose
            let fresh: Vec<Uuid> = st
                .view
                .result_folders()
                .filter(|id| *id != root && st.received_shown.insert(*id))
                .collect();
            if !fresh.is_empty() {
                st.result_tree.collapse_folders(fresh, RECEIVED_TAB);
            }
            st.received_badge.acknowledge(inv, &st.view.results);
        }
        if st.tab == RECENT_TAB {
            // Recent follows Firestorm's panel: `LLPanelMainInventory::postBuild`
            // (indra/newview/llpanelmaininventory.cpp) marks the Recent filter as
            // default, so `LLFolderView::update` never auto-opens its folders.
            // Each folder closes once, when it first shows up, then keeps what the
            // resident chose; one that arrives later (after Collapse all too)
            // starts closed. My Inventory is left as it is (#5606).
            // A search is the other case: typing makes the filter non-default, and
            // `LLOpenFilteredFolders` opens the parents of every match; clearing it
            // puts back the state saved when it started (`LLSaveFolderState`, run
            // by `LLPanelMainInventory::onFilterEdit`). So while a search text or an
            // Advanced search is set, the folders of the matches are open and no
            // arrival is recorded; when it is cleared the folders are put back.
            // Always show folders (#2853) still opens only the folders of the
            // matches, as LLOpenFilteredFolders does (TreeState::prepare). The
            // arrival is recorded either way, so turning that option off keeps the
            // choice instead of closing every folder once.
            let searching = !st.search.trim().is_empty() || st.filters.smart.as_ref().is_some_and(|q| !q.is_empty());
            if searching {
                let search = st.recent_search.get_or_insert_with(|| RecentSearch {
                    saved: st.result_tree.closed_folders(RECENT_TAB),
                    opened: HashSet::new(),
                });
                for id in st.view.result_folders().filter(|id| *id != root) {
                    if search.opened.insert(id) {
                        st.result_tree.expand_folder(id, RECENT_TAB);
                    }
                }
            } else {
                let searched = st.recent_search.take();
                let ended = searched.is_some();
                if let Some(search) = searched {
                    st.result_tree.restore_closed(search.saved, RECENT_TAB);
                }
                let open_matches = st.filters.always_folders && st.filters.smart.is_none();
                let fresh: Vec<Uuid> = st
                    .view
                    .result_folders()
                    .filter(|id| *id != root && st.recent_shown.insert(*id))
                    .collect();
                if !open_matches && !fresh.is_empty() {
                    st.result_tree.collapse_folders(fresh, RECENT_TAB);
                }
                if ended {
                    // LLOpenFoldersWithSelection: every row selected in the
                    // search stays in sight, and so selected
                    for id in &st.selection {
                        st.result_tree.reveal(inv, *id, RECENT_TAB);
                    }
                }
            }
        }
        prepare_result_tree(st, inv, root);
        return search_scroll(ui, p, icons, inv, st, prefs, facts, actions, list_h);
    }
    rows::scroll(ui, p, icons, inv, st, prefs, facts, actions, list_h, root, show_root)
}

/// The height the rows get in the list drawn this frame (`list_end`): last
/// frame's, inside its scroll bars, when it drew the same list (a horizontal
/// scroll bar takes its strip from `height`), else all of `height`.
fn list_room(st: &InventoryUi, height: f32) -> f32 {
    let key = st.last_list.map(|(_, key)| key);
    st.list_inner
        .filter(|(drawn, _)| Some(*drawn) == key)
        .map_or(height, |(_, inner)| inner.min(height))
}

/// The farthest offset a list of `rows` spaced by `pitch` allows in a place
/// `height` high. An offset given past it is not clamped by egui but sprung
/// back, and the speed of that spring carries on over the offsets given the
/// next frames (`pin_copied_folder`).
fn list_end(rows: std::ops::Range<usize>, pitch: f32, spacing: f32, height: f32) -> f32 {
    (rows.len() as f32 * pitch - spacing - height).max(0.0)
}

/// The offset that keeps the copied folder where it was on screen
/// (`CopiedPin`), `index` finding its row in the list drawn this frame
/// (rebuilt as `stamp`) and `(pitch, row)` the rows' spacing and height:
/// only when it moved in the same list since last frame, or the list grew
/// shorter and cuts it, its row then in sight, even in part, and nothing
/// revealed meanwhile. A row in sight in part comes fully in sight at its
/// new place, as LLFolderView::update keeps a pinned item on screen. A
/// folder still waiting is held the same way once its row was in sight
/// (its reveal done), as input delays its selection (`select_copied`), so
/// that items landing meanwhile do not push it out of sight before it is
/// selected; neither, once the user moved the list (`copied_free`). In every
/// case its row is recorded for the next frame (`CopiedRow`), searched
/// for only when the list was rebuilt.
fn pin_copied_folder(
    st: &mut InventoryUi,
    stamp: u64,
    index: impl Fn(&InventoryUi, Uuid) -> Option<usize>,
    (pitch, row): (f32, f32),
) -> Option<f32> {
    let id = match (&st.copied_pin, &st.pending_select) {
        (Some(pin), _) => pin.since.id,
        (None, Some(pending)) => pending.id,
        (None, None) => return None,
    };
    let key = st.last_list.map(|(_, key)| key)?;
    let previous = st.copied_row.take();
    let index = match previous {
        Some(row) if row.key == key && row.stamp == stamp => row.index,
        _ => index(st, id),
    };
    let height = st.list_viewport.map(|(_, height)| height);
    st.copied_row = Some(CopiedRow { key, stamp, index, height });
    let held = !st.copied_free && (st.copied_pin.is_some() || st.pending_select.is_some());
    let previous = previous.filter(|_| held)?;
    let (old, new) = (previous.index?, index?);
    // a list grown shorter in place (a horizontal scroll bar showing up,
    // which egui eases in over several frames, each by as little as it
    // likes) could leave the folder cut at its foot: placed again too
    let shorter = height.zip(previous.height).is_some_and(|(now, then)| now < then);
    if previous.key != key || (old == new && !shorter) || st.reveal.is_some() {
        return None;
    }
    // where the list really was: its offset runs past the end while egui
    // eases a scroll there
    let shown = st.list_shown?;
    let height = height?;
    let offset = shown.offset.clamp(0.0, shown.max);
    // in sight before the list grew shorter, even if in part
    let seen = previous.height.map_or(height, |then| then.max(height));
    let (top, bottom) = (old as f32 * pitch, old as f32 * pitch + row);
    if bottom <= offset || top >= offset + seen {
        return None;
    }
    let (top, bottom) = (new as f32 * pitch, new as f32 * pitch + row);
    if old == new && top >= offset && bottom <= offset + height {
        return None;
    }
    // (not `clamp`: a viewport lower than a row would make it panic)
    Some((offset + top - old as f32 * pitch).max(bottom - height).min(top).max(0.0))
}

/// Which list `list` draws: the tab, its result tree or plain tree, and the
/// folder it lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ListKey {
    tab: usize,
    filtered: bool,
    root: Uuid,
}

/// The list as last drawn: its offset, the farthest offset its content
/// allowed, and its place on screen with its scroll bars.
#[derive(Clone, Copy, Debug)]
struct ListShown {
    offset: f32,
    max: f32,
    rect: egui::Rect,
}

/// The offset `list` gives this frame (`restore`) is only the place an
/// inventory update holds (`hold_list_scroll`), not a tab's own place nor
/// Collapse's top, which end the hold. "Copy to inventory"'s folder moved by
/// its items outranks it (`pin_copied_folder`): the pin places the list and
/// the hold ends, or the held place, restored past the end of the list
/// again, would leave the moved folder out of sight, and the next frame's
/// pin, seeing it no longer move, would not bring it back.
fn held_place(restore: Option<f32>, hold: Option<ScrollHold>) -> bool {
    restore.is_some() && restore == hold.map(|hold| hold.offset)
}

/// The offset kept through an inventory update, until `until` at most.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ScrollHold {
    offset: f32,
    until: f64,
}

/// How long an update may keep the list shorter than its place before that
/// place is given up (a folder read again over the network).
const SCROLL_HOLD_SECONDS: f64 = 5.0;

fn record_list_shown<R>(ui: &egui::Ui, st: &mut InventoryUi, out: &egui::scroll_area::ScrollAreaOutput<R>) {
    clipboard::demo_viewport(ui.ctx(), st, out);
    let bar = ui.spacing().scroll.allocated_width();
    st.list_inner = st.last_list.map(|(_, key)| (key, out.inner_rect.height()));
    st.list_shown = Some(ListShown {
        offset: out.state.unclamped_offset().y,
        max: (out.content_size.y - out.inner_rect.height()).max(0.0),
        rect: egui::Rect::from_min_max(out.inner_rect.min, out.inner_rect.max + egui::vec2(bar, bar)),
    });
}

/// `rect` lies wholly out of `clip`, vertically (a clip rect cut down to a
/// tile's is empty, its top past its bottom, when the tile is out of sight).
fn out_of_sight(rect: egui::Rect, clip: egui::Rect) -> bool {
    rect.bottom() <= clip.top() || rect.top() >= clip.bottom() || clip.top() >= clip.bottom()
}

/// The wheel, a press or a drag over the list itself (its scroll bars
/// included), not over another window or elsewhere in the viewer.
fn user_on_list(ui: &egui::Ui, rect: egui::Rect) -> bool {
    let (wheel, hover, press) = ui.input(|i| {
        (
            i.smooth_scroll_delta != egui::Vec2::ZERO,
            i.pointer.hover_pos(),
            i.pointer.any_down().then(|| i.pointer.press_origin()).flatten(),
        )
    });
    let on_list = |pos: egui::Pos2| rect.contains(pos) && ui.ctx().layer_id_at(pos) == Some(ui.layer_id());
    (wheel && hover.is_some_and(on_list)) || press.is_some_and(on_list)
}

/// Each tab comes back to its own place: the tabs share one scroll area.
/// An inventory update keeps the list where it was while the update leaves
/// it shorter than that place (egui clamps the offset to the end of the
/// shorter list, and the list stays there once it is long again). The hold
/// ends as soon as the place is reached, the list is moved (keyboard, wheel,
/// scroll bar, a reveal), the view changes, or `SCROLL_HOLD_SECONDS` after
/// the update: a list shortened for good (Delete, Trash) is left alone.
fn hold_list_scroll(st: &mut InventoryUi, generation: u64, key: ListKey, user: bool, now: f64) {
    st.scroll_restore = None;
    let last = st.last_list.replace((generation, key));
    // another of the explorer's tabs: the list last drawn was not its own
    if let Some(place) = st.tab_place.take() {
        st.scroll_restore = Some(place);
        st.scroll_hold = None;
        return;
    }
    let shown = st.list_shown;
    if let Some((_, old)) = last
        && old.tab != key.tab
    {
        if let Some(shown) = shown {
            st.tab_scroll[old.tab.min(4)] = shown.offset;
        }
        st.scroll_restore = Some(st.tab_scroll[key.tab.min(4)]);
        st.scroll_hold = None;
        return;
    }
    let same_view = last.is_some_and(|(_, old)| old == key);
    let Some(shown) = shown.filter(|_| same_view && !user && st.reveal.is_none()) else {
        st.scroll_hold = None;
        return;
    };
    if let Some(hold) = st.scroll_hold {
        // still held up only by a list shorter than its place
        let clamped = shown.offset < hold.offset - 0.5 && shown.offset >= shown.max - 0.5;
        if clamped && now <= hold.until {
            st.scroll_restore = Some(hold.offset);
        } else {
            st.scroll_hold = None;
        }
    } else if last.is_some_and(|(old, _)| old != generation) {
        st.scroll_hold = Some(ScrollHold {
            offset: shown.offset,
            until: now + SCROLL_HOLD_SECONDS,
        });
    }
}

fn inventory_contents(
    ui: &mut egui::Ui,
    p: &Palette,
    icons: &Icons,
    inv: &mut Inventory,
    st: &mut InventoryUi,
    prefs: &mut InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
) {
    controls::toolbar(ui, p, st, prefs);
    controls::search(ui, p, inv, st, prefs, aurora_i18n::tr!("ui-inventory-filter-inventory"));
    ui.add_space(3.0);
    let mut tab_ids = vec![0];
    let mut labels = vec![(aurora_i18n::tr!("common-inventory"), true)];
    for (id, label, show) in [
        (2, aurora_i18n::tr!("common-recent"), prefs.show_recent),
        (3, aurora_i18n::tr!("common-worn"), prefs.show_worn),
        (4, aurora_i18n::tr!("common-favorites"), prefs.show_favorites),
        // LLSidepanelInventory::postBuild: the Received Items in the main window only
        (RECEIVED_TAB, aurora_i18n::tr!("ui-inventory-received-purchases"), st.is_main()),
    ] {
        if show {
            tab_ids.push(id);
            labels.push((label, true));
        }
    }
    let mut visible_tab = tab_ids.iter().position(|id| *id == st.tab).unwrap_or(0);
    let (_, rects) = super::widgets::tabs_at(ui, p, &mut visible_tab, &labels);
    // inventory held over a tab opens it (panel_main_inventory.xml's
    // open_tabs_on_drag_and_drop, LLTabContainer::handleDragAndDrop)
    for (index, rect) in rects.iter().enumerate() {
        if drag::navigation::tab_held_over(ui, *rect, egui::Id::unique(("legacy-inventory-drag-open", st.ui_id, index))) {
            visible_tab = index;
        }
    }
    set_tab(st, prefs, tab_ids[visible_tab]);
    let (root, filtered) = list_scope(inv, st, prefs, facts);
    ui.add_space(6.0);
    // a drag above the next owner row, toward the tabs, no longer scrolls
    // the list up (the human's choice, 2026-11-21)
    drag::navigation::search_top(ui.ctx(), st.ui_id, ui.cursor().top());
    next_owner_control(ui, p, st);
    let list_h = list_height(ui);
    let zone = tree::frame(ui, p, |ui| {
        list(ui, p, icons, inv, st, prefs, facts, actions, list_h, root, filtered, true);
    });
    let target = list_destination(st, root);
    task_drop::target(ui, p, &zone.response, inv, target, actions);
    drag::target(ui, p, &zone.response, inv, target, st, prefs, facts, actions);
    status(ui, p, inv, root, st, prefs, facts, actions, filtered);
    clipboard::shortcuts(ui, inv, target, st, prefs, facts, actions);
    drag::drop_menu(ui, p, inv, st, prefs, facts, actions);
}

/// This pass carries input that acts on the selection drawn last frame: a
/// key pressed or a text typed (Delete, F2, Enter, the arrows, letters), a
/// clipboard command, or a mouse button pressed, held or released (a click
/// lands on its release, after its press in an earlier frame). The copied
/// folder waits for a frame without it (`InventoryUi::select_copied`).
/// Read in the inventory window's own pass: a window outside the viewer
/// has its own viewport, whose input the viewer's pass does not hold.
fn selection_input(ctx: &egui::Context) -> bool {
    ctx.input(|i| {
        i.pointer.any_down()
            || i.events.iter().any(|event| {
                matches!(
                    event,
                    egui::Event::Key { pressed: true, .. }
                        | egui::Event::Text(_)
                        | egui::Event::Ime(_)
                        | egui::Event::Copy
                        | egui::Event::Cut
                        | egui::Event::Paste(_)
                        | egui::Event::PointerButton { .. }
                )
            })
    })
}

/// Full fetches requested by mutation dialogs must keep running even when
/// the window showing the whole inventory is closed, independently of
/// search scopes.
fn fetch_whole_inventory(inv: &mut Inventory, st: &mut InventoryUi) {
    if st.fetch_all && st.search.trim().is_empty() && !st.filters.active() && st.links_filter.is_none() && st.tab == 0 {
        let root = inv.root;
        load_tree(inv, root, st);
    }
}

/// `rules::request_tree` while a window loads its whole tree, walked again
/// only when it can find something new: a reply that changed the inventory,
/// a request slot freed, another root, or a second gone by (a failed read
/// asked again). It walked every folder each frame before, 17,000 on a large
/// account, for as long as one folder stayed unloaded.
fn load_tree(inv: &mut Inventory, root: Uuid, st: &mut InventoryUi) {
    if st.tree_walked.is_some_and(|(at, generation, queued, when)| {
        at == root && generation == inv.generation && queued == inv.queue.len() && when.elapsed() < std::time::Duration::from_secs(1)
    }) {
        return;
    }
    st.fetch_all = !rules::request_tree(inv, root);
    st.tree_walked = Some((root, inv.generation, inv.queue.len(), std::time::Instant::now()));
}

/// The additional window first opens on the left of the main one, so that
/// both lists sit side by side; then where the resident left it.
fn additional_window_pos(ctx: &egui::Context, screen: egui::Rect) -> egui::Pos2 {
    let id = egui::Id::unique("inventory");
    let main = egui::AreaState::load(ctx, id)
        .filter(|state| state.size.is_some())
        .map(|state| state.rect())
        // the main window not shown since the start, or since the session
        // forgot its size (ui/layout/layers.rs): where it was last placed
        .or_else(|| crate::ui::layout::placed_rect(ctx, id))
        .unwrap_or_else(|| egui::Rect::from_min_size(egui::pos2(screen.right() - DEFAULT_SIZE.x - 20.0, 56.0), DEFAULT_SIZE));
    let left = main.left() - DEFAULT_SIZE.x - 12.0;
    if left >= screen.left() + 8.0 {
        egui::pos2(left, main.top())
    } else {
        main.min + egui::vec2(32.0, 32.0)
    }
}

/// The title bar's width button of Aurora's window: "Widen the window" at
/// the narrow width, "Compact view" back to the tree once wider (#4465),
/// with the icons of the Places window's same two buttons.
fn title_width_action<'a>(
    floater: widgets::Floater<'a>,
    layout: aurora::Layout,
    widen: &'a mut bool,
    narrow: &'a mut bool,
) -> widgets::Floater<'a> {
    if layout == aurora::Layout::Compact {
        floater.size_action("arrow-autofit-width-filled", aurora_i18n::tr!("inventory-widen"), widen)
    } else {
        floater.size_action("arrows-minimize", aurora_i18n::tr!("common-compact-view"), narrow)
    }
}

// Let each pane lay out its own content without increasing the split window's
// minimum width. Its controls and scroll area belong to the allocated pane.
fn fixed_dual_pane(ui: &mut egui::Ui, size: Vec2, body: impl FnOnce(&mut egui::Ui)) {
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let mut pane = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    pane.set_clip_rect(pane.clip_rect().intersect(rect));
    body(&mut pane);
}

pub fn show(
    ctx: &egui::Context,
    p: &Palette,
    icons: &Icons,
    world: &mut World,
    st: &mut InventoryUi,
    dual: Option<&mut InventoryUi>,
    prefs: &mut InventoryPreferences,
    open: &mut bool,
    appearance_busy: bool,
    images: &std::collections::HashMap<Uuid, egui::TextureHandle>,
    hover_images: &std::collections::HashMap<Uuid, egui::TextureHandle>,
    pics: &std::collections::HashMap<Uuid, egui::TextureHandle>,
    script_settings: &super::scripts::settings::ScriptSettings,
    classic: bool,
) -> Vec<InvAction> {
    // the parts of the window's frame, named while profiling (`inv_*`)
    let timed = std::time::Instant::now();
    let mut actions = Vec::new();
    let mut dual_actions = Vec::new();
    st.dual_layout = dual.is_some();
    if std::mem::take(&mut st.dual_clicked) {
        actions.push(InvAction::DualPanel);
    }
    // The right pane costs nothing while the window is closed, unless one
    // of its own dialogs is still open.
    let mut dual = match dual {
        Some(pane) if !*open && !pane.has_dialog() => {
            pane.pending_delete = None;
            None
        }
        pane => pane,
    };
    // the texture picker's menu since the last pass: its clipboard and
    // actions, and its dialogs drawn below with the other windows'
    picker_menu::receive(ctx, &world.inventory, st, prefs, &mut actions);
    clipboard::prepare(st);
    if !*open {
        st.pending_delete = None;
    }
    st.focus_search = *open && (st.focus_search || !st.was_open);
    // What is worn, the attachment points and the names are read for the
    // windows and dialogs that show them, not every frame while closed.
    let shown = *open
        || dual.is_some()
        || st.dialog.is_some()
        || st.detach_delete.is_some()
        || st.move_to.is_some()
        || st.demo_menu.is_some()
        || st.windows.iter().any(|w| {
            !w.hosted()
                || w.state.dialog.is_some()
                || w.state.detach_delete.is_some()
                || w.state.move_to.is_some()
                || w.state.thumbnail.item.is_some()
                || w.state.bulk_permissions.active()
        });
    let mut facts = if shown {
        Facts::from_world(world, appearance_busy)
    } else {
        Facts::default()
    };
    facts.pane_texts = st.pane_texts.clone();
    fn property_names(st: &InventoryUi, world: &World, facts: &mut Facts) {
        if let Some(EditDialog::Properties(id)) = st.dialog
            && let Some(it) = world.inventory.items.get(&id)
        {
            // the real names, for the fields that show them
            for resident in [it.owner, it.creator].into_iter().filter(|id| !id.is_nil()) {
                facts.names.insert(
                    resident,
                    world
                        .social
                        .avatar_names
                        .complete_in(crate::world::names::NameScope::Roster, &resident)
                        .unwrap_or_else(|| aurora_i18n::tr!("common-loading-2").into()),
                );
            }
            hide_residents(world, it, &mut facts.hidden_names);
        }
        for window in &st.windows {
            property_names(&window.state, world, facts);
        }
    }
    property_names(st, world, &mut facts);
    if let Some(dual) = dual.as_deref() {
        property_names(dual, world, &mut facts);
    }
    // the give confirmation names its resident and shows their picture,
    // asked of the app (issue #1197)
    let mut wanted = Vec::new();
    for state in std::iter::once(&*st)
        .chain(st.windows.iter().map(|w| &*w.state))
        .chain(dual.as_deref())
    {
        if let Some(EditDialog::Share(_, residents)) = &state.dialog {
            for resident in residents {
                world.social.want_name(*resident);
                facts
                    .names
                    .insert(*resident, world.social.name_in(crate::world::names::NameScope::Roster, resident));
            }
            // Only the first resident's portrait is shown.
            if let Some(first) = residents.first() {
                wanted.push(*first);
                if let Some(t) = pics.get(first) {
                    facts.pictures.insert(*first, t.clone());
                }
            }
        }
    }
    st.wanted_pics.extend(wanted);
    // Aurora's details of the selection name its creator and owner.
    if !classic && *open {
        for state in std::iter::once(&*st).chain(dual.as_deref()) {
            let original = state
                .selected
                .and_then(|id| rules::original(&world.inventory, id))
                .and_then(|id| world.inventory.items.get(&id))
                .cloned();
            if let Some(it) = original {
                for resident in [it.owner, it.creator].into_iter().filter(|id| !id.is_nil()) {
                    world.social.want_name(resident);
                    facts
                        .names
                        .insert(resident, world.social.name_in(crate::world::names::NameScope::Roster, &resident));
                }
                hide_residents(world, &it, &mut facts.hidden_names);
            }
        }
    }
    // Advanced rules on Creator need the names too, whatever quick search is set to.
    let smart_creator = |f: &view::Filters| f.smart.as_ref().is_some_and(|q| q.uses(smart::Field::Creator));
    let quick_creator = matches!(prefs.search_field, view::SearchField::Creator | view::SearchField::All)
        && (!st.search.trim().is_empty()
            || st.windows.iter().any(|w| !w.state.search.trim().is_empty())
            || dual.as_deref().is_some_and(|state| !state.search.trim().is_empty()));
    if shown
        && (quick_creator
            || smart_creator(&st.filters)
            || st.windows.iter().any(|w| smart_creator(&w.state.filters))
            || dual.as_deref().is_some_and(|state| smart_creator(&state.filters)))
    {
        if st.creator_generation != Some(world.inventory.generation) {
            st.creators = world
                .inventory
                .items
                .values()
                .map(|it| it.creator)
                .filter(|id| !id.is_nil())
                .collect();
            st.creator_generation = Some(world.inventory.generation);
        }
        // the search reads the creators' names and shows none of them
        // (LLInventoryFilter has no `@shownames` test)
        for id in &st.creators {
            world.social.want_name(*id);
            facts
                .names
                .insert(*id, world.social.name_in(crate::world::names::NameScope::Roster, id));
        }
    }
    // Aurora's creator column, and the sorts by creator or worn: the names
    // as the column shows them, a stand-in where `@shownames` hides one
    // (resident_scopes), and the worn items.
    let sorts_by = |column| (0..=4).any(|tab| prefs.sort_for(tab).column == Some(column));
    let by_creator = prefs.explorer.group_by == groups::GroupBy::Creator;
    if shown && !classic && (prefs.explorer.columns.shown(view::ColumnId::Creator) || sorts_by(view::SortColumn::Creator) || by_creator) {
        st.creator_keys.update(&world.inventory.items);
        let version = st.creator_keys.version;
        let now = std::time::Instant::now();
        let complete = st.creator_names.values().all(Option::is_some);
        let privacy = world.social.avatar_names.privacy_key();
        let stale = st.creator_names_at.is_none_or(|(was_version, was_private, at)| {
            was_version != version
                || was_private != privacy
                || now.duration_since(at) >= if complete { CREATOR_NAMES_REFRESH } else { CREATOR_NAMES_PENDING }
        });
        if stale {
            let mut names = std::collections::HashMap::with_capacity(st.creator_keys.count.len());
            for (creator, owner) in st.creator_keys.keys() {
                let name = creator_label(world, creator, owner);
                if name.is_none() {
                    world.social.want_name(creator);
                }
                names.insert((creator, owner), name);
            }
            if *st.creator_names != names {
                st.creator_names = std::sync::Arc::new(names);
            }
            st.creator_names_at = Some((version, privacy, now));
        }
        facts.creator_names = st.creator_names.clone();
    }
    if sorts_by(view::SortColumn::Creator) || sorts_by(view::SortColumn::Worn) || by_creator {
        let worn: HashSet<Uuid> = facts.worn.iter().chain(&facts.active_gestures).copied().collect();
        // made again only when the names or the worn items change
        let same = st
            .sort_context
            .as_ref()
            .is_some_and(|(context, was_worn)| std::sync::Arc::ptr_eq(&context.creators, &facts.creator_names) && *was_worn == worn);
        if !same {
            st.sort_context = Some((view::SortContext::new(facts.creator_names.clone(), worn.clone()), worn));
        }
        let context = st.sort_context.as_ref().map(|(context, _)| context.clone()).unwrap_or_default();
        for state in std::iter::once(&mut *st).chain(dual.as_deref_mut()) {
            state.view.set_context(context.clone());
            for window in &mut state.windows {
                window.state.view.set_context(context.clone());
            }
        }
    }
    let timed = crate::frame_profile::step("inv_facts", timed);
    let inv = &mut world.inventory;
    // the split view: each pane knows the other's folder (`other_pane`)
    // (None while it lists Recent, Worn, Favorites or results: no folder
    // to copy into there)
    let shows_folder = |pane: &InventoryUi| pane.tab == 0 && !pane.result_view();
    st.other_pane = dual
        .as_deref()
        .filter(|dual| !classic && shows_folder(dual))
        .map(|dual| dual.browse);
    st.split = dual.is_some() && !classic;
    if let Some(dual) = dual.as_deref_mut() {
        dual.split = !classic;
        dual.other_pane = (!classic && shows_folder(st)).then_some(st.browse);
        if !classic {
            clipboard::split_tab(ctx, st, dual);
        }
        if !*open {
            dual.pending_delete = None;
        }
        debug_assert_eq!(dual.ui_id, DUAL_PANE, "the right pane comes from InventoryUi::dual_pane");
        dual.visible.clear();
        // Only the primary pane takes the automatic first-open focus. If both
        // search fields request it in the same frame, egui leaves keyboard
        // input in the right pane and makes the left appear unresponsive.
        dual.focus_search = *open && dual.focus_search;
        dual.clipboard.clone_from(&st.clipboard);
        dual.cut = st.cut;
        dual.clipboard_edited = false;
        dual.pending = st.pending;
        dual.progress.clone_from(&st.progress);
        dual.copy_jobs.clone_from(&st.copy_jobs);
        dual.notice.clone_from(&st.notice);
        dual.contents_notice.clone_from(&st.contents_notice);
        dual.thumbnail_notice.clone_from(&st.thumbnail_notice);
        dual.merchant = st.merchant;
        dual.marketplace_commands.clone_from(&st.marketplace_commands);
        dual.plays.clone_from(&st.plays);
        clipboard::prepare(dual);
        context_catalog::process_deferred(inv, dual, prefs, &facts, &mut dual_actions);
        bulk_permissions::show(ctx, p, inv, dual, world.agent_id, &mut dual_actions);
        fetch_whole_inventory(inv, dual);
    }
    context_catalog::process_deferred(inv, st, prefs, &facts, &mut actions);
    delete::finish_detach(inv, st, prefs, &facts, &mut actions);
    bulk_permissions::show(ctx, p, inv, st, world.agent_id, &mut actions);
    st.forget_visible();
    fetch_whole_inventory(inv, st);
    // Copied folders load their whole tree for the paste; once loaded, they
    // are not walked again every frame until the inventory changes.
    if st
        .clipboard_loaded
        .as_ref()
        .is_none_or(|(generation, ids)| *generation != inv.generation || *ids != st.clipboard)
    {
        let mut loaded = true;
        for id in &st.clipboard {
            if inv.folders.contains_key(id) {
                loaded &= rules::request_tree(inv, *id);
            }
        }
        st.clipboard_loaded = loaded.then(|| (inv.generation, st.clipboard.clone()));
    }
    // a drag that copies loads its folders' trees the same way (once per
    // inventory generation)
    let copied = drag::copied_folders(ctx, inv);
    if !copied.is_empty() {
        let key = egui::Id::unique("inventory_drag_copy_loaded");
        let done = ctx
            .data(|d| d.get_temp::<(u64, Vec<Uuid>)>(key))
            .is_some_and(|(generation, ids)| generation == inv.generation && ids == copied);
        if !done {
            // every tree asked for, not only up to the first unloaded one
            let mut loaded = true;
            for id in &copied {
                loaded &= rules::request_tree(inv, *id);
            }
            if loaded {
                ctx.data_mut(|d| d.insert_temp(key, (inv.generation, copied)));
            }
        }
    }
    let timed = crate::frame_profile::step("inv_prepare", timed);
    let screen = ctx.content_rect();
    let default_size = if dual.is_some() { DUAL_SIZE } else { DEFAULT_SIZE };
    let default_position = if dual.is_some() {
        egui::pos2(screen.center().x - default_size.x * 0.5, 56.0)
    } else {
        egui::pos2(screen.right() - DEFAULT_SIZE.x - 20.0, 56.0)
    };
    let mut floater = super::widgets::Floater::new("inventory", aurora_i18n::tr!("common-inventory"), default_position, default_size)
        .compact_header()
        .help(aurora_i18n::tr!("ui-inventory-right-click-item-actions-ctrl-shift-multi-select"));
    let (mut widen, mut narrow) = (false, false);
    if !classic {
        // The title bar follows the width the window had last frame.
        let layout = aurora::Layout::of_window(ctx, "inventory");
        floater = floater
            .title_note(aurora::item_count(inv, layout))
            .title_note_tooltip(count_tooltip(inv));
        if layout != aurora::Layout::Compact {
            let (dot, text) = aurora::sync_state(p, inv, st);
            floater = floater.title_state(dot, text);
        }
        let button_layout = if dual.is_some() {
            if widgets::floater_size(ctx, "inventory").is_some_and(|size| size.x <= DUAL_COMPACT_WIDTH) {
                aurora::Layout::Compact
            } else {
                aurora::Layout::Medium
            }
        } else {
            layout
        };
        floater = title_width_action(floater, button_layout, &mut widen, &mut narrow);
    }
    // Ctrl+W closes the focused pane's tab while it has others, the window
    // with its last (Explorer's; `close_key` gives the key to the frontmost
    // window before the lists read their keys)
    if !classic && !super::close_key::closes_every_window(ctx) {
        let right = dual
            .as_deref()
            .is_some_and(|dual| ctx.memory(|m| m.has_focus(clipboard::focus_id(dual))));
        let pane = match dual.as_deref_mut() {
            Some(dual) if right => dual,
            _ => &mut *st,
        };
        if pane.tabs.len() > 1 && super::close_key::take(ctx, egui::Id::unique("inventory")) {
            aurora::tabs::close_shown(pane, prefs);
        }
    }
    floater.show(ctx, p, open, |ui| {
        // in the window's own pass, which holds its input when it is
        // outside the viewer (`selection_input`)
        st.select_copied(selection_input(ui.ctx()));
        if let Some(dual) = dual.as_deref_mut() {
            let available = ui.available_size();
            let separator_width = 8.0;
            let usable_width = (available.x - separator_width).max(1.0);
            let minimum_ratio = (220.0 / usable_width).min(0.45);
            let ratio = st.dual_split.unwrap_or(0.5).clamp(minimum_ratio, 1.0 - minimum_ratio);
            let left_width = usable_width * ratio;
            let mut next_ratio = ratio;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                fixed_dual_pane(ui, Vec2::new(left_width, available.y), |ui| {
                    ui.push_id(("inventory_pane", st.ui_id), |ui| {
                        if classic {
                            st.aurora = None;
                            inventory_contents(ui, p, icons, inv, st, prefs, &facts, &mut actions);
                        } else {
                            aurora::contents(ui, p, icons, inv, st, prefs, &facts, images, &mut actions);
                        }
                    });
                });
                let (handle, response) = ui.allocate_exact_size(Vec2::new(separator_width, available.y), egui::Sense::drag());
                let response = response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
                if response.dragged() {
                    next_ratio =
                        (ratio + ui.input(|input| input.pointer.delta().x) / usable_width).clamp(minimum_ratio, 1.0 - minimum_ratio);
                }
                if ui.is_rect_visible(handle) {
                    ui.painter()
                        .vline(handle.center().x, handle.y_range(), super::widgets::divider_stroke(p));
                }
                let right_width = (usable_width - left_width).max(1.0);
                fixed_dual_pane(ui, Vec2::new(right_width, available.y), |ui| {
                    ui.push_id(("inventory_pane", dual.ui_id), |ui| {
                        if classic {
                            dual.aurora = None;
                            inventory_contents(ui, p, icons, inv, dual, prefs, &facts, &mut dual_actions);
                        } else {
                            aurora::contents(ui, p, icons, inv, dual, prefs, &facts, images, &mut dual_actions);
                        }
                    });
                });
            });
            st.dual_split = Some(next_ratio);
        } else if classic {
            st.aurora = None;
            inventory_contents(ui, p, icons, inv, st, prefs, &facts, &mut actions);
        } else {
            aurora::contents(ui, p, icons, inv, st, prefs, &facts, images, &mut actions);
        }
    });
    crate::frame_profile::step("inv_window", timed);
    if dual.is_some() && (widen || narrow) {
        let height = widgets::floater_size(ctx, "inventory").map_or(DUAL_SIZE.y, |size| size.y);
        let width = if narrow { DUAL_COMPACT_WIDTH } else { DUAL_SIZE.x };
        widgets::size_floater(ctx, "inventory", Vec2::new(width, height));
    } else if widen {
        aurora::widen(ctx, "inventory");
    } else if narrow {
        aurora::narrow(ctx, "inventory");
    }
    st.hover.show(p, inv, prefs, images, hover_images, &mut st.wanted_hover_images);
    st.was_open = *open && !super::widgets::floater_minimized(ctx, "inventory");
    controls::dialogs(ctx, p, st, prefs);
    folder_colors::show(ctx, p, inv, st, prefs);
    finish_hidden_rename(inv, st, &mut actions);
    dialogs::show(ctx, p, icons, inv, st, prefs, &facts, images, &mut actions);
    move_to::show(ctx, p, icons, inv, st, prefs, &facts, &mut actions);
    dialogs::preview(
        ctx,
        p,
        icons,
        inv,
        inv,
        st,
        images,
        prefs,
        script_settings,
        facts.god_level,
        &mut actions,
    );
    st.thumbnail.show(
        ctx,
        p,
        icons,
        world,
        prefs,
        st.ui_id,
        images,
        &mut st.wanted_images,
        st.pending.is_some(),
        &mut actions,
    );
    if let Some(residents) = st.share_picker.show(ctx, p, world)
        && !residents.is_empty()
    {
        st.dialog = Some(EditDialog::Share(std::mem::take(&mut st.share_items), residents));
    }
    if let Some(dual) = dual.as_deref_mut() {
        dual.hover
            .show(p, &world.inventory, prefs, images, hover_images, &mut dual.wanted_hover_images);
        dual.was_open = *open && !super::widgets::floater_minimized(ctx, "inventory");
        controls::dialogs(ctx, p, dual, prefs);
        folder_colors::show(ctx, p, &world.inventory, dual, prefs);
        finish_hidden_rename(&world.inventory, dual, &mut dual_actions);
        dialogs::show(ctx, p, icons, &world.inventory, dual, prefs, &facts, images, &mut dual_actions);
        move_to::show(ctx, p, icons, &mut world.inventory, dual, prefs, &facts, &mut dual_actions);
        dialogs::preview(
            ctx,
            p,
            icons,
            &world.inventory,
            &world.inventory,
            dual,
            images,
            prefs,
            script_settings,
            facts.god_level,
            &mut dual_actions,
        );
        dual.thumbnail.show(
            ctx,
            p,
            icons,
            world,
            prefs,
            dual.ui_id,
            images,
            &mut dual.wanted_images,
            st.pending.is_some(),
            &mut dual_actions,
        );
        if let Some(residents) = dual.share_picker.show(ctx, p, world)
            && !residents.is_empty()
        {
            dual.dialog = Some(EditDialog::Share(std::mem::take(&mut dual.share_items), residents));
        }
        st.wanted_images.extend(dual.wanted_images.drain());
        st.wanted_hover_images.extend(dual.wanted_hover_images.drain());
        st.preferences_dirty |= dual.preferences_dirty;
        dual.preferences_dirty = false;
        if dual.clipboard_edited {
            st.clipboard.clone_from(&dual.clipboard);
            st.cut = dual.cut;
        }
        st.consume_clipboard |= dual.consume_clipboard;
        dual.consume_clipboard = false;
        st.windows.append(&mut dual.windows);
        dual.menu_editor.finish_inventory_frame(ctx, &mut prefs.context_menus);
        remember_recent_filters(dual, prefs);
        context_notecards::show(ctx, p, &mut world.inventory, dual, prefs, &mut dual_actions);
        actions.extend(dual_actions.into_iter().map(|action| InvAction::Panel {
            editor: dual.ui_id,
            action: Box::new(action),
        }));
    }
    let mut windows = std::mem::take(&mut st.windows);
    bring_forward_shown(ctx, &mut windows);
    let mut spawned = Vec::new();
    // (window index, its actions of this frame): allocated only on a frame
    // where a window asked for something
    let mut window_actions = Vec::new();
    for (index, w) in windows.iter_mut().enumerate() {
        let first_action = actions.len();
        if !w.open {
            w.state.pending_delete = None;
        }
        if !w.root.is_nil() && !world.inventory.folders.contains_key(&w.root) {
            w.open = false;
            // what it was deleting went with its folder
            w.state.detach_delete = None;
            w.state.menu_editor.finish_inventory_frame(ctx, &mut prefs.context_menus);
            continue;
        }
        w.state.ui_id = w.id;
        if w.hosted() && w.state.fetch_all {
            fetch_whole_inventory(&mut world.inventory, &mut w.state);
        }
        w.state.focus_search = w.open && (w.state.focus_search || !w.state.was_open);
        // the waiting copied folder is selected in the window's own pass,
        // which holds its input when it is outside the viewer
        // (`selection_input`)
        let takes_visible = !w.hosted();
        if takes_visible {
            w.state.forget_visible();
        }
        w.state.clipboard.clone_from(&st.clipboard);
        w.state.cut = st.cut;
        clipboard::prepare(&mut w.state);
        w.state.pending = st.pending;
        w.state.progress.clone_from(&st.progress);
        w.state.copy_jobs.clone_from(&st.copy_jobs);
        w.state.notice.clone_from(&st.notice);
        w.state.contents_notice.clone_from(&st.contents_notice);
        w.state.thumbnail_notice.clone_from(&st.thumbnail_notice);
        w.state.merchant = st.merchant;
        w.state.marketplace_commands.clone_from(&st.marketplace_commands);
        w.state.plays.clone_from(&st.plays);
        let before = (w.state.clipboard.clone(), w.state.cut);
        let window_id = floater_id(w.id);
        let floater = if w.additional {
            fetch_whole_inventory(&mut world.inventory, &mut w.state);
            super::widgets::Floater::new(
                &window_id,
                aurora_i18n::tr!("common-inventory"),
                additional_window_pos(ctx, screen),
                DEFAULT_SIZE,
            )
        } else if w.state.torn_off {
            // a tab dragged out: an explorer where it was let go
            fetch_whole_inventory(&mut world.inventory, &mut w.state);
            let at = w.state.spawn_at.unwrap_or(screen.center() - TORN_SIZE * 0.5);
            super::widgets::Floater::new(&window_id, aurora_i18n::tr!("common-inventory"), at, TORN_SIZE)
        } else if w.state.single_folder.is_some() {
            // updateTitle: a single folder window is named after its folder.
            // The Aurora style opens on its explorer, the single folder mode.
            let size = single_window_size(classic, w.state.spawn_compact);
            super::widgets::Floater::new(
                &window_id,
                folder_name(&world.inventory, w.state.browse),
                screen.center() - size / 2.0,
                size,
            )
        } else {
            super::widgets::Floater::new(
                &window_id,
                aurora_i18n::tr!("ui-inventory-inventory", value0 = folder_name(&world.inventory, w.root).to_string()),
                screen.center() - egui::vec2(210.0, 220.0),
                Vec2::new(420.0, 440.0),
            )
        }
        .compact_header();
        if classic {
            w.state.aurora = None;
            floater.show(ctx, p, &mut w.open, |ui| {
                if takes_visible {
                    w.state.select_copied(selection_input(ui.ctx()));
                }
                if w.additional || w.state.torn_off {
                    inventory_contents(ui, p, icons, &mut world.inventory, &mut w.state, prefs, &facts, &mut actions);
                } else if w.state.single_folder.is_some() {
                    single_folder::contents(ui, p, icons, &mut world.inventory, &mut w.state, prefs, &facts, &mut actions);
                } else {
                    folder_window_contents(
                        ui,
                        p,
                        icons,
                        &mut world.inventory,
                        w.root,
                        &mut w.state,
                        prefs,
                        &facts,
                        &mut actions,
                    );
                }
            });
        } else {
            // Aurora's window, kept under its folder (the whole inventory
            // for the additional window).
            w.state.scope = w.root;
            let (mut widen, mut narrow) = (false, false);
            let layout = aurora::Layout::of_window(ctx, &window_id);
            let mut floater = floater;
            if w.additional || w.state.torn_off {
                floater = floater
                    .title_note(aurora::item_count(&world.inventory, layout))
                    .title_note_tooltip(count_tooltip(&world.inventory));
                if layout != aurora::Layout::Compact {
                    let (dot, text) = aurora::sync_state(p, &world.inventory, &w.state);
                    floater = floater.title_state(dot, text);
                }
            }
            // Ctrl+W closes the tab shown while there are others, the
            // window with its last (Explorer's)
            if w.state.tabs.len() > 1
                && !super::close_key::closes_every_window(ctx)
                && super::close_key::take(ctx, egui::Id::unique(window_id.as_str()))
            {
                aurora::tabs::close_shown(&mut w.state, prefs);
            }
            let floater = title_width_action(floater, layout, &mut widen, &mut narrow);
            floater.show(ctx, p, &mut w.open, |ui| {
                if takes_visible {
                    w.state.select_copied(selection_input(ui.ctx()));
                }
                aurora::contents(
                    ui,
                    p,
                    icons,
                    &mut world.inventory,
                    &mut w.state,
                    prefs,
                    &facts,
                    images,
                    &mut actions,
                )
            });
            if widen {
                aurora::widen(ctx, &window_id);
            }
            if narrow {
                aurora::narrow(ctx, &window_id);
            }
        }
        w.state
            .hover
            .show(p, &world.inventory, prefs, images, hover_images, &mut w.state.wanted_hover_images);
        w.state.was_open = w.open && !super::widgets::floater_minimized(ctx, &window_id);
        bulk_permissions::show(ctx, p, &mut world.inventory, &mut w.state, world.agent_id, &mut actions);
        if !w.hosted() {
            finish_hidden_rename(&world.inventory, &mut w.state, &mut actions);
        }
        controls::dialogs(ctx, p, &mut w.state, prefs);
        folder_colors::show(ctx, p, &world.inventory, &mut w.state, prefs);
        context_catalog::process_deferred(&mut world.inventory, &mut w.state, prefs, &facts, &mut actions);
        delete::finish_detach(&world.inventory, &mut w.state, prefs, &facts, &mut actions);
        dialogs::show(ctx, p, icons, &world.inventory, &mut w.state, prefs, &facts, images, &mut actions);
        move_to::show(ctx, p, icons, &mut world.inventory, &mut w.state, prefs, &facts, &mut actions);
        dialogs::preview(
            ctx,
            p,
            icons,
            &world.inventory,
            &world.inventory,
            &mut w.state,
            images,
            prefs,
            script_settings,
            facts.god_level,
            &mut actions,
        );
        w.state.thumbnail.show(
            ctx,
            p,
            icons,
            world,
            prefs,
            w.id,
            images,
            &mut w.state.wanted_images,
            st.pending.is_some(),
            &mut actions,
        );
        if let Some(residents) = w.state.share_picker.show(ctx, p, world)
            && !residents.is_empty()
        {
            w.state.dialog = Some(EditDialog::Share(std::mem::take(&mut w.state.share_items), residents));
        }
        st.wanted_images.extend(w.state.wanted_images.drain());
        st.wanted_hover_images.extend(w.state.wanted_hover_images.drain());
        if before != (w.state.clipboard.clone(), w.state.cut) {
            st.clipboard.clone_from(&w.state.clipboard);
            st.cut = w.state.cut;
        }
        st.consume_clipboard |= w.state.consume_clipboard;
        w.state.consume_clipboard = false;
        if !w.hosted() {
            w.state.menu_editor.finish_inventory_frame(ctx, &mut prefs.context_menus);
        }
        remember_recent_filters(&mut w.state, prefs);
        if actions.len() > first_action {
            window_actions.push((index, first_action..actions.len()));
        }
        spawned.append(&mut w.state.windows);
    }
    for (index, range) in window_actions {
        tag_window_edits(&windows[index], &mut actions, range);
    }
    // A tab let go this frame: along its strip, to another window, or out
    // to a window of its own (`aurora::tabs::settle`); a window whose last
    // tab left closes.
    if !classic {
        let mut panes: Vec<&mut InventoryUi> = std::iter::once(&mut *st)
            .chain(dual)
            .chain(windows.iter_mut().filter(|w| w.open).map(|w| &mut *w.state))
            .collect();
        aurora::tabs::settle(ctx, &mut panes, prefs, &mut spawned);
        close_emptied(ctx, &mut windows);
    }
    // Documents and confirmations outlive the inventory window which opened
    // them, just like the main inventory's auxiliary floaters.
    keep_windows(st, &mut windows);
    windows.append(&mut spawned);
    st.windows = windows;
    if let Some(id) = st.demo_menu {
        let mut menu_open = true;
        super::menu::popup_at(
            ctx,
            egui::Id::unique("inventory_demo_menu"),
            screen.center() - egui::vec2(200.0, 330.0),
            &mut menu_open,
            p,
            |ui| context::show(ui, p, &world.inventory, id, st, prefs, &facts, &mut actions),
        );
        if !menu_open {
            st.demo_menu = None;
        }
    }
    st.menu_editor.finish_inventory_frame(ctx, &mut prefs.context_menus);
    remember_recent_filters(st, prefs);
    context_notecards::show(ctx, p, &mut world.inventory, st, prefs, &mut actions);
    picker_menu::lend(ctx, st, prefs, appearance_busy);
    actions
}

/// The picture of something given to us: its own, or the one its folder
/// borrows from what it holds, as the gallery shows them.
pub fn given_picture(inv: &Inventory, id: Uuid) -> Option<Uuid> {
    thumbnail::shown(inv, id).or_else(|| thumbnail::folder_preview(inv, id, 1).first().copied())
}

#[cfg(test)]
mod delete_tests;
#[cfg(test)]
mod drag_tests;
#[cfg(test)]
mod outside_dialog_tests;
#[cfg(test)]
mod texture_tests;

#[cfg(test)]
fn headless_output(mut output: egui::FullOutput) -> egui::FullOutput {
    // These tests inspect shapes/events without a renderer to apply texture uploads.
    output.textures_delta.clear();
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_inventory_labels_keep_official_and_resident_names() {
        use aurora_net::inventory::InvFolder;

        let mut inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        let folders = [
            (2, "Clothing", 5, "Habits", "服装"),
            (3, "Body Parts", 13, "Parties du corps", "身体部位"),
            (4, "Settings", 56, "Paramètres", "自然環境の設定"),
            (5, "Favorites", 23, "Mes favoris", "お気に入り"),
            (6, "favorite", 23, "Mes favoris", "お気に入り"),
            (7, "Clothes", 5, "Clothes", "Clothes"),
            (8, "Clothing", -1, "Clothing", "Clothing"),
            (9, "Marketplace Listings", 53, "Marketplace Listings", "Marketplace Listings"),
            (10, "Weekend Outfit", 47, "Weekend Outfit", "Weekend Outfit"),
            (11, "My Outfits", 48, "Mes tenues", "アウトフィット"),
            (12, "Materials", 57, "Materials", "マテリアル"),
            (13, "Trash", 14, "Corbeille", "ごみ箱"),
            (14, "A listing's stock", 54, "A listing's stock", "A listing's stock"),
            (15, "Habits", -1, "Habits", "Habits"),
        ];
        inv.created_folders(
            folders
                .iter()
                .map(|&(id, name, type_default, _, _)| InvFolder {
                    id: Uuid::from_u128(id),
                    parent: inv.root,
                    name: name.to_owned(),
                    type_default,
                    ..Default::default()
                })
                .collect(),
        );

        for (id, stored, _, french, japanese) in folders {
            let id = Uuid::from_u128(id);
            // qaa has no catalogue, even after community translations catch up.
            for (language, expected) in [
                ("en", stored),
                ("en-GB", stored),
                ("en-AU", stored),
                ("qaa", stored),
                ("fr", french),
                ("ja", japanese),
            ] {
                assert_eq!(
                    folder_name_with(&inv, id, language, |key| aurora_i18n::text_in(language, key)),
                    expected,
                    "{language}: {stored}"
                );
            }
            assert_eq!(rules::name(&inv, id), stored);
            assert_eq!(path_component(&inv, id), stored);
            let choice = folder_choice(french.to_owned(), &path_component(&inv, id));
            if stored == "Clothing" && french == "Habits" {
                assert_eq!(choice, "Habits (Clothing)");
            } else if stored == "Habits" {
                assert_eq!(choice, "Habits");
            }
        }
    }

    #[test]
    fn library_and_calling_card_system_folders_have_scoped_labels() {
        use aurora_net::inventory::InvFolder;

        let id = Uuid::from_u128;
        let mut inv = Inventory {
            root: id(1),
            lib_root: id(2),
            ..Default::default()
        };
        let cases = [
            (3, 2, "Textures", 0, true, "Textures", "テクスチャ"),
            (4, 2, "Accessories", -1, true, "Accessoires", "アクセサリ"),
            (5, 2, "Initial Outfits", -1, true, "Tenues initiales", "最初のアウトフィット"),
            (6, 1, "Calling Cards", 2, false, "Cartes de visite", "コーリングカード"),
            (7, 6, "Friends", -1, false, "Amis", "フレンド"),
            (8, 7, "All", -1, false, "Tout", "全員"),
            (9, 6, "All", -1, false, "Tout", "全員"),
            (10, 1, "Friends", -1, false, "Friends", "Friends"),
            (11, 10, "All", -1, false, "All", "All"),
            (12, 1, "Accessories", -1, false, "Accessories", "Accessories"),
            (13, 1, "Calling Cards", -1, false, "Calling Cards", "Calling Cards"),
            (14, 13, "Friends", -1, false, "Friends", "Friends"),
            (
                15,
                2,
                "Uncompressed Images",
                -1,
                true,
                "Images non compressées",
                "圧縮されていない画像",
            ),
            (
                16,
                2,
                "Uncompressed Sounds",
                -1,
                true,
                "Sons non compressés",
                "圧縮されていないサウンド",
            ),
        ];
        for (folder, parent, stored, type_default, library, _, _) in cases {
            inv.add_folders(
                vec![InvFolder {
                    id: id(folder),
                    parent: id(parent),
                    name: stored.to_owned(),
                    type_default,
                    ..Default::default()
                }],
                library,
            );
        }
        for (folder, _, stored, _, _, french, japanese) in cases {
            // qaa has no catalogue, even after community translations catch up.
            for (language, expected) in [("en", stored), ("fr", french), ("ja", japanese), ("qaa", stored)] {
                assert_eq!(
                    folder_name_with(&inv, id(folder), language, |key| aurora_i18n::text_in(language, key)),
                    expected,
                    "{language}: {stored}"
                );
            }
            assert_eq!(rules::name(&inv, id(folder)), stored);
        }
    }

    #[test]
    fn an_upload_is_selected_on_recent_items_only_while_that_tab_is_shown() {
        let mut inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        let item = aurora_net::inventory::InvItem {
            id: Uuid::from_u128(2),
            parent: inv.root,
            asset_type: 0,
            ..Default::default()
        };
        inv.add_items(vec![item.clone()]);
        for (shown, tab, kept) in [
            (true, RECENT_TAB, RECENT_TAB),
            (false, RECENT_TAB, 0),
            (true, RECEIVED_TAB, 0),
            (true, 0, 0),
        ] {
            let mut st = InventoryUi::default();
            st.switch_filter_tab(tab);
            st.search = "other".into();
            st.show_uploaded(&inv, item.id, shown);
            assert_eq!(st.tab, kept, "shown={shown}, tab={tab}");
            assert_eq!(st.selected, Some(item.id));
            assert!(st.selection.contains(&item.id) && st.selection.len() == 1);
            assert_eq!(st.reveal, Some(item.id));
            // the main tab is cleared to show it; Recent Items keeps its own
            assert_eq!(st.search.is_empty(), kept == 0);
        }
    }

    #[test]
    fn a_copied_folder_is_selected_on_the_tab_in_use() {
        let mut inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        let folder = Uuid::from_u128(3);
        inv.created_folders(vec![aurora_net::inventory::InvFolder {
            id: folder,
            parent: inv.root,
            ..Default::default()
        }]);
        let other = Uuid::from_u128(9);
        let prefs = InventoryPreferences::default();
        for tab in [RECENT_TAB, 0] {
            let mut st = InventoryUi::default();
            st.switch_filter_tab(tab);
            controls::init_filters(&mut st, &prefs);
            st.search = "hat".into();
            st.filters.types = 1 << 6;
            let filters = st.filters.clone();
            st.selected = Some(other);
            st.selection.insert(other);
            st.show_copied_folder(&inv, &prefs, folder);
            // LLFloaterOpenObject::callbackMoveInventory: no tab change, no
            // search or filter cleared
            assert_eq!(st.tab, tab);
            assert_eq!(st.search, "hat");
            assert_eq!(st.filters, filters);
            assert_eq!(st.reveal, Some(folder));
            assert!(st.reveal_path.contains(&inv.root));
            // selected once its row is drawn, not before
            assert_eq!(st.selection, HashSet::from([other]));
            st.take_visible();
            assert_eq!(st.selected, Some(other));
            st.visible.push(folder);
            st.take_visible();
            assert_eq!(st.selected, Some(folder));
            assert_eq!(st.selection, HashSet::from([folder]));
        }
        // the user's own choice meanwhile wins
        let mut st = InventoryUi::default();
        st.show_copied_folder(&inv, &prefs, folder);
        st.selected = Some(other);
        st.selection = HashSet::from([other]);
        st.visible.push(folder);
        st.take_visible();
        assert_eq!(st.selection, HashSet::from([other]));
        assert_eq!(st.reveal, None, "and the folder is not scrolled to");
        st.visible.push(folder);
        st.take_visible();
        assert_eq!(st.selected, Some(other), "the waiting selection was dropped");
        // going elsewhere in the sidebar (aurora::sidebar::browse) before the
        // folder shows: the explorer is not taken back to it
        let elsewhere = Uuid::from_u128(5);
        let mut st = InventoryUi::default();
        set_tab(&mut st, &prefs, RECENT_TAB);
        st.show_copied_folder(&inv, &prefs, folder);
        st.take_visible();
        assert_eq!(st.reveal, Some(folder), "still waiting on Recent Items");
        set_tab(&mut st, &prefs, 0);
        st.search.clear();
        st.browse = elsewhere;
        st.take_visible();
        assert!(st.pending_select.is_none());
        assert_eq!(st.reveal, None);
        assert!(st.reveal_path.is_empty());
        assert_eq!(st.browse, elsewhere);
    }

    /// A copied folder waiting: changes of the view the user makes cancel it,
    /// and the filters the tab loads on its first draw do not.
    #[test]
    fn a_copied_folder_waits_through_the_view_it_started_in_only() {
        let mut inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        let folder = Uuid::from_u128(3);
        inv.created_folders(vec![aurora_net::inventory::InvFolder {
            id: folder,
            parent: inv.root,
            ..Default::default()
        }]);
        let other = Uuid::from_u128(9);
        // the explorer's folder filter changed, emptied or closed while it
        // waits hidden by it
        for change in [Some("copy"), Some(""), None] {
            let prefs = InventoryPreferences::default();
            let mut st = InventoryUi {
                folder_filter: Some("needle".into()),
                selected: Some(other),
                selection: HashSet::from([other]),
                ..Default::default()
            };
            st.show_copied_folder(&inv, &prefs, folder);
            st.take_visible();
            st.folder_filter = change.map(str::to_owned);
            st.visible.push(folder);
            st.take_visible();
            assert_eq!(st.selected, Some(other), "{change:?}: the user's change of the filter cancels it");
            assert!(st.pending_select.is_none(), "{change:?}");
            assert_eq!(st.reveal, None, "{change:?}");
        }
        // its bar opened empty does not change what is listed
        let prefs = InventoryPreferences::default();
        let mut st = InventoryUi::default();
        st.show_copied_folder(&inv, &prefs, folder);
        st.folder_filter = Some(String::new());
        st.visible.push(folder);
        st.take_visible();
        assert_eq!(st.selected, Some(folder));
        // the saved filters of a tab not drawn since login, loaded by its
        // first draw (`controls::init_filters`) after the folder started
        // waiting: the view it waits in, not a change of it
        let mut prefs = InventoryPreferences::default();
        prefs.filters_for_mut(RECENT_TAB).hours = 48;
        let mut st = InventoryUi::default();
        st.switch_filter_tab(RECENT_TAB);
        assert!(!st.filters_initialized);
        st.show_copied_folder(&inv, &prefs, folder);
        controls::init_filters(&mut st, &prefs);
        assert_eq!(st.filters.hours, 48);
        st.take_visible();
        st.visible.push(folder);
        st.take_visible();
        assert_eq!(st.selected, Some(folder), "selected under the saved filters");
    }

    /// A click on a row while the copied folder waits, even on the row
    /// already selected, keeps the user's selection: the folder does not
    /// take its place once drawn.
    #[test]
    fn a_click_on_the_selected_row_cancels_the_waiting_copied_folder() {
        let inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        let (folder, row) = (Uuid::from_u128(3), Uuid::from_u128(9));
        let prefs = InventoryPreferences::default();
        let ctx = egui::Context::default();
        for secondary in [false, true] {
            let mut st = InventoryUi {
                selected: Some(row),
                selection: HashSet::from([row]),
                ..Default::default()
            };
            st.show_copied_folder(&inv, &prefs, folder);
            headless_output(ctx.run_ui(egui::RawInput::default(), |ui| st.select(ui, row, secondary)));
            assert_eq!(st.selection, HashSet::from([row]), "nothing changed but the click");
            assert!(st.pending_select.is_none(), "secondary {secondary}");
            assert_eq!(st.reveal, None, "secondary {secondary}");
            st.visible.push(folder);
            st.take_visible();
            assert_eq!(st.selected, Some(row), "secondary {secondary}");
            assert_eq!(st.selection, HashSet::from([row]), "secondary {secondary}");
        }
    }

    /// Review of PR #5711: "Search in" changes what a search lists, but lives
    /// in the preferences the snapshot does not see. Picking another field
    /// cancels the waiting copied folder, and in the frame the folder is
    /// selected in it gives the user's selection back, like a change of the
    /// search itself.
    #[test]
    fn a_change_of_search_in_cancels_the_waiting_copied_folder() {
        let mut inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        let (folder, other) = (Uuid::from_u128(3), Uuid::from_u128(9));
        inv.created_folders(vec![aurora_net::inventory::InvFolder {
            id: folder,
            parent: inv.root,
            ..Default::default()
        }]);
        let prefs = InventoryPreferences::default();
        let user = || InventoryUi {
            search: "hat".into(),
            selected: Some(other),
            selection: HashSet::from([other]),
            ..Default::default()
        };
        // while it waits
        let mut st = user();
        st.show_copied_folder(&inv, &prefs, folder);
        st.take_visible();
        st.view_changed();
        st.visible.push(folder);
        st.take_visible();
        assert_eq!(st.selected, Some(other), "the folder is not selected over the user's row");
        assert!(st.pending_select.is_none());
        assert_eq!(st.reveal, None);
        // in the frame it is selected, before the list
        let mut st = user();
        st.show_copied_folder(&inv, &prefs, folder);
        st.visible.push(folder);
        st.take_visible();
        assert_eq!(st.selected, Some(folder));
        st.view_changed();
        st.drop_stale_pending();
        assert!(st.copied_pin.is_none());
        assert_eq!(st.selected, Some(other), "the user's selection is back");
        assert_eq!(st.selection, HashSet::from([other]));
        // changed in another inventory window: the shared field, read before
        // this window's list
        let mut st = user();
        st.show_copied_folder(&inv, &prefs, folder);
        let elsewhere = InventoryPreferences {
            search_field: view::SearchField::Description,
            ..Default::default()
        };
        st.sees_shared_view(&elsewhere);
        st.drop_stale_pending();
        assert!(st.pending_select.is_none(), "another window's change cancels it");
        assert_eq!(st.reveal, None);
        // nothing changed: it still waits and is selected
        let mut st = user();
        st.show_copied_folder(&inv, &prefs, folder);
        st.take_visible();
        st.visible.push(folder);
        st.take_visible();
        assert_eq!(st.selected, Some(folder));
    }

    /// Review of PR #5711: Ctrl+A (and the menu's Select all) is the user's
    /// choice even when every row is already selected and nothing changes:
    /// the waiting copied folder does not take its place.
    #[test]
    fn select_all_on_a_full_selection_cancels_the_waiting_copied_folder() {
        let inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        let (folder, row) = (Uuid::from_u128(3), Uuid::from_u128(9));
        let prefs = InventoryPreferences::default();
        let mut st = InventoryUi {
            selected: Some(row),
            selection: HashSet::from([row]),
            ..Default::default()
        };
        st.plain.order = vec![row];
        st.show_copied_folder(&inv, &prefs, folder);
        select_keys::select_all(&mut st);
        assert_eq!(st.selection, HashSet::from([row]), "the same selection");
        assert!(st.pending_select.is_none());
        assert_eq!(st.reveal, None);
        st.visible.push(folder);
        st.take_visible();
        assert_eq!(st.selected, Some(row));
        assert_eq!(st.selection, HashSet::from([row]));
    }

    /// The waiting selection is made at the start of a frame, from the rows
    /// drawn the frame before: a search typed in that same frame, which
    /// hides the folder, gives the user's selection back, as it would have
    /// cancelled the waiting one. A frame later, the folder's selection is
    /// the user's like any other.
    #[test]
    fn a_search_typed_as_the_copied_folder_is_selected_gives_the_selection_back() {
        let inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        let (folder, other) = (Uuid::from_u128(3), Uuid::from_u128(9));
        let prefs = InventoryPreferences::default();
        for later in [false, true] {
            let mut st = InventoryUi {
                selected: Some(other),
                selection: HashSet::from([other]),
                ..Default::default()
            };
            st.show_copied_folder(&inv, &prefs, folder);
            st.visible.push(folder);
            // frame N+1: selected from frame N's rows
            st.take_visible();
            assert_eq!(st.selected, Some(folder));
            if later {
                // frame N+2: the list drew it selected
                st.take_visible();
            }
            // then a search, before the list
            st.search = "needle".into();
            st.drop_stale_pending();
            assert!(st.copied_pin.is_none(), "later {later}: the pin ends");
            if later {
                assert_eq!(st.selected, Some(folder), "the folder stays selected");
            } else {
                assert_eq!(st.selected, Some(other), "the user's selection is back");
                assert_eq!(st.selection, HashSet::from([other]));
            }
        }
        // the search that showed it emptied in that frame: the selection
        // back and revealed, as the same search emptied without the copy
        // reveals it; nothing scrolls to the folder or goes into its parent
        let mut folder_inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        let sub = Uuid::from_u128(12);
        folder_inv.created_folders(vec![
            aurora_net::inventory::InvFolder {
                id: folder,
                parent: folder_inv.root,
                ..Default::default()
            },
            aurora_net::inventory::InvFolder {
                id: sub,
                parent: folder_inv.root,
                ..Default::default()
            },
        ]);
        folder_inv.add_items(vec![aurora_net::inventory::InvItem {
            id: other,
            parent: sub,
            ..Default::default()
        }]);
        let cleared = |selected: Option<Uuid>| {
            let mut st = InventoryUi {
                search: "co".into(),
                selected,
                selection: selected.into_iter().collect(),
                plain_scroll: 640.0,
                ..Default::default()
            };
            st.show_copied_folder(&folder_inv, &prefs, folder);
            st.reveal = None;
            st.reveal_path.clear();
            st.visible.push(folder);
            st.take_visible();
            assert_eq!(st.selected, Some(folder));
            st.search.clear();
            controls::after_search(&folder_inv, &mut st, true);
            // the list's own check before it draws changes nothing more
            st.drop_stale_pending();
            st
        };
        let st = cleared(Some(other));
        assert_eq!(st.selected, Some(other));
        assert_eq!(st.selection, HashSet::from([other]));
        assert_eq!(st.reveal, Some(other), "the selection given back is revealed");
        assert!(st.reveal_path.contains(&sub) && !st.reveal_path.contains(&folder));
        // the row last chosen left the results of a longer search: the
        // others selected are still revealed
        let mut st = InventoryUi {
            selection: HashSet::from([other]),
            ..Default::default()
        };
        controls::after_search(&folder_inv, &mut st, true);
        assert_eq!((st.selected, st.reveal), (None, Some(other)));
        assert!(st.reveal_path.contains(&sub));
        // with nothing selected before: the plain list's place from before
        // the search, and no reveal
        let st = cleared(None);
        assert_eq!(st.selected, None);
        assert!(st.selection.is_empty());
        assert_eq!(st.reveal, None);
        assert!(st.reveal_path.is_empty());
        assert_eq!(st.plain_scroll_restore, Some(640.0));
        // a click in that frame is the user's choice, and stays
        let mut st = InventoryUi {
            selected: Some(other),
            selection: HashSet::from([other]),
            ..Default::default()
        };
        st.show_copied_folder(&inv, &prefs, folder);
        st.visible.push(folder);
        st.take_visible();
        let ctx = egui::Context::default();
        let third = Uuid::from_u128(11);
        headless_output(ctx.run_ui(egui::RawInput::default(), |ui| st.select(ui, third, false)));
        st.search = "needle".into();
        st.drop_stale_pending();
        st.take_visible();
        assert_eq!(st.selection, HashSet::from([third]));
    }

    /// A pinned copied folder that keeps its row while the list grows
    /// shorter in place (a horizontal scroll bar showing up under it) is
    /// placed again, fully in sight; one already fully in sight is left
    /// where it is.
    #[test]
    fn a_pinned_copied_folder_is_placed_again_when_the_list_grows_shorter() {
        let folder = Uuid::from_u128(3);
        let key = ListKey {
            tab: 0,
            filtered: false,
            root: Uuid::from_u128(1),
        };
        let (pitch, row) = (22.0, 20.0);
        // row 20, at 440..460: at the very foot of a list 360 high from 100
        let pinned = |height: f32| {
            let mut st = InventoryUi {
                selected: Some(folder),
                selection: HashSet::from([folder]),
                ..Default::default()
            };
            st.copied_pin = Some(CopiedPin {
                since: PendingSelect::of(&st, folder),
                before: None,
            });
            st.last_list = Some((1, key));
            st.copied_row = Some(CopiedRow {
                key,
                stamp: 7,
                index: Some(20),
                height: Some(360.0),
            });
            st.list_shown = Some(ListShown {
                offset: 100.0,
                max: 2_000.0,
                rect: egui::Rect::NOTHING,
            });
            st.list_viewport = Some((100.0, height));
            pin_copied_folder(&mut st, 7, |_, _| Some(20), (pitch, row))
        };
        let offset = pinned(346.0).expect("placed again");
        assert!((offset - (460.0 - 346.0)).abs() < 0.01, "its foot at the list's: {offset}");
        assert_eq!(pinned(360.0), None, "same height: left alone");
        assert_eq!(pinned(380.0), None, "taller: left alone");
        // the bar eased in by a fraction of a point a frame, the folder
        // followed each frame and fully in sight at the end
        let mut st = InventoryUi {
            selected: Some(folder),
            selection: HashSet::from([folder]),
            ..Default::default()
        };
        st.copied_pin = Some(CopiedPin {
            since: PendingSelect::of(&st, folder),
            before: None,
        });
        st.last_list = Some((1, key));
        st.list_shown = Some(ListShown {
            offset: 100.0,
            max: 2_000.0,
            rect: egui::Rect::NOTHING,
        });
        let mut height = 360.0;
        st.list_viewport = Some((100.0, height));
        assert_eq!(pin_copied_folder(&mut st, 7, |_, _| Some(20), (pitch, row)), None);
        for _ in 0..40 {
            height -= 0.3;
            st.list_viewport = Some((100.0, height));
            if let Some(offset) = pin_copied_folder(&mut st, 7, |_, _| Some(20), (pitch, row))
                && let Some(shown) = &mut st.list_shown
            {
                shown.offset = offset;
            }
        }
        let offset = st.list_shown.expect("the list").offset;
        assert!(460.0 <= offset + height + 0.01, "fully in sight: {offset} + {height}");
    }

    /// Review of PR #5711: a copied folder still waiting, its row drawn,
    /// while input delays its selection (`select_copied`), is held in sight
    /// as items land above it, like a selected one; not once the user moved
    /// the list, and not before its reveal is done.
    #[test]
    fn a_waiting_copied_folder_drawn_keeps_its_place_until_the_user_scrolls() {
        let inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        let folder = Uuid::from_u128(3);
        let key = ListKey {
            tab: 0,
            filtered: false,
            root: Uuid::from_u128(1),
        };
        let (pitch, row) = (22.0, 20.0);
        // drawn at row 5 (110..130) of a list 360 high at the top, pushed
        // to row 30 (660..680) by the items landing above it
        let held = |free: bool, revealing: bool| {
            let mut st = InventoryUi::default();
            st.show_copied_folder(&inv, &InventoryPreferences::default(), folder);
            if !revealing {
                // its row drawn: the reveal is done
                st.reveal = None;
            }
            st.copied_free = free;
            st.last_list = Some((1, key));
            st.copied_row = Some(CopiedRow {
                key,
                stamp: 6,
                index: Some(5),
                height: Some(360.0),
            });
            st.list_shown = Some(ListShown {
                offset: 0.0,
                max: 2_000.0,
                rect: egui::Rect::NOTHING,
            });
            st.list_viewport = Some((0.0, 360.0));
            let offset = pin_copied_folder(&mut st, 7, |_, _| Some(30), (pitch, row));
            assert!(st.pending_select.is_some(), "still waiting");
            offset
        };
        let offset = held(false, false).expect("held in sight");
        assert!((offset - (660.0 - 110.0)).abs() < 0.01, "at its place on screen: {offset}");
        assert_eq!(held(true, false), None, "the user's scroll wins");
        assert_eq!(held(false, true), None, "its reveal brings it in sight first");
        // the user moved the list while it waited: once it is selected, its
        // place is not held again
        let mut st = InventoryUi::default();
        st.show_copied_folder(&inv, &InventoryPreferences::default(), folder);
        st.reveal = None;
        st.copied_free = true;
        st.visible.push(folder);
        st.take_visible();
        assert_eq!(st.selected, Some(folder), "selected all the same");
        assert!(st.copied_pin.is_some());
        st.last_list = Some((1, key));
        st.copied_row = Some(CopiedRow {
            key,
            stamp: 6,
            index: Some(5),
            height: Some(360.0),
        });
        st.list_shown = Some(ListShown {
            offset: 0.0,
            max: 2_000.0,
            rect: egui::Rect::NOTHING,
        });
        st.list_viewport = Some((0.0, 360.0));
        assert_eq!(
            pin_copied_folder(&mut st, 7, |_, _| Some(30), (pitch, row)),
            None,
            "the user's scroll still wins"
        );
    }

    /// Review of PR #5711: a new sort (the Aurora menu's Newest first / By
    /// name, the Legacy controls, a column header, here or in another
    /// window: the preferences are shared) is the user's change of the view:
    /// it cancels the waiting copied folder and ends its pin. An update
    /// under the same sort keeps them.
    #[test]
    fn a_new_sort_cancels_the_copied_folder_and_its_pin() {
        let inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        let (folder, other) = (Uuid::from_u128(3), Uuid::from_u128(9));
        let prefs = InventoryPreferences::default();
        let mut by_name = prefs.clone();
        by_name.sort_for_mut(RECENT_TAB).set_by_date(false);
        assert_ne!(by_name.sort_for(RECENT_TAB), prefs.sort_for(RECENT_TAB));
        let user = || {
            let mut st = InventoryUi {
                selected: Some(other),
                selection: HashSet::from([other]),
                ..Default::default()
            };
            set_tab(&mut st, &prefs, RECENT_TAB);
            st
        };
        // while it waits
        let mut st = user();
        st.show_copied_folder(&inv, &prefs, folder);
        st.sees_shared_view(&prefs);
        st.drop_stale_pending();
        assert!(st.pending_select.is_some(), "the same sort: it still waits");
        st.sees_shared_view(&by_name);
        st.drop_stale_pending();
        assert!(st.pending_select.is_none(), "a new sort cancels it");
        assert_eq!(st.reveal, None);
        st.visible.push(folder);
        st.take_visible();
        assert_eq!(st.selected, Some(other));
        // once selected: the pin ends, the folder stays selected
        let mut st = user();
        st.show_copied_folder(&inv, &prefs, folder);
        st.visible.push(folder);
        st.take_visible();
        st.forget_visible();
        assert!(st.copied_pin.is_some());
        st.sees_shared_view(&prefs);
        st.drop_stale_pending();
        assert!(st.copied_pin.is_some(), "the same sort keeps the pin");
        st.sees_shared_view(&by_name);
        st.drop_stale_pending();
        assert!(st.copied_pin.is_none(), "a new sort ends it");
        assert_eq!(st.selected, Some(folder));
    }

    /// getActiveInventoryPanel: the inventory window in front gets the
    /// copied folder, the main one when no other is shown above it.
    #[test]
    fn a_copied_folder_goes_to_the_inventory_window_in_front() {
        let inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        let folder = Uuid::from_u128(3);
        let window = Uuid::from_u128(40);
        let mut st = InventoryUi::default();
        st.windows.push(InventoryWindow {
            id: window,
            root: Uuid::nil(),
            additional: true,
            state: Box::default(),
            open: true,
        });
        let ctx = egui::Context::default();
        let draw = |main: bool, additional: bool| {
            headless_output(ctx.run_ui(egui::RawInput::default(), |ui| {
                if main {
                    egui::Area::new(egui::Id::unique("inventory")).show(ui.ctx(), |ui| ui.label("main"));
                }
                if additional {
                    egui::Area::new(egui::Id::unique(floater_id(window).as_str())).show(ui.ctx(), |ui| ui.label("additional"));
                }
            }));
        };
        // none shown: the main window, to be opened
        draw(false, false);
        let prefs = InventoryPreferences::default();
        assert!(st.show_copied_folder_in_front(&ctx, &inv, &prefs, folder, false));
        assert!(st.pending_select.as_ref().is_some_and(|pending| pending.id == folder));
        // the additional window alone, on Recent Items, with the main one closed
        let mut st2 = InventoryUi {
            windows: std::mem::take(&mut st.windows),
            ..Default::default()
        };
        st2.windows[0].state.switch_filter_tab(RECENT_TAB);
        draw(false, true);
        draw(false, true);
        assert!(!st2.show_copied_folder_in_front(&ctx, &inv, &prefs, folder, false));
        assert!(st2.pending_select.is_none(), "the main window is left alone");
        let shown = &st2.windows[0].state;
        assert_eq!(shown.tab, RECENT_TAB);
        assert!(shown.pending_select.as_ref().is_some_and(|pending| pending.id == folder));
        // both shown: the one in front
        draw(true, true);
        draw(true, true);
        ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, egui::Id::unique("inventory")));
        draw(true, true);
        let mut st3 = InventoryUi {
            windows: std::mem::take(&mut st2.windows),
            ..Default::default()
        };
        *st3.windows[0].state = InventoryUi::default();
        assert!(st3.show_copied_folder_in_front(&ctx, &inv, &prefs, folder, true));
        assert!(st3.windows[0].state.pending_select.is_none());
        // Review of PR #5711: the main window just closed, still drawn in
        // front last frame, leaves it to the additional one
        assert_eq!(st3.front_inventory(&ctx, false), Some(0));
        // a closed window does not count
        st3.windows[0].open = false;
        assert!(st3.front_inventory(&ctx, true).is_none());
        assert!(st3.front_inventory(&ctx, false).is_none(), "none open: the main window, opened");
    }

    /// #5646: the folder is empty when "Copy to inventory" selects it, so
    /// Recent Items does not list it yet; it shows, selected, once its
    /// items arrive. Under a search that leaves it out, or once the user
    /// changed the selection meanwhile (Ctrl+A, a Ctrl- or Shift-click), it
    /// never replaces the selection, which Delete would act on.
    #[test]
    fn a_copied_folder_is_selected_on_recent_once_its_items_arrive_and_shown() {
        for case in ["", "hat", "select-all", "ctrl-click", "shift-click"] {
            let search = if case == "hat" { "hat" } else { "" };
            let ctx = egui::Context::default();
            let mut inv = view_inventory(false);
            let root = inv.root;
            let folder = Uuid::from_u128(7_000_001);
            inv.created_folders(vec![aurora_net::inventory::InvFolder {
                id: folder,
                parent: root,
                name: "Copied object".into(),
                ..Default::default()
            }]);
            let agent = Uuid::from_u128(2);
            let facts = Facts {
                agent,
                ..Default::default()
            };
            let mut prefs = InventoryPreferences::default();
            let mut st = InventoryUi::default();
            set_tab(&mut st, &prefs, RECENT_TAB);
            st.search = search.into();
            // a row of the list, which every case's search keeps
            let before = Uuid::from_u128(7_000_009);
            inv.add_items(vec![aurora_net::inventory::InvItem {
                id: before,
                parent: root,
                name: "Red hat".into(),
                asset_type: 7,
                inv_type: 7,
                owner: agent,
                created_at: view::now(),
                ..Default::default()
            }]);
            st.selected = Some(before);
            st.selection = HashSet::from([before]);
            let palette = crate::theme::Theme::default().palette();
            let icons = Icons::default();
            // the window's frame: last frame's rows, then the list
            let mut frame = |inv: &mut Inventory, st: &mut InventoryUi| {
                st.take_visible();
                let (search, filters) = (st.search.clone(), st.filters.clone());
                st.view
                    .search(inv, root, &search, &prefs, &filters, RECENT_TAB, None, &facts, agent, view::now());
                headless_output(ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 400.0))),
                        ..Default::default()
                    },
                    |ui| {
                        list(
                            ui,
                            &palette,
                            &icons,
                            inv,
                            st,
                            &mut prefs,
                            &facts,
                            &mut vec![],
                            360.0,
                            root,
                            true,
                            true,
                        );
                    },
                ));
            };
            st.show_copied_folder(&inv, &InventoryPreferences::default(), folder);
            frame(&mut inv, &mut st);
            frame(&mut inv, &mut st);
            assert_eq!(st.tab, RECENT_TAB);
            assert!(!st.visible.contains(&folder), "an empty folder is not recent");
            assert_eq!(st.selection, HashSet::from([before]), "nothing hidden is selected");
            // the user's own selection while the folder waits
            let modifiers = match case {
                "ctrl-click" => Some(egui::Modifiers::COMMAND),
                "shift-click" => Some(egui::Modifiers::SHIFT),
                _ => None,
            };
            if case == "select-all" {
                select_keys::select_all(&mut st);
            } else if let Some(modifiers) = modifiers {
                let row = *st.visible.iter().find(|id| **id != before).expect("a row on Recent Items");
                headless_output(ctx.run_ui(
                    egui::RawInput {
                        events: vec![egui::Event::ModifiersChanged(modifiers)],
                        ..Default::default()
                    },
                    |ui| st.select(ui, row, false),
                ));
            }
            let chosen = st.selection.clone();
            if case.contains('-') {
                assert!(chosen.len() > 1, "{case}: the selection grew");
                frame(&mut inv, &mut st);
                assert_ne!(st.reveal, Some(folder), "{case}: the folder is no longer scrolled to");
            }
            // the moved items arrive
            inv.add_items(vec![aurora_net::inventory::InvItem {
                id: Uuid::from_u128(7_000_002),
                parent: folder,
                name: "Copied notecard".into(),
                asset_type: 7,
                inv_type: 7,
                owner: agent,
                created_at: view::now(),
                ..Default::default()
            }]);
            inv.generation += 1;
            for _ in 0..3 {
                frame(&mut inv, &mut st);
            }
            assert_eq!(st.tab, RECENT_TAB);
            assert_eq!(st.search, search);
            if case.contains('-') {
                assert!(st.visible.contains(&folder), "{case}: the folder shows on Recent Items");
                assert_eq!(st.selection, chosen, "{case}: the user's selection stays");
                assert_ne!(st.reveal, Some(folder), "{case}: no jump to the folder when it shows");
                assert!(!st.selection.contains(&folder) || chosen.contains(&folder));
            } else if search.is_empty() {
                assert!(st.visible.contains(&folder), "the folder shows on Recent Items");
                assert_eq!(st.selected, Some(folder));
                assert_eq!(st.selection, HashSet::from([folder]));
                assert_eq!(st.reveal, None, "scrolled to once drawn");
            } else {
                assert!(!st.visible.contains(&folder), "the search leaves the folder out");
                assert_eq!(st.selected, Some(before));
                assert_eq!(st.selection, HashSet::from([before]), "Delete still acts on the user's selection");
            }
        }
    }

    /// #5646 on Recent Items with a search that lists other items: the
    /// copied folder the search leaves out opens none of its parents while
    /// it waits, so My Inventory folded by the user stays folded; once an
    /// item that matches lands in it, its path opens and it is selected.
    #[test]
    fn a_copied_folder_the_search_leaves_out_opens_no_parent_until_it_matches() {
        let ctx = egui::Context::default();
        let mut inv = view_inventory(false);
        let root = inv.root;
        let agent = Uuid::from_u128(2);
        let (folder, elsewhere) = (Uuid::from_u128(7_000_001), Uuid::from_u128(7_000_003));
        inv.created_folders(vec![
            aurora_net::inventory::InvFolder {
                id: folder,
                parent: root,
                name: "Copied object".into(),
                ..Default::default()
            },
            aurora_net::inventory::InvFolder {
                id: elsewhere,
                parent: root,
                name: "Hats".into(),
                ..Default::default()
            },
        ]);
        let recent = |id: u128, parent: Uuid, name: &str| aurora_net::inventory::InvItem {
            id: Uuid::from_u128(id),
            parent,
            name: name.into(),
            asset_type: 7,
            inv_type: 7,
            owner: agent,
            created_at: view::now(),
            ..Default::default()
        };
        // the search's other match, outside the copied folder
        inv.add_items(vec![recent(7_000_004, elsewhere, "Red hat")]);
        inv.generation += 1;
        let facts = Facts {
            agent,
            ..Default::default()
        };
        let mut prefs = InventoryPreferences::default();
        let mut st = InventoryUi::default();
        set_tab(&mut st, &prefs, RECENT_TAB);
        st.search = "hat".into();
        let palette = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut frame = |inv: &mut Inventory, st: &mut InventoryUi| {
            st.take_visible();
            let (search, filters) = (st.search.clone(), st.filters.clone());
            st.view
                .search(inv, root, &search, &prefs, &filters, RECENT_TAB, None, &facts, agent, view::now());
            headless_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 400.0))),
                    ..Default::default()
                },
                |ui| {
                    list(
                        ui,
                        &palette,
                        &icons,
                        inv,
                        st,
                        &mut prefs,
                        &facts,
                        &mut vec![],
                        360.0,
                        root,
                        true,
                        true,
                    );
                },
            ));
        };
        st.show_copied_folder(&inv, &InventoryPreferences::default(), folder);
        frame(&mut inv, &mut st);
        assert!(st.visible.contains(&Uuid::from_u128(7_000_004)), "the search lists its other match");
        assert!(!st.view.lists(&inv, root, folder), "and leaves the copied folder out");
        // the user folds My Inventory while the folder waits
        st.result_tree.set_open(root, RECENT_TAB, false);
        for _ in 0..3 {
            frame(&mut inv, &mut st);
        }
        assert!(!st.result_tree.is_open(root, RECENT_TAB), "My Inventory stays folded");
        assert!(!st.visible.contains(&Uuid::from_u128(7_000_004)));
        assert_eq!(st.reveal, Some(folder), "the folder still waits");
        assert!(st.selected.is_none(), "nothing hidden is selected");
        // an item that matches lands in the folder: its path opens
        inv.add_items(vec![recent(7_000_002, folder, "Copied hat")]);
        inv.generation += 1;
        for _ in 0..3 {
            frame(&mut inv, &mut st);
        }
        assert!(st.result_tree.is_open(root, RECENT_TAB), "My Inventory opens for the folder");
        assert!(st.visible.contains(&folder), "the folder shows");
        assert_eq!(st.selected, Some(folder));
        assert_eq!(st.reveal, None, "the reveal done");
    }

    /// Emptying a search on Recent Items folds the folders again but those
    /// above the rows selected, all of them: none leaves the selection for
    /// being out of sight.
    #[test]
    fn every_row_selected_in_a_recent_search_stays_in_sight_after_it() {
        let ctx = egui::Context::default();
        let mut inv = view_inventory(false);
        let root = inv.root;
        let agent = Uuid::from_u128(2);
        let ids = [7_100_001u128, 7_100_002, 7_100_003];
        inv.created_folders(
            ids.iter()
                .map(|id| aurora_net::inventory::InvFolder {
                    id: Uuid::from_u128(*id),
                    parent: root,
                    name: format!("Folder {id}"),
                    type_default: -1,
                    ..Default::default()
                })
                .collect(),
        );
        let hat = |id: u128| Uuid::from_u128(id + 100);
        inv.add_items(
            ids.iter()
                .map(|id| aurora_net::inventory::InvItem {
                    id: hat(*id),
                    parent: Uuid::from_u128(*id),
                    name: format!("Hat {id}"),
                    asset_type: 7,
                    inv_type: 7,
                    owner: agent,
                    created_at: view::now(),
                    ..Default::default()
                })
                .collect(),
        );
        inv.generation += 1;
        let facts = Facts {
            agent,
            ..Default::default()
        };
        let mut prefs = InventoryPreferences::default();
        let mut st = InventoryUi::default();
        set_tab(&mut st, &prefs, RECENT_TAB);
        let palette = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut frame = |inv: &mut Inventory, st: &mut InventoryUi| {
            st.take_visible();
            let (search, filters) = (st.search.clone(), st.filters.clone());
            st.view
                .search(inv, root, &search, &prefs, &filters, RECENT_TAB, None, &facts, agent, view::now());
            headless_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 400.0))),
                    ..Default::default()
                },
                |ui| {
                    list(
                        ui,
                        &palette,
                        &icons,
                        inv,
                        st,
                        &mut prefs,
                        &facts,
                        &mut vec![],
                        360.0,
                        root,
                        true,
                        true,
                    );
                },
            ));
        };
        for _ in 0..2 {
            frame(&mut inv, &mut st);
        }
        assert!(!st.visible.contains(&hat(ids[0])), "folded at first");
        st.search = "hat".into();
        for _ in 0..2 {
            frame(&mut inv, &mut st);
        }
        assert!(ids.iter().all(|id| st.visible.contains(&hat(*id))));
        let chosen = HashSet::from([hat(ids[0]), hat(ids[1])]);
        st.selected = Some(hat(ids[0]));
        st.selection = chosen.clone();
        frame(&mut inv, &mut st);
        st.search.clear();
        controls::after_search(&inv, &mut st, true);
        for _ in 0..3 {
            frame(&mut inv, &mut st);
        }
        assert_eq!(st.selection, chosen);
        assert!(chosen.iter().all(|id| st.visible.contains(id)));
        assert!(!st.visible.contains(&hat(ids[2])), "the others are folded again");
    }

    /// #5646 in the Legacy style, its rows 20 points high, with a name wide
    /// enough for a horizontal scroll bar: "Copy to inventory"'s folder,
    /// listed last, is revealed fully in sight above that bar (the list's end
    /// counts the rows' real height), and stays fully in sight as its
    /// batches, landing frame after frame, move it up the date order.
    #[test]
    fn a_copied_folder_listed_last_stays_fully_in_sight_above_the_scroll_bar() {
        use aurora_net::inventory::{InvFolder, InvItem};
        let ctx = egui::Context::default();
        // the viewer's solid scroll bars, which take their strip from the list
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let mut inv = view_inventory(false);
        let root = inv.root;
        let agent = Uuid::from_u128(2);
        let now = view::now();
        let sample = |n: u128| Uuid::from_u128(20_000_000 + n);
        inv.created_folders(
            (0..120)
                .map(|n| InvFolder {
                    id: sample(n),
                    parent: root,
                    // every row wider than the list: its horizontal bar shows throughout
                    name: format!("Sample folder {n:03} {}", "W".repeat(100)),
                    type_default: -1,
                    ..Default::default()
                })
                .collect(),
        );
        inv.add_items(
            (0..120)
                .map(|n| InvItem {
                    id: Uuid::from_u128(30_000_000 + n),
                    parent: sample(n),
                    name: format!("Sample notecard {n:03}"),
                    asset_type: 7,
                    inv_type: 7,
                    owner: agent,
                    created_at: now - if n < 60 { 1_800 } else { 5_400 },
                    ..Default::default()
                })
                .collect(),
        );
        let folder = Uuid::from_u128(10_000_000);
        inv.created_folders(vec![InvFolder {
            id: folder,
            parent: root,
            // a full-width Z comes after the names of every script
            name: format!("Ｚ Copied object {}", "W".repeat(100)),
            type_default: -1,
            ..Default::default()
        }]);
        let facts = Facts {
            agent,
            ..Default::default()
        };
        let mut prefs = InventoryPreferences::default();
        prefs.sort.folders_by_name = false;
        // the Library would list below it
        prefs.show_library = false;
        // the window's own, read by the copy as it starts waiting
        let shared = prefs.clone();
        let mut st = InventoryUi::default();
        let palette = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut frame_time = 0.0;
        // the window's frame: last frame's rows, then the list; gives the
        // rows' pitch and height
        let mut frame = |inv: &mut Inventory, st: &mut InventoryUi| {
            frame_time += 1.0 / 60.0;
            st.take_visible();
            let mut rows = (0.0, 0.0);
            headless_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 400.0))),
                    time: Some(frame_time),
                    ..Default::default()
                },
                |ui| {
                    ui.scope(|ui| {
                        tree_spacing(ui);
                        let height = rows::row_height(ui, &palette, st);
                        rows = (height + ui.spacing().item_spacing.y, height);
                    });
                    // the list's place, as `list_and_foot` gives it: no room below
                    let place = egui::Rect::from_min_size(ui.cursor().min, egui::vec2(500.0, 360.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(place), |ui| {
                        list(
                            ui,
                            &palette,
                            &icons,
                            inv,
                            st,
                            &mut prefs,
                            &facts,
                            &mut vec![],
                            360.0,
                            root,
                            false,
                            true,
                        );
                    });
                },
            ));
            rows
        };
        let fully_shown = |st: &InventoryUi, (pitch, row): (f32, f32)| {
            let index = st.plain.position(folder).expect("listed");
            let shown = st.list_shown.expect("the list");
            let (offset, height) = (shown.offset.clamp(0.0, shown.max), st.list_viewport.expect("the list").1);
            let top = index as f32 * pitch;
            (index, top >= offset - 0.01 && top + row <= offset + height + 0.01)
        };
        for _ in 0..20 {
            frame(&mut inv, &mut st);
        }
        st.show_copied_folder(&inv, &shared, folder);
        let mut rows = (0.0, 0.0);
        for n in 0.. {
            assert!(n < 40, "the folder's row is drawn");
            rows = frame(&mut inv, &mut st);
            if st.visible.contains(&folder) {
                break;
            }
        }
        assert_eq!(rows.1, rows::ROW_HEIGHT, "the Legacy style's rows");
        assert_eq!(st.plain.position(folder), Some(st.plain.rows.len() - 1), "listed last");
        assert!(
            st.list_viewport.expect("the list").1 < 359.0,
            "a horizontal scroll bar takes its strip"
        );
        let (index, shown) = fully_shown(&st, rows);
        assert!(shown, "revealed fully in sight at row {index}");
        let mut last = index;
        for (batch, date) in [(0u128, now - 2_700), (1, now)] {
            inv.server_updated(
                vec![],
                (0..20)
                    .map(|n| InvItem {
                        id: Uuid::from_u128(40_000_000 + batch * 100 + n),
                        parent: folder,
                        name: format!("Copied notecard {n}"),
                        asset_type: 7,
                        inv_type: 7,
                        owner: agent,
                        created_at: date,
                        ..Default::default()
                    })
                    .collect(),
            );
            let rows = frame(&mut inv, &mut st);
            assert_eq!(st.selected, Some(folder), "batch {batch}");
            let (index, shown) = fully_shown(&st, rows);
            assert!(last >= index + 40, "batch {batch}: moved up {last} -> {index}");
            assert!(shown, "batch {batch}: fully in sight at row {index}");
            last = index;
        }
        for _ in 0..5 {
            let rows = frame(&mut inv, &mut st);
            assert!(fully_shown(&st, rows).1, "still fully in sight");
        }
    }

    /// Review of PR #5711: the keys pressed on Recent Items while the copied
    /// folder comes in act on the selection drawn. In the frame the folder
    /// is selected in, ArrowDown goes to the row after the user's row, not
    /// after the folder, and letters that find nothing leave the folder
    /// selected; Esc in the frame the folder enters the results, below the
    /// list's foot, selects nothing and does not scroll to it.
    #[test]
    fn keys_pressed_as_the_copied_folder_comes_in_act_on_the_selection_drawn() {
        use aurora_net::inventory::{InvFolder, InvItem};
        for case in ["arrow", "letters", "escape", "home"] {
            let ctx = egui::Context::default();
            let root = Uuid::from_u128(1);
            let mut inv = Inventory {
                root,
                ..Default::default()
            };
            inv.folders.insert(
                root,
                crate::world::inventory::Folder {
                    info: InvFolder {
                        id: root,
                        name: "My Inventory".into(),
                        type_default: 8,
                        ..Default::default()
                    },
                    children: vec![],
                    items: vec![],
                    state: FetchState::Fetched,
                    library: false,
                },
            );
            let agent = Uuid::from_u128(2);
            let now = view::now();
            let sample = |n: u128| Uuid::from_u128(20_000_000 + n);
            let item = |id: u128, parent: Uuid| InvItem {
                id: Uuid::from_u128(id),
                parent,
                name: format!("Notecard {id}"),
                asset_type: 7,
                inv_type: 7,
                owner: agent,
                created_at: now,
                ..Default::default()
            };
            inv.created_folders(
                (0..60)
                    .map(|n| InvFolder {
                        id: sample(n),
                        parent: root,
                        name: format!("Sample folder {n:03}"),
                        type_default: -1,
                        ..Default::default()
                    })
                    .collect(),
            );
            inv.add_items((0..60).map(|n| item(30_000_000 + n, sample(n))).collect());
            // listed first, in sight, or last, below the list's foot
            let folder = Uuid::from_u128(10_000_000);
            inv.created_folders(vec![InvFolder {
                id: folder,
                parent: root,
                name: if matches!(case, "escape" | "home") {
                    "ZZ Copied object"
                } else {
                    "AA Copied object"
                }
                .into(),
                type_default: -1,
                ..Default::default()
            }]);
            let facts = Facts {
                agent,
                ..Default::default()
            };
            let mut prefs = InventoryPreferences {
                show_library: false,
                ..Default::default()
            };
            let mut st = InventoryUi::default();
            set_tab(&mut st, &prefs, RECENT_TAB);
            let user = sample(5);
            st.selected = Some(user);
            st.selection = HashSet::from([user]);
            let palette = crate::theme::Theme::default().palette();
            let icons = Icons::default();
            let mut time = 0.0;
            // the window's frame: last frame's rows, then the list, which has
            // the keyboard
            let mut frame = |inv: &mut Inventory, st: &mut InventoryUi, events: Vec<egui::Event>| {
                time += 1.0 / 60.0;
                st.take_visible();
                let (search, filters) = (st.search.clone(), st.filters.clone());
                st.view
                    .search(inv, root, &search, &prefs, &filters, RECENT_TAB, None, &facts, agent, view::now());
                crate::ui::login::test_output(ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 400.0))),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        ui.memory_mut(|m| m.request_focus(clipboard::focus_id(st)));
                        list(
                            ui,
                            &palette,
                            &icons,
                            inv,
                            st,
                            &mut prefs,
                            &facts,
                            &mut vec![],
                            360.0,
                            root,
                            true,
                            true,
                        );
                    },
                ));
            };
            let key = |key| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            };
            for _ in 0..3 {
                frame(&mut inv, &mut st, vec![]);
            }
            // Home on the first row, which it leaves selected
            let user = if case == "home" {
                let first = st.result_tree.order[0];
                st.selected = Some(first);
                st.selection = HashSet::from([first]);
                first
            } else {
                user
            };
            st.show_copied_folder(&inv, &InventoryPreferences::default(), folder);
            for _ in 0..3 {
                frame(&mut inv, &mut st, vec![]);
            }
            assert!(!st.visible.contains(&folder), "{case}: an empty folder is not recent");
            assert!(st.visible.contains(&user), "{case}");
            let offset = |st: &InventoryUi| st.list_viewport.expect("the list").0;
            assert_eq!(offset(&st), 0.0, "{case}");
            // its item lands
            inv.add_items(vec![item(7_000_002, folder)]);
            inv.generation += 1;
            if case == "escape" {
                frame(&mut inv, &mut st, vec![key(egui::Key::Escape)]);
                assert!(st.selection.is_empty() && st.selected.is_none(), "Esc selects nothing");
                assert_eq!(offset(&st), 0.0, "the list stays where it was");
                assert!(st.pending_select.is_none());
                assert_eq!(st.reveal, None);
                for _ in 0..3 {
                    frame(&mut inv, &mut st, vec![]);
                }
                assert!(st.selection.is_empty(), "the folder is never selected");
                assert_eq!(offset(&st), 0.0);
                assert!(!st.visible.contains(&folder));
                continue;
            }
            if case == "home" {
                frame(&mut inv, &mut st, vec![key(egui::Key::Home)]);
                assert_eq!(st.selection, HashSet::from([user]), "Home leaves the first row selected");
                assert_eq!(offset(&st), 0.0, "the list stays at its top");
                assert!(st.pending_select.is_none(), "the key taken cancels the folder");
                assert_eq!(st.reveal, None);
                for _ in 0..3 {
                    frame(&mut inv, &mut st, vec![]);
                }
                assert_eq!(st.selection, HashSet::from([user]), "the folder is never selected");
                assert_eq!(offset(&st), 0.0);
                continue;
            }
            frame(&mut inv, &mut st, vec![]);
            assert!(st.visible.contains(&folder), "{case}: drawn at the top");
            assert_eq!(st.selected, Some(user), "{case}: selected at the next frame's start");
            let order = st.result_tree.order.clone();
            let at = |id| order.iter().position(|row| *row == id).expect("listed");
            assert!(at(folder) < at(user), "{case}");
            if case == "arrow" {
                let next = order[at(user) + 1];
                frame(&mut inv, &mut st, vec![key(egui::Key::ArrowDown)]);
                assert_eq!(st.selected, Some(next), "the row after the user's row");
                assert_eq!(st.selection, HashSet::from([next]));
                assert!(st.copied_pin.is_none(), "the folder is given up");
                assert_eq!(st.reveal, None);
                frame(&mut inv, &mut st, vec![]);
                assert_eq!(st.selected, Some(next), "and stays given up");
            } else {
                frame(&mut inv, &mut st, vec![egui::Event::Text("qqq".into())]);
                assert_eq!(st.selected, Some(folder), "letters that find nothing leave it selected");
                assert_eq!(st.selection, HashSet::from([folder]));
                assert!(st.copied_pin.is_some());
            }
        }
    }

    /// Review of PR #5711: the keys of the frame the copied folder is
    /// selected in. Ctrl+A over a selection it leaves as it was (every row
    /// already selected), or a key taken that changes nothing (an arrow at
    /// the list's end, a fold), is the user's choice: the folder does not
    /// come back over the selection drawn. Keys that take nothing leave the
    /// folder selected.
    #[test]
    fn keys_in_the_frame_the_copied_folder_is_selected_in_give_it_up_when_taken() {
        let inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        let (folder, row) = (Uuid::from_u128(3), Uuid::from_u128(9));
        let prefs = InventoryPreferences::default();
        let selected = |keyboard_selection| {
            let mut st = InventoryUi {
                selected: Some(row),
                selection: HashSet::from([row]),
                keyboard_selection,
                ..Default::default()
            };
            st.plain.order = vec![row];
            st.show_copied_folder(&inv, &prefs, folder);
            st.visible.push(folder);
            st.take_visible();
            assert_eq!(st.selected, Some(folder));
            st
        };
        let mut st = selected(true);
        st.keys_before_copied(|st| {
            select_keys::select_all(st);
            false
        });
        assert_eq!(st.selected, Some(row), "Ctrl+A");
        assert_eq!(st.selection, HashSet::from([row]));
        assert!(st.copied_pin.is_none());
        assert_eq!(st.reveal, None);
        let mut st = selected(false);
        assert!(st.keys_before_copied(|_| true));
        assert_eq!(st.selected, Some(row), "a key taken");
        assert_eq!(st.selection, HashSet::from([row]));
        assert!(!st.keyboard_selection);
        assert!(st.copied_pin.is_none());
        assert_eq!(st.reveal, None);
        let mut st = selected(false);
        assert!(!st.keys_before_copied(|_| false));
        assert_eq!(st.selected, Some(folder), "no key taken");
        assert_eq!(st.selection, HashSet::from([folder]));
        assert!(st.copied_pin.is_some());
        // still waiting: a key taken cancels it, one not taken leaves it
        for taken in [false, true] {
            let mut st = InventoryUi {
                selected: Some(row),
                selection: HashSet::from([row]),
                ..Default::default()
            };
            st.show_copied_folder(&inv, &prefs, folder);
            assert_eq!(st.keys_before_copied(|_| taken), taken);
            assert_eq!(st.pending_select.is_none(), taken, "taken {taken}");
            assert_eq!(st.reveal.is_none(), taken, "taken {taken}");
            st.visible.push(folder);
            st.take_visible();
            assert_eq!(st.selected, Some(if taken { row } else { folder }), "taken {taken}");
        }
    }

    /// Review of PR #5711: Ctrl+arrows in the explorer move the keyboard's
    /// place and leave the selection as it is. The user's own move cancels
    /// the waiting copied folder all the same, before its reveal would
    /// scroll the list to it.
    #[test]
    fn the_keyboard_place_moved_cancels_the_waiting_copied_folder() {
        let inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        let (folder, row, next) = (Uuid::from_u128(3), Uuid::from_u128(9), Uuid::from_u128(10));
        let prefs = InventoryPreferences::default();
        let mut st = InventoryUi {
            selected: Some(row),
            selection: HashSet::from([row]),
            ..Default::default()
        };
        st.plain.order = vec![row, next];
        st.show_copied_folder(&inv, &prefs, folder);
        assert_eq!(st.reveal, Some(folder));
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            events: vec![egui::Event::Key {
                key: egui::Key::ArrowDown,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::CTRL,
            }],
            ..Default::default()
        };
        crate::ui::login::test_output(ctx.run_ui(input, |ui| {
            select_keys::handle(ui, &inv, &mut st, true);
        }));
        assert_eq!(st.focus, Some(next), "the keyboard's place moved");
        assert_eq!(st.selection, HashSet::from([row]), "the selection stays");
        assert!(st.pending_select.is_none());
        assert_eq!(st.reveal, None, "the folder is not scrolled to");
        st.visible.push(folder);
        st.take_visible();
        assert_eq!(st.selected, Some(row));
        assert_eq!(st.selection, HashSet::from([row]));
    }

    /// Review of PR #5711: Home, End and the page keys on an empty list
    /// move nothing, but they are the user's keys: the waiting copied
    /// folder is cancelled, and not selected when its items arrive.
    #[test]
    fn a_selection_key_on_an_empty_list_cancels_the_waiting_copied_folder() {
        let inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        let folder = Uuid::from_u128(3);
        let prefs = InventoryPreferences::default();
        for key in [egui::Key::Home, egui::Key::End, egui::Key::PageUp, egui::Key::PageDown] {
            let mut st = InventoryUi::default();
            st.show_copied_folder(&inv, &prefs, folder);
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            };
            crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                assert!(!select_keys::handle(ui, &inv, &mut st, false), "{key:?}: no row to go to");
            }));
            assert!(st.pending_select.is_none(), "{key:?}");
            assert_eq!(st.reveal, None, "{key:?}");
            st.visible.push(folder);
            st.take_visible();
            assert_eq!(st.selected, None, "{key:?}");
        }
    }

    /// A window whose body is not drawn (closed, minimized) still forgets
    /// its rows every frame, so a rename whose row it no longer draws ends
    /// (`finish_hidden_rename`); the copied folder is only selected in a
    /// body drawn, from the rows drawn the frame before it.
    #[test]
    fn a_window_not_drawn_forgets_its_rows_and_selects_nothing() {
        let inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        let (folder, row) = (Uuid::from_u128(3), Uuid::from_u128(9));
        let mut st = InventoryUi {
            selected: Some(row),
            selection: HashSet::from([row]),
            rename: Some(InlineRename {
                id: row,
                name: "Renamed".into(),
                focus: true,
            }),
            ..Default::default()
        };
        st.show_copied_folder(&inv, &InventoryPreferences::default(), folder);
        st.visible.extend([row, folder]);
        // closed with Ctrl+W: its body is not drawn this frame
        st.forget_visible();
        assert!(st.visible.is_empty());
        finish_hidden_rename(&inv, &mut st, &mut vec![]);
        assert!(st.rename.is_none(), "the rename of a row no longer drawn ends");
        // nor the next one: nothing drawn, nothing selected when it shows again
        st.forget_visible();
        st.select_copied(false);
        assert_eq!(st.selected, Some(row));
        assert!(st.pending_select.is_some(), "still waiting for its row");
        st.visible.push(folder);
        st.forget_visible();
        st.select_copied(false);
        assert_eq!(st.selected, Some(folder), "drawn, then selected in the body that follows");
    }

    /// Review of PR #5711: a command started on the selection while the
    /// copied folder waits (a rename, a dialog, the menu Shift+F10 opens on
    /// the selection) cancels it, also when another one was already under
    /// way as the folder started waiting and has ended since.
    #[test]
    fn a_command_started_while_the_copied_folder_waits_cancels_it() {
        let inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        let (folder, row) = (Uuid::from_u128(3), Uuid::from_u128(9));
        let prefs = InventoryPreferences::default();
        let rename = || InlineRename {
            id: row,
            name: String::new(),
            focus: true,
        };
        for (case, already) in [("rename", false), ("menu", false), ("dialog", false), ("rename", true)] {
            let mut st = InventoryUi {
                selected: Some(row),
                selection: HashSet::from([row]),
                ..Default::default()
            };
            if already {
                st.rename = Some(rename());
            }
            st.show_copied_folder(&inv, &prefs, folder);
            st.take_visible();
            assert!(
                st.pending_select.is_some(),
                "{case} {already}: a command under way does not cancel it"
            );
            if already {
                // that rename ends, then another starts
                st.rename = None;
                st.take_visible();
                assert!(st.pending_select.is_some(), "{case} {already}: nor its end");
            }
            match case {
                "rename" => st.rename = Some(rename()),
                "menu" => st.row_menu = Some((row, egui::Pos2::ZERO)),
                _ => {
                    st.dialog = Some(EditDialog::Delete {
                        ids: vec![row],
                        purge: false,
                        from_places: false,
                    })
                }
            }
            st.visible.push(folder);
            st.take_visible();
            assert!(st.pending_select.is_none(), "{case} {already}");
            assert_eq!(st.reveal, None, "{case} {already}");
            assert_eq!(st.selection, HashSet::from([row]), "{case} {already}");
        }
        // a menu open as the folder started waiting, whose Rename or Delete
        // takes its place without a frame between them
        for rename in [true, false] {
            let mut st = InventoryUi {
                selected: Some(row),
                selection: HashSet::from([row]),
                row_menu: Some((row, egui::Pos2::ZERO)),
                ..Default::default()
            };
            st.show_copied_folder(&inv, &prefs, folder);
            st.take_visible();
            assert!(st.pending_select.is_some(), "the menu was already open");
            st.row_menu = None;
            if rename {
                st.rename = Some(InlineRename {
                    id: row,
                    name: String::new(),
                    focus: true,
                });
            } else {
                st.dialog = Some(EditDialog::Delete {
                    ids: vec![row],
                    purge: false,
                    from_places: false,
                });
            }
            st.visible.push(folder);
            st.take_visible();
            assert!(st.pending_select.is_none(), "the menu's command, rename {rename}");
            assert_eq!(st.selection, HashSet::from([row]));
        }
        // a menu open as the folder started waiting, whose Move to... opens a
        // picker of its own: any command chosen from a menu cancels it
        let mut st = InventoryUi {
            selected: Some(row),
            selection: HashSet::from([row]),
            row_menu: Some((row, egui::Pos2::ZERO)),
            ..Default::default()
        };
        st.show_copied_folder(&inv, &prefs, folder);
        st.take_visible();
        st.row_menu = None;
        let ctx = egui::Context::default();
        let mut prefs_menu = InventoryPreferences::default();
        crate::ui::login::test_output(ctx.run_ui(egui::RawInput::default(), |ui| {
            context_catalog::execute(
                context_catalog::Command::Move(row),
                ui,
                &inv,
                &mut st,
                &mut prefs_menu,
                &Facts::default(),
                &mut vec![],
            );
        }));
        assert!(st.move_to.is_some(), "the picker opened");
        assert!(st.pending_select.is_none(), "Move to... cancels the folder");
        st.visible.push(folder);
        st.take_visible();
        assert_eq!(st.selection, HashSet::from([row]));
        // a command that ends is not a start
        let mut st = InventoryUi {
            selected: Some(row),
            selection: HashSet::from([row]),
            rename: Some(InlineRename {
                id: row,
                name: String::new(),
                focus: true,
            }),
            row_menu: Some((row, egui::Pos2::ZERO)),
            ..Default::default()
        };
        st.show_copied_folder(&inv, &prefs, folder);
        st.row_menu = None;
        st.visible.push(folder);
        st.take_visible();
        assert_eq!(st.selected, Some(folder), "the menu closed, the rename still under way");
    }

    /// Review of PR #5711: the list builds a row past the viewport's foot,
    /// clipped away (`rows::scroll`, as ScrollArea::show_rows). The copied
    /// folder's waiting row built there is not shown: the folder is
    /// selected only once its row comes in sight, even in part.
    #[test]
    fn a_waiting_copied_folder_built_below_the_list_is_not_selected() {
        use aurora_net::inventory::InvFolder;
        let ctx = egui::Context::default();
        let root = Uuid::from_u128(1);
        let mut inv = Inventory {
            root,
            ..Default::default()
        };
        inv.folders.insert(
            root,
            crate::world::inventory::Folder {
                info: InvFolder {
                    id: root,
                    name: "My Inventory".into(),
                    type_default: 8,
                    ..Default::default()
                },
                children: vec![],
                items: vec![],
                state: FetchState::Fetched,
                library: false,
            },
        );
        let agent = Uuid::from_u128(2);
        let sample = |n: u128| Uuid::from_u128(20_000_000 + n);
        let folder = Uuid::from_u128(10_000_000);
        inv.created_folders(
            (0..60)
                .map(|n| InvFolder {
                    id: sample(n),
                    parent: root,
                    name: format!("Sample folder {n:03}"),
                    type_default: -1,
                    ..Default::default()
                })
                .chain(std::iter::once(InvFolder {
                    id: folder,
                    parent: root,
                    name: "Sample folder 030 copy".into(),
                    type_default: -1,
                    ..Default::default()
                }))
                .collect(),
        );
        let facts = Facts {
            agent,
            ..Default::default()
        };
        let mut prefs = InventoryPreferences {
            show_library: false,
            ..Default::default()
        };
        let shared = prefs.clone();
        let mut st = InventoryUi::default();
        let user = sample(0);
        st.selected = Some(user);
        st.selection = HashSet::from([user]);
        let palette = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut time = 0.0;
        let mut actions = Vec::new();
        let mut frame = |inv: &mut Inventory, st: &mut InventoryUi| {
            time += 1.0 / 60.0;
            crate::ui::login::test_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 400.0))),
                    time: Some(time),
                    ..Default::default()
                },
                |ui| {
                    st.take_visible_after(selection_input(ui.ctx()));
                    list(
                        ui,
                        &palette,
                        &icons,
                        inv,
                        st,
                        &mut prefs,
                        &facts,
                        &mut actions,
                        360.0,
                        root,
                        false,
                        true,
                    );
                },
            ));
        };
        for _ in 0..3 {
            frame(&mut inv, &mut st);
        }
        let row = |st: &InventoryUi, id: Uuid| {
            ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("inventory_drag_row", st.ui_id, id))))
                .expect("a row drawn")
        };
        let pitch = row(&st, sample(1)).top() - row(&st, sample(0)).top();
        assert!(pitch > 0.0);
        let index = st.plain.position(folder).expect("the folder listed");
        assert!(index > 20, "far down the list: {index}");
        let (_, height) = st.list_viewport.expect("the list drawn");
        let list_rect = st.list_shown.expect("the list drawn").rect;
        // its row just below the list's foot, at the user's place, nothing
        // to reveal
        st.show_copied_folder(&inv, &shared, folder);
        st.reveal = None;
        st.reveal_path.clear();
        // the folder's top in the list, from the first sample's, drawn at
        // the top of the list
        let first = st.plain.position(sample(0)).expect("listed");
        let top = row(&st, sample(0)).top() - list_rect.top() + (index - first) as f32 * pitch;
        let below = top - height - 1.0;
        st.plain_scroll_restore = Some(below);
        frame(&mut inv, &mut st);
        assert!(st.visible.contains(&folder), "the list built its row");
        assert!(row(&st, folder).top() >= list_rect.top() + height, "out of sight");
        for _ in 0..3 {
            st.plain_scroll_restore = Some(below);
            frame(&mut inv, &mut st);
        }
        assert_eq!(st.selected, Some(user), "not selected out of sight");
        assert!(st.pending_select.is_some(), "it still waits");
        // a few points of it in sight: selected
        st.plain_scroll_restore = Some(below + 4.0);
        frame(&mut inv, &mut st);
        frame(&mut inv, &mut st);
        assert_eq!(st.selected, Some(folder), "selected once in sight");
    }

    /// Review of PR #5711: input given on Recent Items as the copied folder
    /// first shows, unselected, acts on the selection drawn. Delete asks
    /// about the user's row, F2 renames it, and a Ctrl-click pressed before
    /// the folder would be selected and released after unselects it: the
    /// folder is not selected in a frame that carries such input, nor while
    /// a mouse button is held (`selection_input`).
    #[test]
    fn input_as_the_copied_folder_shows_acts_on_the_selection_drawn() {
        use aurora_net::inventory::{InvFolder, InvItem};
        for case in ["delete", "f2", "ctrl-click"] {
            let ctx = egui::Context::default();
            let root = Uuid::from_u128(1);
            let mut inv = Inventory {
                root,
                ..Default::default()
            };
            inv.folders.insert(
                root,
                crate::world::inventory::Folder {
                    info: InvFolder {
                        id: root,
                        name: "My Inventory".into(),
                        type_default: 8,
                        ..Default::default()
                    },
                    children: vec![],
                    items: vec![],
                    state: FetchState::Fetched,
                    library: false,
                },
            );
            let agent = Uuid::from_u128(2);
            let now = view::now();
            let sample = |n: u128| Uuid::from_u128(20_000_000 + n);
            let item = |id: u128, parent: Uuid| InvItem {
                id: Uuid::from_u128(id),
                parent,
                name: format!("Notecard {id}"),
                asset_type: 7,
                inv_type: 7,
                owner: agent,
                created_at: now,
                ..Default::default()
            };
            inv.created_folders(
                (0..10)
                    .map(|n| InvFolder {
                        id: sample(n),
                        parent: root,
                        name: format!("Sample folder {n:03}"),
                        type_default: -1,
                        ..Default::default()
                    })
                    .collect(),
            );
            inv.add_items((0..10).map(|n| item(30_000_000 + n, sample(n))).collect());
            let folder = Uuid::from_u128(10_000_000);
            inv.created_folders(vec![InvFolder {
                id: folder,
                parent: root,
                name: "AA Copied object".into(),
                type_default: -1,
                ..Default::default()
            }]);
            let facts = Facts {
                agent,
                ..Default::default()
            };
            let mut prefs = InventoryPreferences {
                show_library: false,
                ..Default::default()
            };
            let mut st = InventoryUi::default();
            set_tab(&mut st, &prefs, RECENT_TAB);
            let user = sample(5);
            st.selected = Some(user);
            st.selection = HashSet::from([user]);
            st.anchor = Some(user);
            let palette = crate::theme::Theme::default().palette();
            let icons = Icons::default();
            let mut time = 0.0;
            let mut actions = Vec::new();
            // the window's frame as `show` draws it: last frame's rows taken
            // with this frame's input, the list, which has the keyboard, then
            // its shortcuts
            let mut frame = |inv: &mut Inventory, st: &mut InventoryUi, events: Vec<egui::Event>, modifiers: egui::Modifiers| {
                time += 1.0 / 60.0;
                let (search, filters) = (st.search.clone(), st.filters.clone());
                st.view
                    .search(inv, root, &search, &prefs, &filters, RECENT_TAB, None, &facts, agent, view::now());
                crate::ui::login::test_output(ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 400.0))),
                        time: Some(time),
                        // the modifiers held, before the frame's own events
                        events: std::iter::once(egui::Event::ModifiersChanged(modifiers)).chain(events).collect(),
                        ..Default::default()
                    },
                    |ui| {
                        st.take_visible_after(selection_input(ui.ctx()));
                        ui.memory_mut(|m| m.request_focus(clipboard::focus_id(st)));
                        list(
                            ui,
                            &palette,
                            &icons,
                            inv,
                            st,
                            &mut prefs,
                            &facts,
                            &mut actions,
                            360.0,
                            root,
                            true,
                            true,
                        );
                        clipboard::shortcuts(ui, inv, root, st, &prefs, &facts, &mut actions);
                    },
                ));
            };
            let none = egui::Modifiers::NONE;
            let key = |key| egui::Event::Key {
                key,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: none,
            };
            for _ in 0..3 {
                frame(&mut inv, &mut st, vec![], none);
            }
            st.show_copied_folder(&inv, &InventoryPreferences::default(), folder);
            for _ in 0..3 {
                frame(&mut inv, &mut st, vec![], none);
            }
            assert!(!st.visible.contains(&folder), "{case}: an empty folder is not recent");
            // its item lands: drawn at the top, not selected yet
            inv.add_items(vec![item(7_000_002, folder)]);
            inv.generation += 1;
            frame(&mut inv, &mut st, vec![], none);
            assert!(st.visible.contains(&folder), "{case}");
            assert_eq!(st.selection, HashSet::from([user]), "{case}");
            // where the user's row is drawn now, below the folder
            let row = ctx
                .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("inventory_drag_row", st.ui_id, user))))
                .expect("the user's row");
            match case {
                "delete" => {
                    frame(&mut inv, &mut st, vec![key(egui::Key::Delete)], none);
                    assert!(
                        matches!(&st.dialog, Some(EditDialog::Delete { ids, .. }) if *ids == vec![user]),
                        "Delete asks about the row drawn selected"
                    );
                    assert_eq!(st.selection, HashSet::from([user]));
                }
                "f2" => {
                    frame(&mut inv, &mut st, vec![key(egui::Key::F2)], none);
                    assert_eq!(
                        st.rename.as_ref().map(|edit| edit.id),
                        Some(user),
                        "F2 renames the row drawn selected"
                    );
                    assert_eq!(st.selection, HashSet::from([user]));
                }
                _ => {
                    let ctrl = egui::Modifiers::COMMAND;
                    let button = |pressed| egui::Event::PointerButton {
                        pos: row.center(),
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: ctrl,
                    };
                    frame(&mut inv, &mut st, vec![egui::Event::PointerMoved(row.center()), button(true)], ctrl);
                    // held: the folder still waits
                    frame(&mut inv, &mut st, vec![], ctrl);
                    assert_eq!(st.selection, HashSet::from([user]), "not selected while the button is held");
                    frame(&mut inv, &mut st, vec![button(false)], ctrl);
                    assert!(st.selection.is_empty(), "the Ctrl-click unselects the row drawn selected");
                    assert!(st.pending_select.is_none(), "and cancels the folder");
                }
            }
            for _ in 0..3 {
                frame(&mut inv, &mut st, vec![], none);
            }
            assert!(
                !st.selection.contains(&folder),
                "{case}: the folder never takes the selection over the input"
            );
        }
    }

    #[test]
    fn creator_keys_follow_the_items_written() {
        let item = |id: u128, creator: u128, owner: u128| aurora_net::inventory::InvItem {
            id: Uuid::from_u128(id),
            creator: Uuid::from_u128(creator),
            owner: Uuid::from_u128(owner),
            asset_type: 6,
            ..Default::default()
        };
        let mut items: crate::world::inventory::items::Items = [item(1, 10, 20), item(2, 10, 20), item(3, 11, 20)]
            .into_iter()
            .map(|it| (it.id, it))
            .collect();
        let mut keys = CreatorKeys::default();
        let sorted = |keys: &CreatorKeys| {
            let mut all: Vec<(u128, u128)> = keys.keys().map(|(c, o)| (c.as_u128(), o.as_u128())).collect();
            all.sort();
            all
        };
        keys.update(&items);
        assert_eq!(sorted(&keys), [(10, 20), (11, 20)]);
        let first = keys.version;
        // one of two records of a key goes: the set stays
        items.remove(&Uuid::from_u128(2));
        keys.update(&items);
        assert_eq!((sorted(&keys), keys.version), (vec![(10, 20), (11, 20)], first));
        // a new creator, a group-owned record, a record without a creator
        items.insert(Uuid::from_u128(4), item(4, 12, 20));
        let mut group = item(5, 10, 30);
        group.group_owned = true;
        items.insert(group.id, group);
        items.insert(Uuid::from_u128(6), item(6, 0, 20));
        keys.update(&items);
        assert_eq!(sorted(&keys), [(10, 0), (10, 20), (11, 20), (12, 20)]);
        assert!(keys.version > first);
        // the last record of a key changes hands, then everything at once
        items.get_mut(&Uuid::from_u128(3)).expect("record").owner = Uuid::from_u128(21);
        keys.update(&items);
        assert_eq!(sorted(&keys), [(10, 0), (10, 20), (11, 21), (12, 20)]);
        for it in items.values_mut() {
            it.owner = Uuid::from_u128(22);
            it.group_owned = false;
        }
        keys.update(&items);
        assert_eq!(sorted(&keys), [(10, 22), (11, 22), (12, 22)]);
    }

    /// RLVa `@shownames` answers for each field, as
    /// LLSidepanelItemInfo::refreshFromItem does: the owner is hidden unless
    /// excepted, the creator only when they also own the item or stand in a
    /// region around, and a resident hidden in one field stays named in
    /// another.
    #[test]
    fn shownames_hides_the_owner_and_the_creator_field_by_field() {
        use crate::world::names::NameScope;
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let me = world.agent_id;
        let near = world
            .objects
            .avatars()
            .find(|(_, o)| o.full_id != me)
            .map(|(_, o)| o.full_id)
            .unwrap();
        let (far, maker) = (Uuid::from_u128(0xfa5), Uuid::from_u128(0xc4ea));
        let item = |owner, creator, group_owned| aurora_net::inventory::InvItem {
            owner,
            creator,
            group_owned,
            ..Default::default()
        };
        let hidden = |world: &World, it: &aurora_net::inventory::InvItem| {
            let mut hidden = HiddenNames::new();
            hide_residents(world, it, &mut hidden);
            let mut fields: Vec<_> = hidden.into_keys().collect();
            fields.sort_by_key(|(_, scope)| *scope != NameScope::Owner);
            fields
        };
        assert!(hidden(&world, &item(far, near, false)).is_empty(), "no restriction");
        world.rlva.configure(true);
        let restrict = |world: &mut World, command: String| {
            world.apply(aurora_net::NetEvent::Chat(aurora_net::ChatMessage {
                from_name: "Names fixture".into(),
                source_id: Uuid::from_u128(1),
                owner_id: me,
                source_type: aurora_net::ChatSourceType::Object,
                chat_type: aurora_net::ChatType::OwnerSay,
                region: None,
                position: glam::Vec3::ZERO,
                message: command,
            }));
            world.refresh_rlva_privacy();
        };
        restrict(&mut world, "@shownames=n".into());
        // someone else's item, made by a resident who is away: the owner alone
        assert_eq!(hidden(&world, &item(far, maker, false)), [(far, NameScope::Owner)]);
        // my own item: its creator is hidden only when they stand around
        assert!(hidden(&world, &item(me, far, false)).is_empty());
        assert_eq!(hidden(&world, &item(me, near, false)), [(near, NameScope::Creator { owner: me })]);
        // a creator who owns the item is hidden in both fields...
        assert_eq!(
            hidden(&world, &item(far, far, false)),
            [(far, NameScope::Owner), (far, NameScope::Creator { owner: far })]
        );
        // ...and stays named as the creator of my item shown at the same time
        let mut both = HiddenNames::new();
        hide_residents(&world, &item(far, far, false), &mut both);
        hide_residents(&world, &item(me, far, false), &mut both);
        assert!(!both.contains_key(&(far, NameScope::Creator { owner: me })));
        // a group's item names no owner, and its creator owns nothing
        assert!(hidden(&world, &item(Uuid::nil(), far, true)).is_empty());
        // an exception names the resident in every field
        restrict(&mut world, format!("@shownames:{near}=add"));
        assert!(hidden(&world, &item(near, near, false)).is_empty());
    }

    #[test]
    fn the_creator_column_names_follow_shownames() {
        use crate::world::names::NameScope;
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let me = world.agent_id;
        let near = world
            .objects
            .avatars()
            .find(|(_, o)| o.full_id != me)
            .map(|(_, o)| o.full_id)
            .unwrap();
        let unknown = Uuid::from_u128(0xc4ea);
        // the resident around, their name known
        world.social.names.insert(near, "Nora Example".into());
        let real = creator_label(&world, near, me);
        assert_eq!(real.as_deref(), Some("Nora Example"));
        assert_eq!(
            creator_label(&world, me, me),
            Some(aurora_i18n::tr!("inventory-owner-you").to_owned())
        );
        assert_eq!(creator_label(&world, unknown, me), None, "not known yet");
        world.rlva.configure(true);
        world.apply(aurora_net::NetEvent::Chat(aurora_net::ChatMessage {
            from_name: "Names fixture".into(),
            source_id: Uuid::from_u128(1),
            owner_id: me,
            source_type: aurora_net::ChatSourceType::Object,
            chat_type: aurora_net::ChatType::OwnerSay,
            region: None,
            position: glam::Vec3::ZERO,
            message: "@shownames=n".into(),
        }));
        world.refresh_rlva_privacy();
        let hidden = creator_label(&world, near, me);
        assert_eq!(hidden, Some(world.social.name_in(NameScope::Creator { owner: me }, &near)));
        assert_ne!(hidden, real, "the stand-in, never the real name");
        assert_eq!(
            creator_label(&world, me, me),
            Some(aurora_i18n::tr!("inventory-owner-you").to_owned()),
            "never oneself"
        );
    }

    #[test]
    fn inventory_tab_filters_keep_independent_defaults_and_live_edits() {
        for separate_searches in [false, true] {
            let mut prefs = InventoryPreferences {
                separate_searches,
                ..Default::default()
            };
            prefs.filter_defaults.permissions = rules::COPY;
            prefs.filters_for_mut(2).age = view::Age::Newer;
            prefs.filters_for_mut(2).hours = 7 * 24;
            let mut st = InventoryUi::default();
            controls::init_filters(&mut st, &prefs);
            st.search = "hat".into();
            st.filters.types = 1 << 6;
            let main = st.filters.clone();
            for tab in [2, 3, 4, RECEIVED_TAB] {
                set_tab(&mut st, &prefs, tab);
                // (Worn starts from its own default, links left out)
                assert_eq!(st.filters, prefs.start_filters(tab));
                assert_eq!(st.search, if separate_searches { "" } else { "hat" });
                st.filters.permissions = rules::MODIFY;
                st.filters.hours = 10 + tab as u32;
            }
            for tab in [0, 2, 3, 4, RECEIVED_TAB, 0] {
                set_tab(&mut st, &prefs, tab);
                if tab == 0 {
                    assert_eq!(st.filters, main);
                    assert_eq!(st.search, "hat");
                } else {
                    assert_eq!(st.filters.permissions, rules::MODIFY);
                    assert_eq!(st.filters.hours, 10 + tab as u32);
                }
            }
            // A second inventory window starts from defaults, not live edits.
            let mut second = InventoryUi::default();
            set_tab(&mut second, &prefs, 2);
            assert_eq!(&second.filters, prefs.filters_for(2));
        }
    }

    #[test]
    fn inventory_recent_filters_survive_a_new_session() {
        let mut prefs = InventoryPreferences::default();
        prefs.filters_for_mut(RECENT_TAB).hours = 48;
        let saved = prefs.clone();
        let mut st = InventoryUi::default();
        controls::init_filters(&mut st, &prefs);
        st.filters.permissions = rules::COPY;
        remember_recent_filters(&mut st, &mut prefs);
        assert_eq!(prefs, saved, "a Recent tab never shown and the main tab's edits write nothing");

        set_tab(&mut st, &prefs, RECENT_TAB);
        remember_recent_filters(&mut st, &mut prefs);
        assert_eq!(prefs, saved, "showing Recent writes nothing either");
        st.filters.types = 1 << 6;
        st.filters.age = view::Age::Newer;
        remember_recent_filters(&mut st, &mut prefs);
        assert_eq!(prefs.filters_for(RECENT_TAB), &st.filters, "an edit on Recent is kept");
        set_tab(&mut st, &prefs, 3);
        st.filters.hours = 5;
        remember_recent_filters(&mut st, &mut prefs);
        assert_eq!(prefs.filters_for(RECENT_TAB).types, 1 << 6, "from its slot while another tab shows");
        assert_eq!(prefs.filters_for(3), saved.filters_for(3), "Worn keeps Keep by default");
        assert_eq!(prefs.filter_defaults, saved.filter_defaults, "the main tab keeps Keep by default");

        // Next session: the preferences come back from disk.
        let json = serde_json::to_string(&prefs).expect("preferences serialize");
        let restored: InventoryPreferences = serde_json::from_str(&json).expect("preferences deserialize");
        let mut next = InventoryUi::default();
        controls::init_filters(&mut next, &restored);
        set_tab(&mut next, &restored, RECENT_TAB);
        assert_eq!(next.filters.types, 1 << 6);
        assert_eq!(next.filters.age, view::Age::Newer);
        assert_eq!(next.filters.hours, 48);
        assert_eq!(next.filters.permissions, 0, "the main tab's live edit stayed in its session");

        // Reset on Recent is kept too.
        next.filters = view::Filters::default();
        let mut prefs = restored;
        remember_recent_filters(&mut next, &mut prefs);
        assert_eq!(prefs.filters_for(RECENT_TAB), &view::Filters::default());
    }

    #[test]
    fn clearing_the_search_keeps_the_creation_date_filter() {
        // #5494: "newer than 250 days" on Recent, a search, its text cleared.
        let mut prefs = InventoryPreferences::default();
        let mut st = InventoryUi::default();
        set_tab(&mut st, &prefs, RECENT_TAB);
        st.filters.age = view::Age::Newer;
        st.filters.hours = 250 * 24;
        st.filters.types = 1 << 6;
        let set = st.filters.clone();
        remember_recent_filters(&mut st, &mut prefs);
        st.search = "hat".into();
        st.clear_search_field();
        assert!(st.search.is_empty());
        assert_eq!(st.filters, set, "only the typed text goes");
        remember_recent_filters(&mut st, &mut prefs);
        assert_eq!(prefs.filters_for(RECENT_TAB), &set, "and the next session keeps it");

        // Back from another tab, the window still shows it.
        set_tab(&mut st, &prefs, 0);
        set_tab(&mut st, &prefs, RECENT_TAB);
        assert_eq!(st.filters, set);

        // Find links: clearing gives back the filters it set aside.
        set_tab(&mut st, &prefs, 0);
        st.filters.age = view::Age::Older;
        st.filters.hours = 48;
        let main = st.filters.clone();
        st.find_links(Uuid::from_u128(8100));
        assert_eq!(st.filters.links, view::Links::Only);
        st.clear_search_field();
        assert_eq!(st.filters, main);
        assert!(st.links_filter.is_none());

        // Nothing typed: the button clears the filters, as the finder's Reset.
        st.clear_search_field();
        assert_eq!(st.filters, view::Filters::default());
        set_tab(&mut st, &prefs, RECENT_TAB);
        assert_eq!(st.filters, set, "on its own tab only");
    }

    #[test]
    fn inventory_recent_filters_two_windows_never_overwrite_each_other() {
        let mut prefs = InventoryPreferences::default();
        let (mut a, mut b) = (InventoryUi::default(), InventoryUi::default());
        set_tab(&mut a, &prefs, RECENT_TAB);
        set_tab(&mut b, &prefs, RECENT_TAB);
        remember_recent_filters(&mut a, &mut prefs);
        remember_recent_filters(&mut b, &mut prefs);
        a.filters.creator = view::Creator::Me;
        for _ in 0..3 {
            remember_recent_filters(&mut a, &mut prefs);
            remember_recent_filters(&mut b, &mut prefs);
            assert_eq!(
                prefs.filters_for(RECENT_TAB).creator,
                view::Creator::Me,
                "b's untouched filters never win"
            );
        }
        b.filters.links = view::Links::Exclude;
        remember_recent_filters(&mut a, &mut prefs);
        remember_recent_filters(&mut b, &mut prefs);
        let kept = prefs.filters_for(RECENT_TAB);
        assert_eq!(
            (kept.creator, kept.links),
            (view::Creator::All, view::Links::Exclude),
            "the last edited wins"
        );
    }

    #[test]
    fn recent_worn_favorites_and_received_use_the_filtered_result_tree() {
        let prefs = InventoryPreferences::default();
        let mut st = InventoryUi::default();
        assert!(!st.result_view(), "All inventory uses the plain tree");
        for tab in [2, 3, 4, RECEIVED_TAB] {
            set_tab(&mut st, &prefs, tab);
            assert!(st.result_view(), "tab {tab} applies its filtered results");
        }
        set_tab(&mut st, &prefs, 0);
        assert!(!st.result_view());
    }

    const ALL: ListKey = ListKey {
        tab: 0,
        filtered: false,
        root: Uuid::from_u128(1),
    };

    /// The list as drawn: at `offset`, its content allowing up to `max`.
    fn shown(st: &mut InventoryUi, offset: f32, max: f32) {
        st.list_shown = Some(ListShown {
            offset,
            max,
            rect: egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(300.0, 240.0)),
        });
    }

    #[test]
    fn an_update_that_shortens_the_list_for_a_moment_keeps_its_place() {
        let mut st = InventoryUi::default();
        shown(&mut st, 384.0, 2000.0);
        hold_list_scroll(&mut st, 10, ALL, false, 0.0);
        assert_eq!((st.scroll_hold, st.scroll_restore), (None, None), "nothing changed");
        hold_list_scroll(&mut st, 11, ALL, false, 0.1);
        assert_eq!(st.scroll_hold.map(|h| h.offset), Some(384.0));
        // the shorter list left the area at its end
        shown(&mut st, 40.0, 40.0);
        hold_list_scroll(&mut st, 12, ALL, false, 0.2);
        assert_eq!(st.scroll_restore, Some(384.0), "a following update keeps the first place");
        // long again: back at its place, and the hold ends there
        shown(&mut st, 384.0, 2000.0);
        hold_list_scroll(&mut st, 12, ALL, false, 0.3);
        assert_eq!((st.scroll_hold, st.scroll_restore), (None, None));
    }

    #[test]
    fn an_update_that_leaves_the_list_long_enough_holds_nothing() {
        let mut st = InventoryUi::default();
        shown(&mut st, 384.0, 2000.0);
        hold_list_scroll(&mut st, 10, ALL, false, 0.0);
        hold_list_scroll(&mut st, 11, ALL, false, 0.1);
        shown(&mut st, 384.0, 2020.0);
        hold_list_scroll(&mut st, 11, ALL, false, 0.2);
        assert_eq!((st.scroll_hold, st.scroll_restore), (None, None));
    }

    /// A row deleted near the end shortens the list for good: the hold ends,
    /// and the keyboard moves the list without being sent back.
    #[test]
    fn a_list_shortened_for_good_is_let_go() {
        let mut st = InventoryUi::default();
        shown(&mut st, 2000.0, 2000.0);
        hold_list_scroll(&mut st, 10, ALL, false, 0.0);
        hold_list_scroll(&mut st, 11, ALL, false, 0.0);
        let mut now = 0.0;
        while st.scroll_hold.is_some() {
            now += 1.0 / 60.0;
            shown(&mut st, 1980.0, 1980.0);
            hold_list_scroll(&mut st, 11, ALL, false, now);
            assert!(now < SCROLL_HOLD_SECONDS + 0.1, "the hold ends");
        }
        assert_eq!(st.scroll_restore, None);

        // held again, then the keyboard takes the list up
        hold_list_scroll(&mut st, 12, ALL, false, now);
        assert!(st.scroll_hold.is_some());
        shown(&mut st, 0.0, 1960.0);
        hold_list_scroll(&mut st, 12, ALL, false, now + 0.1);
        assert_eq!((st.scroll_hold, st.scroll_restore), (None, None), "no snap back");
        hold_list_scroll(&mut st, 12, ALL, false, now + 0.2);
        assert_eq!(st.scroll_restore, None);
    }

    #[test]
    fn the_user_a_reveal_or_another_view_end_the_hold() {
        for end in 0..3 {
            let mut st = InventoryUi::default();
            shown(&mut st, 384.0, 2000.0);
            hold_list_scroll(&mut st, 10, ALL, false, 0.0);
            hold_list_scroll(&mut st, 11, ALL, false, 0.1);
            shown(&mut st, 40.0, 40.0);
            let mut key = ALL;
            let mut user = false;
            match end {
                0 => user = true,
                1 => st.reveal = Some(Uuid::from_u128(5)),
                _ => key.filtered = true,
            }
            hold_list_scroll(&mut st, 11, key, user, 0.2);
            assert_eq!((st.scroll_hold, st.scroll_restore), (None, None), "case {end}");
        }
        // an update during the user's own scrolling holds nothing
        let mut st = InventoryUi::default();
        shown(&mut st, 384.0, 2000.0);
        hold_list_scroll(&mut st, 10, ALL, false, 0.0);
        hold_list_scroll(&mut st, 11, ALL, true, 0.1);
        assert_eq!(st.scroll_hold, None);
    }

    #[test]
    fn each_tab_comes_back_to_its_own_place() {
        let recent = ListKey {
            tab: 2,
            filtered: true,
            ..ALL
        };
        let mut st = InventoryUi::default();
        shown(&mut st, 900.0, 4000.0);
        hold_list_scroll(&mut st, 10, ALL, false, 0.0);
        hold_list_scroll(&mut st, 10, recent, false, 0.1);
        assert_eq!(st.scroll_restore, Some(0.0), "Recent opens at its top the first time");
        shown(&mut st, 120.0, 300.0);
        hold_list_scroll(&mut st, 10, recent, false, 0.2);
        assert_eq!(st.scroll_restore, None);
        hold_list_scroll(&mut st, 10, ALL, false, 0.3);
        assert_eq!(st.scroll_restore, Some(900.0), "the inventory's place, not Recent's end");
        shown(&mut st, 900.0, 4000.0);
        hold_list_scroll(&mut st, 10, recent, false, 0.4);
        assert_eq!(st.scroll_restore, Some(120.0));
    }

    /// Emptying the search of a tab that still shows its results leaves that
    /// list where it is: the plain list's place waits for the plain list.
    #[test]
    fn emptying_a_search_restores_the_plain_list_only_when_it_is_drawn() {
        let inv = view_inventory(false);
        for (tab, plain) in [(0, true), (2, false), (3, false), (4, false), (RECEIVED_TAB, false)] {
            let mut st = InventoryUi {
                tab,
                plain_scroll: 640.0,
                ..Default::default()
            };
            controls::after_search(&inv, &mut st, true);
            assert_eq!(st.plain_scroll_restore.is_some(), plain, "tab {tab}");
            assert_eq!(st.scroll_restore, None);
        }
        let mut st = InventoryUi {
            plain_scroll: 640.0,
            ..Default::default()
        };
        st.filters.types = 1 << 6;
        controls::after_search(&inv, &mut st, true);
        assert_eq!(st.plain_scroll_restore, None, "a filter keeps the result tree");
    }

    #[test]
    fn inventory_updates_keep_the_scroll_and_an_explicit_reveal_takes_precedence() {
        let ctx = egui::Context::default();
        let mut inv = view_inventory(true);
        let root = inv.root;
        let mut small = Inventory {
            root,
            lib_root: inv.lib_root,
            generation: inv.generation + 1,
            ..Default::default()
        };
        let mut root_folder = inv.folders.get(&root).expect("inventory root").clone();
        root_folder.children.clear();
        root_folder.items.clear();
        small.folders.insert(root, root_folder);
        let facts = Facts {
            agent: Uuid::from_u128(2),
            ..Default::default()
        };
        let mut st = InventoryUi {
            expand_all: Some(true),
            ..Default::default()
        };
        let mut prefs = InventoryPreferences::default();
        let palette = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        fn frame(
            ctx: &egui::Context,
            palette: &Palette,
            icons: &Icons,
            inv: &mut Inventory,
            st: &mut InventoryUi,
            prefs: &mut InventoryPreferences,
            facts: &Facts,
        ) -> egui::scroll_area::ScrollAreaOutput<()> {
            let root = inv.root;
            let mut out = None;
            headless_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 340.0))),
                    ..Default::default()
                },
                |ui| {
                    out = Some(list(
                        ui,
                        palette,
                        icons,
                        inv,
                        st,
                        prefs,
                        facts,
                        &mut vec![],
                        260.0,
                        root,
                        false,
                        true,
                    ));
                },
            ));
            out.expect("inventory list drawn")
        }

        let initial = frame(&ctx, &palette, &icons, &mut inv, &mut st, &mut prefs, &facts);
        assert!(initial.content_size.y > 1_000.0, "large inventory can scroll");
        crate::ui::widgets::scroll_offset::set(&ctx, initial.id, egui::vec2(0.0, 600.0));
        let scrolled = frame(&ctx, &palette, &icons, &mut inv, &mut st, &mut prefs, &facts);
        assert!(scrolled.state.unclamped_offset().y > 500.0);

        std::mem::swap(&mut inv, &mut small); // offer arrives, then is temporarily moved out of the tree
        frame(&ctx, &palette, &icons, &mut inv, &mut st, &mut prefs, &facts);
        assert!(st.scroll_hold.is_some(), "keep the old offset while the tree is briefly shorter");
        std::mem::swap(&mut inv, &mut small); // final inventory contents are visible
        inv.generation += 2;
        let restored = frame(&ctx, &palette, &icons, &mut inv, &mut st, &mut prefs, &facts);
        assert!((restored.state.unclamped_offset().y - 600.0).abs() < 1.0);
        let settled = frame(&ctx, &palette, &icons, &mut inv, &mut st, &mut prefs, &facts);
        assert!((settled.state.unclamped_offset().y - 600.0).abs() < 1.0);

        let accepted = Uuid::from_u128(10000);
        st.show_original(&inv, accepted);
        frame(&ctx, &palette, &icons, &mut inv, &mut st, &mut prefs, &facts);
        assert_eq!(st.selected, Some(accepted));
        assert!(st.visible.contains(&accepted), "the revealed item is selected and drawn");
    }

    #[test]
    fn collapse_goes_back_to_the_top_folders() {
        let ctx = egui::Context::default();
        let mut inv = view_inventory(true);
        let root = inv.root;
        crate::world::inventory::demo::seed_many_folders(&mut inv, 300);
        let facts = Facts {
            agent: Uuid::from_u128(2),
            ..Default::default()
        };
        let mut st = InventoryUi {
            expand_all: Some(true),
            ..Default::default()
        };
        let mut prefs = InventoryPreferences::default();
        let palette = crate::theme::Theme::default().palette();
        let icons = Icons::default();
        let mut frame = |inv: &mut Inventory, st: &mut InventoryUi| {
            let mut out = None;
            headless_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 340.0))),
                    ..Default::default()
                },
                |ui| {
                    out = Some(list(
                        ui,
                        &palette,
                        &icons,
                        inv,
                        st,
                        &mut prefs,
                        &facts,
                        &mut vec![],
                        260.0,
                        root,
                        false,
                        true,
                    ));
                },
            ));
            out.expect("inventory list drawn")
        };

        let open = frame(&mut inv, &mut st);
        crate::ui::widgets::scroll_offset::set(&ctx, open.id, egui::vec2(0.0, open.content_size.y));
        let bottom = frame(&mut inv, &mut st);
        assert!(bottom.state.unclamped_offset().y > 1_000.0, "scrolled down the open tree");

        st.expand_all = Some(false);
        let collapsed = frame(&mut inv, &mut st);
        assert!(collapsed.content_size.y > 2_000.0, "the closed top folders still make a long list");
        assert!(collapsed.state.unclamped_offset().y < 1.0, "Collapse shows the top folders");
        let settled = frame(&mut inv, &mut st);
        assert!(settled.state.unclamped_offset().y < 1.0, "and stays there");

        // The search results' tree does the same.
        st.scroll_hold = Some(ScrollHold { offset: 900.0, until: 0.0 });
        st.expand_all = Some(false);
        prepare_result_tree(&mut st, &inv, root);
        assert_eq!((st.scroll_restore, st.scroll_hold), (Some(0.0), None));
    }

    #[test]
    fn inventory_tab_filters_preserve_advanced_and_temporary_searches() {
        let prefs = InventoryPreferences::default();
        let mut st = InventoryUi::default();
        controls::init_filters(&mut st, &prefs);
        st.search = "hat".into();
        st.filters.permissions = rules::COPY;
        st.find_links(Uuid::from_u128(10));
        set_tab(&mut st, &prefs, 2);
        assert!(st.links_filter.is_none() && st.saved_filters.is_none());
        st.search = "recent".into();
        st.enter_advanced(view::SearchField::Name);
        let rules = st.filters.smart.clone();
        set_tab(&mut st, &prefs, 0);
        assert!(!st.advanced && st.filters.smart.is_none());
        assert_eq!(st.search, "recent");
        assert_eq!(st.links_filter, Some(Uuid::from_u128(10)));
        st.restore_saved_filters();
        assert_eq!(st.filters.permissions, rules::COPY);
        set_tab(&mut st, &prefs, 2);
        assert!(st.advanced);
        assert_eq!(st.filters.smart, rules);
        st.leave_advanced();
        assert_eq!(st.search, "recent");
    }

    #[test]
    fn inventory_tab_filters_survive_show_original_and_find_similar_elsewhere() {
        let prefs = InventoryPreferences::default();
        let mut st = InventoryUi::default();
        set_tab(&mut st, &prefs, 2);
        st.filters.types = 1 << 19;
        st.filters.age = view::Age::Older;
        let recent = st.filters.clone();
        st.show_original(&Inventory::default(), Uuid::from_u128(1));
        assert_eq!(st.tab, 0);
        assert!(!st.filters.active());
        set_tab(&mut st, &prefs, 2);
        assert_eq!(st.filters, recent);
        st.find_similar(smart::SmartQuery::default());
        assert_eq!(st.tab, 0);
        set_tab(&mut st, &prefs, 2);
        assert_eq!(st.filters, recent);
        assert!(!st.finding_similar() && !st.advanced);
        set_tab(&mut st, &prefs, 0);
        assert!(st.finding_similar() && st.advanced);
        st.end_similar();
        assert!(st.filters.smart.is_none());
    }

    #[test]
    fn clicking_inventory_tabs_switches_filters_in_both_layouts() {
        use crate::ui::widgets::elide_tests::Frames;

        for classic in [false, true] {
            let mut frames = Frames::new();
            crate::theme::Theme::default().apply(&frames.ctx, 1.0);
            let p = crate::theme::Theme::default().palette();
            let mut inv = view_inventory(false);
            let mut prefs = InventoryPreferences {
                last_logout: 1,
                ..Default::default()
            };
            prefs.filter_defaults.types = 1 << 1;
            prefs.filters_for_mut(2).types = 1 << 6;
            let mut st = InventoryUi::default();
            let mut run = |st: &mut InventoryUi, events| {
                st.visible.clear();
                frames.run(events, |ui| {
                    ui.set_max_size(Vec2::new(380.0, 700.0));
                    if classic {
                        inventory_contents(ui, &p, &Icons::default(), &mut inv, st, &mut prefs, &Facts::default(), &mut vec![]);
                    } else {
                        aurora::contents(
                            ui,
                            &p,
                            &Icons::default(),
                            &mut inv,
                            st,
                            &mut prefs,
                            &Facts::default(),
                            &std::collections::HashMap::new(),
                            &mut vec![],
                        );
                    }
                })
            };
            for _ in 0..3 {
                run(&mut st, vec![]);
            }
            assert_eq!(st.filters.types, 1 << 1);
            st.filters.permissions = rules::COPY;
            for (tab, label) in [
                (
                    2,
                    if classic {
                        aurora_i18n::tr!("common-recent")
                    } else {
                        aurora_i18n::tr!("inventory-tab-recent")
                    },
                ),
                (
                    0,
                    if classic {
                        aurora_i18n::tr!("common-inventory")
                    } else {
                        aurora_i18n::tr!("inventory-tab-all")
                    },
                ),
                (
                    2,
                    if classic {
                        aurora_i18n::tr!("common-recent")
                    } else {
                        aurora_i18n::tr!("inventory-tab-recent")
                    },
                ),
            ] {
                let texts = run(&mut st, vec![]);
                let pos = texts.iter().find(|text| text.source == label).expect("tab label").rect.center();
                for pressed in [true, false] {
                    run(
                        &mut st,
                        vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: Default::default(),
                            },
                        ],
                    );
                }
                run(&mut st, vec![]);
                assert_eq!(st.tab, tab, "classic={classic}");
                assert_eq!(st.filters.types, if tab == 0 { 1 << 1 } else { 1 << 6 });
                assert_eq!(st.filters.permissions, if tab == 0 { rules::COPY } else { 0 });
            }
        }
    }

    #[test]
    fn quick_search_never_keeps_advanced_rules() {
        // Find similar from advanced mode, then back to quick search: the
        // filters set aside held the rules, they must not come back.
        let mut st = InventoryUi::default();
        st.enter_advanced(view::SearchField::Name);
        st.find_similar(smart::SmartQuery::default());
        st.leave_advanced();
        assert!(!st.advanced && st.filters.smart.is_none());
    }

    #[test]
    fn ending_find_similar_brings_the_rules_back() {
        let mut st = InventoryUi::default();
        st.enter_advanced(view::SearchField::Name);
        let rules = smart::SmartQuery::from_quick("hat", view::SearchField::Name);
        st.filters.smart = Some(rules.clone());
        st.find_similar(smart::SmartQuery::default());
        st.end_similar();
        assert!(st.advanced && !st.finding_similar());
        assert_eq!(st.filters.smart, Some(rules));
    }

    #[test]
    fn show_original_leaves_the_quick_text_out() {
        let inv = Inventory::default();
        let mut st = InventoryUi {
            search: "hat".into(),
            ..Default::default()
        };
        st.enter_advanced(view::SearchField::Name);
        st.show_original(&inv, Uuid::from_u128(1));
        assert!(!st.advanced && st.search.is_empty() && st.filters.smart.is_none());
    }

    #[test]
    fn a_created_folder_is_shown_on_the_tab_in_use() {
        // #4700: Create folder from selection on Recent stayed there in the
        // Legacy Viewer, and moved to the All tab here.
        use aurora_net::inventory::InvFolder;
        let id = Uuid::from_u128;
        let mut inv = Inventory::default();
        inv.created_folders(vec![
            InvFolder {
                id: id(10),
                ..Default::default()
            },
            InvFolder {
                id: id(20),
                parent: id(10),
                ..Default::default()
            },
        ]);
        let prefs = InventoryPreferences::default();
        let mut st = InventoryUi::default();
        set_tab(&mut st, &prefs, RECENT_TAB);
        st.search = "hat".into();
        let filters = st.filters.clone();
        st.selection = HashSet::from([id(30), id(40)]);
        st.show_created(&inv, id(20));
        assert_eq!(st.tab, RECENT_TAB);
        assert_eq!(st.search, "hat");
        assert_eq!(st.filters, filters);
        assert_eq!(st.selected, Some(id(20)));
        assert_eq!(st.selection, HashSet::from([id(20)]));
        assert_eq!(st.anchor, Some(id(20)));
        assert_eq!(st.reveal, Some(id(20)));
        assert!(st.reveal_path.contains(&id(10)));
        // a "+" New Folder: on the All tab, search cleared, as
        // LLPanelMainInventory::doCreate; the mark is used once
        st.created_in_all = true;
        st.show_created(&inv, id(10));
        assert_eq!(st.tab, 0);
        assert!(st.search.is_empty());
        assert_eq!(st.selected, Some(id(10)));
        assert!(!st.created_in_all, "used once");
        set_tab(&mut st, &prefs, RECENT_TAB);
        st.show_created(&inv, id(20));
        assert_eq!(st.tab, RECENT_TAB, "the next folder keeps the tab again");
    }

    /// What `App::submit_inventory_edit` and `inventory_result` do around a
    /// change with no item to copy: the New Folder marks go with it, then the
    /// folder it created is shown (and renamed, for a New Folder).
    fn created_by(inv: &mut Inventory, st: &mut InventoryUi, change: Mutation) -> Uuid {
        use aurora_net::inventory::operations::Operation;
        let in_all = std::mem::take(&mut st.new_folder_in_all);
        let rename = st.take_new_folder(&change);
        st.expect_created(&change, in_all, rename);
        let Some(Operation::Folder { id, .. }) = change.operations.first() else {
            panic!("the change creates a folder first");
        };
        let id = *id;
        assert!(change.copies.is_empty(), "nothing to copy: the branch of #5375");
        let agent = inv.owner;
        let reply = rules::demo_mutate(inv, agent, change).expect("the demo applies the change");
        assert!(reply.copies.is_empty());
        st.finish_created(inv, &reply.created);
        id
    }

    #[test]
    fn a_pasted_folder_with_nothing_to_copy_is_selected_without_a_rename() {
        // #5375: Firestorm never renames a pasted folder; only a folder the
        // user creates (setNeedsAutoRename) opens its name for editing
        use crate::world::inventory::undo::tests_support::{fixture, folder};
        let (mut inv, ids) = fixture();
        let root = inv.root;
        let (empty, look, link) = (Uuid::from_u128(40), Uuid::from_u128(41), Uuid::from_u128(42));
        folder(&mut inv, empty, root, "Empty", -1);
        folder(&mut inv, look, root, "Look", -1);
        inv.add_items(vec![aurora_net::inventory::InvItem {
            id: link,
            parent: look,
            owner: ids.agent,
            name: "Shirt".into(),
            asset_type: 24,
            inv_type: 5,
            asset_id: ids.shirt,
            owner_mask: 0x7fff_ffff,
            ..Default::default()
        }]);
        inv.generation += 1;
        let none = HashSet::new();
        for source in [empty, look] {
            let change = rules::paste(&inv, &[source], ids.objects, false, false, &none, &none).expect("the paste is allowed");
            let mut st = InventoryUi {
                // a New Folder whose change never went: its mark is not this one
                new_folders: HashSet::from([Uuid::new_v4()]),
                ..Default::default()
            };
            let id = created_by(&mut inv, &mut st, change);
            assert_ne!(id, source, "a copy");
            assert_eq!(st.selected, Some(id), "the copy of {source} is selected");
            assert!(st.rename.is_none(), "the copy of {source} is not renamed");
        }
    }

    #[test]
    fn a_folder_copied_by_a_drop_leaves_the_folder_shown() {
        // #6208: a Ctrl-drop on another tab or on the folder column selected
        // the copy, which took the tab in use into the drop's folder
        use crate::world::inventory::undo::tests_support::{fixture, folder};
        let (mut inv, ids) = fixture();
        let root = inv.root;
        let look = Uuid::from_u128(41);
        folder(&mut inv, look, root, "Look", -1);
        inv.generation += 1;

        let mut st = InventoryUi {
            browse: root,
            selected: Some(look),
            ..Default::default()
        };
        let mut actions = Vec::new();
        drag::drop_cargo(
            &inv,
            &[look],
            ids.objects,
            drag::DropMode::Copy,
            &mut st,
            &InventoryPreferences::default(),
            &Facts::default(),
            &mut actions,
        );
        let Ok([InvAction::Edit(change)]) = <[InvAction; 1]>::try_from(actions) else {
            panic!("one inventory change");
        };

        let copy = created_by(&mut inv, &mut st, change);
        assert_ne!(copy, look, "a copy");
        assert_eq!(st.selected, Some(look), "the selection stays");
        assert_eq!(st.reveal, None, "nothing takes the explorer elsewhere");

        // a paste still selects its copy
        let none = HashSet::new();
        let change = rules::paste(&inv, &[look], ids.objects, false, false, &none, &none).expect("the paste is allowed");
        let pasted = created_by(&mut inv, &mut st, change);
        assert_eq!(st.selected, Some(pasted));
    }

    #[test]
    fn a_new_folder_opens_its_name_for_editing() {
        use crate::world::inventory::undo::tests_support::fixture;
        let (mut inv, ids) = fixture();
        let none = HashSet::new();
        for group in [false, true] {
            let mut st = InventoryUi::default();
            let mut actions = Vec::new();
            if group {
                // Create folder from selection, named in place
                context::submit_named(&mut st, &mut actions, rules::group(&inv, &[ids.shirt, ids.hat], &none));
            } else {
                context::new_folder(&mut st, &mut actions, ids.objects, false);
            }
            let Ok([InvAction::Edit(change)]) = <[InvAction; 1]>::try_from(actions) else {
                panic!("one inventory change");
            };
            let id = created_by(&mut inv, &mut st, change);
            assert_eq!(st.selected, Some(id));
            assert_eq!(st.rename.as_ref().map(|r| r.id), Some(id), "group: {group}");
            assert!(st.new_folders.is_empty(), "used once");
            // the folder made from the selection opens, so that what moved
            // into it stays listed; an empty New Folder stays closed (#6829)
            assert_eq!(st.plain.is_open(id), group, "group: {group}");
        }
    }

    #[test]
    fn a_new_folder_keeps_its_rename_past_other_changes() {
        use crate::world::inventory::undo::tests_support::{fixture, folder};
        let (mut inv, ids) = fixture();
        let (empty, root) = (Uuid::from_u128(40), inv.root);
        folder(&mut inv, empty, root, "Empty", -1);
        inv.generation += 1;
        let none = HashSet::new();
        let mut st = InventoryUi::default();
        // two Ctrl+Shift+N in one frame: the first is sent, the second
        // refused as busy; the first one's name still opens
        let mut actions = Vec::new();
        context::new_folder(&mut st, &mut actions, ids.objects, false);
        context::new_folder(&mut st, &mut actions, ids.objects, false);
        let Ok([InvAction::Edit(first), InvAction::Edit(second)]) = <[InvAction; 2]>::try_from(actions) else {
            panic!("two inventory changes");
        };
        let id = created_by(&mut inv, &mut st, first);
        assert_eq!(st.rename.as_ref().map(|r| r.id), Some(id), "the first New Folder");
        assert!(st.take_new_folder(&second), "the refused one takes its own mark");
        assert!(st.new_folders.is_empty());
        // a New Folder waiting on the Marketplace listings' question while
        // a paste is sent: the paste is not renamed, the New Folder still is
        let mut st = InventoryUi::default();
        let mut actions = Vec::new();
        context::new_folder(&mut st, &mut actions, ids.objects, false);
        let Ok([InvAction::Edit(waiting)]) = <[InvAction; 1]>::try_from(actions) else {
            panic!("one inventory change");
        };
        let paste = rules::paste(&inv, &[empty], ids.objects, false, false, &none, &none).expect("the paste is allowed");
        let pasted = created_by(&mut inv, &mut st, paste);
        assert_eq!(st.selected, Some(pasted));
        assert!(st.rename.is_none(), "the paste is not renamed");
        let id = created_by(&mut inv, &mut st, waiting);
        assert_eq!(st.rename.as_ref().map(|r| r.id), Some(id), "the New Folder, once confirmed");
    }

    #[test]
    fn a_folder_created_in_the_listings_is_renamed_only_after_its_plus() {
        use crate::world::inventory::undo::tests_support::{fixture, folder};
        let (mut inv, _) = fixture();
        let root = inv.root;
        let listings = Uuid::from_u128(50);
        folder(
            &mut inv,
            listings,
            root,
            "Marketplace Listings",
            crate::world::marketplace::LISTINGS,
        );
        inv.generation += 1;
        for plus in [false, true] {
            let mut st = InventoryUi::default();
            let mut window = st.take_listings_panel();
            let change = rules::create_folder(listings, "Listing").expect("a folder");
            let Some(aurora_net::inventory::operations::Operation::Folder { id: client, .. }) = change.operations.first() else {
                panic!("a folder");
            };
            if plus {
                window.state.new_folders.insert(*client);
            }
            st.put_listings_panel(window);
            // the window's changes are sent from the main pane, which takes
            // the mark with the change (`submit_inventory_edit`)
            let rename = st.take_new_folder(&change);
            st.expect_created(&change, None, rename);
            // a second "+" while the first is on its way: refused, its mark
            // taken with it, the first one's rename kept
            let second = rules::create_folder(listings, "Listing").expect("a folder");
            let mut window = st.take_listings_panel();
            window.state.new_folders.extend(created_folder(&second));
            st.put_listings_panel(window);
            assert!(st.take_new_folder(&second), "the second mark reaches the main pane");
            // the server's id differs from the one the change asked for
            let id = Uuid::new_v4();
            folder(&mut inv, id, listings, "Listing", -1);
            inv.generation += 1;
            st.finish_created(&inv, &HashMap::from([(*client, id)]));
            let mut window = st.take_listings_panel();
            let panel = &mut window.state;
            assert_eq!(panel.selected, Some(id));
            assert_eq!(panel.rename.as_ref().map(|r| r.id), plus.then_some(id), "plus: {plus}");
            assert!(panel.new_folders.is_empty() && st.new_folders.is_empty(), "used once");
            assert!(st.rename.is_none() && st.selected.is_none(), "the main inventory is left as it was");
            // the new folder's parents open once, a "+" New Folder's too (its
            // rename row is drawn only in an open folder), and can be closed
            // again
            let (mut prefs, facts) = (InventoryPreferences::default(), Facts::default());
            let mut listings_panel = listings::Panel {
                state: panel,
                prefs: &mut prefs,
                facts: &facts,
                actions: Vec::new(),
            };
            assert!(listings_panel.take_reveal().contains(&listings), "plus: {plus}");
            assert!(listings_panel.take_reveal().is_empty(), "taken once");
        }
    }

    #[test]
    fn a_listing_pasted_out_of_view_is_scrolled_to_once() {
        // the Marketplace listings window has no rename row for a pasted
        // listing: its row scrolls itself into view (`Panel::scroll_revealed`)
        let (mut prefs, facts) = (InventoryPreferences::default(), Facts::default());
        let mut st = InventoryUi {
            reveal: Some(Uuid::from_u128(80)),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        ctx.all_styles_mut(|style| style.scroll_animation = egui::style::ScrollAnimation::none());
        let mut offset = 0.0;
        for _ in 0..3 {
            let mut panel = listings::Panel {
                state: &mut st,
                prefs: &mut prefs,
                facts: &facts,
                actions: Vec::new(),
            };
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0))),
                ..Default::default()
            };
            crate::ui::login::test_output(ctx.run_ui(input, |ui| {
                offset = crate::ui::scroll_area::ScrollArea::vertical()
                    .max_height(100.0)
                    .show(ui, |ui| {
                        for row in 0..100u128 {
                            let response = ui.allocate_response(egui::vec2(200.0, 20.0), egui::Sense::click());
                            panel.scroll_revealed(ui, Uuid::from_u128(row), &response);
                        }
                    })
                    .state
                    .unclamped_offset()
                    .y;
            }));
        }
        assert!(offset > 70.0 * 20.0, "the row is in view: {offset}");
        assert!(st.reveal.is_none(), "once, so the list can be scrolled away again");
    }

    #[test]
    fn a_listing_revealed_on_another_tab_is_not_scrolled_to_later() {
        // a listing pasted while the listings window shows another tab, or a
        // filter it does not match: its row is not drawn, and the list does
        // not jump to it when the user next shows it
        let (mut prefs, facts) = (InventoryPreferences::default(), Facts::default());
        let (inv, ctx) = (Inventory::default(), egui::Context::default());
        let pasted = Uuid::from_u128(80);
        for drawn in [false, true] {
            let mut st = InventoryUi {
                reveal: Some(pasted),
                ..Default::default()
            };
            let mut panel = listings::Panel {
                state: &mut st,
                prefs: &mut prefs,
                facts: &facts,
                actions: Vec::new(),
            };
            // a frame without the tree (the interface hidden, the listings
            // loading) keeps the reveal for the frame that draws it
            panel.begin();
            panel.finish(&ctx, &inv);
            assert_eq!(panel.state.reveal, Some(pasted), "no tree drawn, drawn: {drawn}");
            panel.begin();
            // the rows of this frame (`Panel::rename` is asked for each one)
            panel.state.visible.extend((0..10u128).map(Uuid::from_u128));
            if drawn {
                panel.state.visible.push(pasted);
            }
            panel.drop_hidden_reveal();
            panel.finish(&ctx, &inv);
            assert_eq!(st.reveal.is_some(), drawn, "drawn: {drawn}");
        }
    }

    #[test]
    fn a_listing_revealed_while_the_listings_are_closed_is_not_scrolled_to_later() {
        // a listing pasted from the main inventory while the listings window
        // is closed: the window does not jump to it, nor open its folders,
        // when the user next opens it; it stays selected. A New Folder ("+"
        // clicked, then the window closed before the server answered) keeps
        // its reveal: its name opens for editing, opened and scrolled to.
        let (inv, created) = (Inventory::default(), Uuid::from_u128(80));
        for renamed in [false, true] {
            let mut st = InventoryUi::default();
            let window = st.take_listings_panel();
            st.put_listings_panel(window);
            let listings = st.windows.iter_mut().find(|w| w.id == listings::PANEL).expect("listings window");
            listings.state.show_created(&inv, created);
            listings.state.reveal_path.insert(Uuid::from_u128(81));
            if renamed {
                listings.state.begin_rename(&inv, created);
            }
            st.forget_listings_reveal();
            let mut window = st.take_listings_panel();
            assert_eq!(window.state.reveal.is_some(), renamed, "renamed: {renamed}");
            assert_eq!(window.state.selected, Some(created), "still selected, renamed: {renamed}");
            // the window's own frame opens the folders above a New Folder only
            let (mut prefs, facts) = (InventoryPreferences::default(), Facts::default());
            let mut panel = listings::Panel {
                state: &mut window.state,
                prefs: &mut prefs,
                facts: &facts,
                actions: Vec::new(),
            };
            assert_eq!(!panel.take_reveal().is_empty(), renamed, "renamed: {renamed}");
        }
    }

    #[test]
    fn a_folder_window_tags_only_its_own_inventory_changes() {
        let edit = || InvAction::Edit(Default::default());
        let mut st = InventoryUi::default();
        st.open_folder_window(Uuid::from_u128(20));
        let window = &st.windows[0];
        let mut actions = vec![edit(), edit(), InvAction::DualPanel];
        tag_window_edits(window, &mut actions, 1..3);
        assert!(matches!(actions[0], InvAction::Edit(_)), "another window's change");
        assert!(matches!(&actions[1], InvAction::Panel { editor, action }
            if *editor == window.id && matches!(**action, InvAction::Edit(_))));
        assert!(matches!(actions[2], InvAction::DualPanel), "only changes are tagged");
        // the list windows answer for themselves, every other window lets the
        // main window answer (`InventoryWindow::lists_inventory`)
        let folder = st.windows.remove(0);
        let kinds = [
            ("additional", Uuid::nil(), true, Uuid::from_u128(30), true),
            ("document", Uuid::nil(), false, Uuid::from_u128(31), false),
            ("listings", Uuid::nil(), false, listings::PANEL, false),
            ("listings with a root", Uuid::from_u128(20), false, listings::PANEL, false),
        ];
        for (kind, root, additional, id, tagged) in kinds {
            let w = InventoryWindow {
                id,
                root,
                additional,
                state: Box::default(),
                open: true,
            };
            assert_eq!(w.lists_inventory(), tagged, "{kind}");
            let mut actions = vec![edit()];
            tag_window_edits(&w, &mut actions, 0..1);
            assert_eq!(
                matches!(&actions[0], InvAction::Panel { editor, .. } if *editor == id),
                tagged,
                "{kind}"
            );
        }
        assert!(folder.lists_inventory(), "a folder's tree");
        // "Open in a new window" (#4748): a single folder, root nil
        st.open_single_folder_window(Uuid::from_u128(20));
        let single = st.windows.pop().expect("the single folder window");
        // it opens as wide as the window it came from (#6210)
        assert!(!single.state.spawn_compact, "no narrow Aurora window asked");
        assert!(single_window_size(false, false).x >= aurora::Layout::MEDIUM + 20.0);
        assert!(single_window_size(false, true).x < aurora::Layout::MEDIUM + 20.0);
        assert_eq!(
            single_window_size(true, false),
            single_window_size(true, true),
            "the Legacy style has one width"
        );
        // a narrow single folder window or split pane draws the explorer
        // (`Layout::Medium`): its width counts, not what it draws
        st.aurora = Some(aurora::Frame {
            layout: aurora::Layout::Medium,
            rights: Default::default(),
            columns: Default::default(),
            explorer: false,
        });
        st.narrow_width = true;
        st.open_single_folder_window(Uuid::from_u128(20));
        assert!(st.windows.pop().expect("the second").state.spawn_compact, "from the narrow window");
        st.narrow_width = false;
        st.open_single_folder_window(Uuid::from_u128(20));
        assert!(!st.windows.pop().expect("the third").state.spawn_compact, "from the wide window");
        st.aurora = None;
        assert!(single.root.is_nil() && !single.additional);
        assert!(single.lists_inventory(), "a single folder");
        let mut actions = vec![edit()];
        tag_window_edits(&single, &mut actions, 0..1);
        assert!(matches!(&actions[0], InvAction::Panel { editor, .. } if *editor == single.id));
        // an explorer tab dragged out to a window of its own (#4341)
        let torn = InventoryWindow {
            id: Uuid::from_u128(32),
            root: Uuid::nil(),
            additional: false,
            state: Box::new(InventoryUi {
                torn_off: true,
                ..Default::default()
            }),
            open: true,
        };
        assert!(torn.lists_inventory(), "a torn-off tab");
        let mut actions = vec![edit()];
        tag_window_edits(&torn, &mut actions, 0..1);
        assert!(matches!(&actions[0], InvAction::Panel { editor, .. } if *editor == torn.id));
    }

    /// A folder window closed while its New Folder waits (on the Marketplace
    /// listings' question) is gone at the end of the inventory's frame, even
    /// with the inventory closed: its mark goes to the main window first.
    #[test]
    fn a_closed_folder_window_hands_its_new_folder_marks_to_the_main_window() {
        use crate::ui::widgets::elide_tests::Frames;
        let mut frames = Frames::new();
        let theme = crate::theme::Theme::default();
        theme.apply(&frames.ctx, 1.0);
        let p = theme.palette();
        let icons = Icons::load(&frames.ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        crate::world::appearance::seed_demo(&mut world.inventory, crate::demo::DEMO_AGENT);
        let mut st = InventoryUi::default();
        st.open_folder_window(world.inventory.root);
        let (window, client) = (st.windows[0].id, Uuid::from_u128(70));
        st.windows[0].state.new_folders.insert(client);
        st.windows[0].open = false;
        let mut prefs = InventoryPreferences::default();
        let (images, scripts) = (Default::default(), Default::default());
        frames.run(Vec::new(), |ui| {
            show(
                ui.ctx(),
                &p,
                &icons,
                &mut world,
                &mut st,
                None,
                &mut prefs,
                &mut false,
                false,
                &images,
                &Default::default(),
                &Default::default(),
                &scripts,
                false,
            );
        });
        assert!(st.windows.iter().all(|w| w.id != window), "the closed window is gone");
        assert!(st.new_folders.contains(&client), "its mark is the main window's");
    }

    #[test]
    fn opening_inventory_focuses_search_without_taking_it_back() {
        use crate::ui::widgets::elide_tests::Frames;
        for classic in [false, true] {
            let mut frames = Frames::new();
            let ctx = frames.ctx.clone();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let icons = Icons::load(&ctx, None);
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            crate::world::appearance::seed_demo(&mut world.inventory, crate::demo::DEMO_AGENT);
            let mut st = InventoryUi::default();
            let mut prefs = InventoryPreferences::default();
            let images = Default::default();
            let scripts = Default::default();
            let other_id = egui::Id::unique("other_inventory_field");
            let mut other = String::new();
            let mut frame = |st: &mut InventoryUi, mut open, events| {
                frames.run(events, |ui| {
                    ui.add(egui::TextEdit::singleline(&mut other).id(other_id));
                    show(
                        ui.ctx(),
                        &p,
                        &icons,
                        &mut world,
                        st,
                        None,
                        &mut prefs,
                        &mut open,
                        false,
                        &images,
                        &Default::default(),
                        &Default::default(),
                        &scripts,
                        classic,
                    );
                });
            };
            for _ in 0..3 {
                frame(&mut st, true, Vec::new());
            }
            frame(&mut st, true, vec![egui::Event::Text("instructions".into())]);
            assert_eq!(st.search, "instructions", "classic={classic}");
            let search = ctx.memory(|m| m.focused()).expect("search focused");
            assert_ne!(search, other_id);
            ctx.memory_mut(|m| m.request_focus(other_id));
            frame(&mut st, true, Vec::new());
            frame(&mut st, true, vec![egui::Event::Text("elsewhere".into())]);
            assert!(ctx.memory(|m| m.has_focus(other_id)));
            assert_eq!(st.search, "instructions");
            frame(&mut st, false, Vec::new());
            frame(&mut st, true, Vec::new());
            assert!(ctx.memory(|m| m.has_focus(search)), "reopening restores search focus");
            frame(&mut st, true, vec![egui::Event::Text("!".into())]);
            assert_eq!(st.search, "instructions!");
            super::super::widgets::minimize_floater(&ctx, "inventory");
            frame(&mut st, true, Vec::new());
            ctx.memory_mut(|m| m.request_focus(other_id));
            frame(&mut st, true, Vec::new());
            super::super::widgets::expand_floater(&ctx, "inventory");
            for _ in 0..3 {
                frame(&mut st, true, Vec::new());
            }
            assert!(ctx.memory(|m| m.has_focus(search)), "expanding restores search focus");
            assert_eq!(other, "elsewhere");
        }
    }

    #[test]
    fn reopened_on_a_kept_search_inventory_selects_it_and_shown_again_leaves_the_keyboard() {
        use crate::ui::widgets::elide_tests::Frames;
        for classic in [false, true] {
            let mut frames = Frames::new();
            let ctx = frames.ctx.clone();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let icons = Icons::load(&ctx, None);
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            crate::world::appearance::seed_demo(&mut world.inventory, crate::demo::DEMO_AGENT);
            let mut st = InventoryUi::default();
            let mut prefs = InventoryPreferences::default();
            let images = Default::default();
            let scripts = Default::default();
            let other_id = egui::Id::unique("other_inventory_field");
            let mut other = String::new();
            let mut frame = |st: &mut InventoryUi, mut open, events| {
                frames.run(events, |ui| {
                    ui.add(egui::TextEdit::singleline(&mut other).id(other_id));
                    show(
                        ui.ctx(),
                        &p,
                        &icons,
                        &mut world,
                        st,
                        None,
                        &mut prefs,
                        &mut open,
                        false,
                        &images,
                        &Default::default(),
                        &Default::default(),
                        &scripts,
                        classic,
                    );
                });
            };
            let typed = |text: &str| vec![egui::Event::Text(text.into())];
            for _ in 0..3 {
                frame(&mut st, true, Vec::new());
            }
            frame(&mut st, true, typed("shirt"));
            assert_eq!(st.search, "shirt", "classic={classic}");
            let search = ctx.memory(|m| m.focused()).expect("search focused");
            // closed, then opened again on the search it kept
            frame(&mut st, false, Vec::new());
            for _ in 0..3 {
                frame(&mut st, true, Vec::new());
            }
            assert!(ctx.memory(|m| m.has_focus(search)), "classic={classic}");
            frame(&mut st, true, typed("n"));
            assert_eq!(
                st.search, "n",
                "the kept search was selected: the first character replaces it (classic={classic})"
            );
            // the keyboard goes elsewhere, then nowhere (a click on the world)
            ctx.memory_mut(|m| m.request_focus(other_id));
            frame(&mut st, true, Vec::new());
            ctx.memory_mut(|m| m.surrender_focus(other_id));
            frame(&mut st, true, Vec::new());
            // mouselook, or Alt+Shift+U twice: the window was open all along
            super::super::widgets::hide_windows(&ctx, true, super::super::widgets::HideKeep::None);
            for _ in 0..3 {
                frame(&mut st, true, Vec::new());
            }
            super::super::widgets::hide_windows(&ctx, false, super::super::widgets::HideKeep::None);
            for _ in 0..3 {
                frame(&mut st, true, Vec::new());
            }
            assert!(
                !ctx.memory(|m| m.has_focus(search)),
                "shown again, the search does not take the keyboard (classic={classic})"
            );
            frame(&mut st, true, typed("w"));
            assert_eq!(st.search, "n", "a movement key does not type into the search (classic={classic})");
            assert!(other.is_empty());
        }
    }

    #[test]
    fn dual_inventory_tabs_respond_in_their_own_pane() {
        use crate::ui::widgets::elide_tests::{Frames, painted};

        let mut frames = Frames::new();
        let theme = crate::theme::Theme::default();
        theme.apply(&frames.ctx, 1.0);
        let p = theme.palette();
        let icons = Icons::default();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.inventory = tests::view_inventory(false);
        let mut primary = InventoryUi::default();
        let mut dual = InventoryUi::dual_pane();
        let mut prefs = InventoryPreferences::default();
        let mut open = true;
        let images = std::collections::HashMap::new();
        let scripts = Default::default();
        let mut frame = |events| {
            let texts = frames.run(events, |ui| {
                let _ = show(
                    ui.ctx(),
                    &p,
                    &icons,
                    &mut world,
                    &mut primary,
                    Some(&mut dual),
                    &mut prefs,
                    &mut open,
                    false,
                    &images,
                    &Default::default(),
                    &Default::default(),
                    &scripts,
                    true,
                );
            });
            (texts, primary.tab, dual.tab)
        };
        for _ in 0..3 {
            frame(Vec::new());
        }

        let recent = aurora_i18n::tr!("common-recent").to_string();
        let labels: Vec<_> = frame(Vec::new()).0.into_iter().filter(|text| text.source == recent).collect();
        assert_eq!(labels.len(), 2, "each pane draws its own Recent tab");
        let left = labels
            .iter()
            .min_by(|a, b| a.rect.center().x.total_cmp(&b.rect.center().x))
            .unwrap()
            .rect
            .center();
        let right = labels
            .iter()
            .max_by(|a, b| a.rect.center().x.total_cmp(&b.rect.center().x))
            .unwrap()
            .rect
            .center();

        let click = |frame: &mut dyn FnMut(Vec<egui::Event>) -> (Vec<crate::ui::widgets::elide_tests::Text>, usize, usize), pos| {
            for pressed in [true, false] {
                frame(vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]);
            }
        };
        click(&mut frame, left);
        let (_, primary_tab, dual_tab) = frame(Vec::new());
        assert_eq!(primary_tab, 2, "the left pane responds to its tab click");
        assert_eq!(dual_tab, 0, "clicking the left pane leaves the right tab unchanged");
        click(&mut frame, right);
        let (texts, primary_tab, dual_tab) = frame(Vec::new());
        assert_eq!(dual_tab, 2, "the right pane responds to its tab click");
        assert_eq!(primary_tab, 2, "clicking the right pane leaves the left tab unchanged");
        let _ = painted(&texts, &recent);
    }

    /// At the dual panel's default width each pane is under the explorer's
    /// medium width. A pane listing results leaves the other one an explorer:
    /// as the narrow tree, it would search the whole inventory.
    #[test]
    fn both_split_panes_search_the_folder_they_show() {
        use crate::ui::widgets::elide_tests::Frames;

        let (folder, note) = (Uuid::from_u128(8001), Uuid::from_u128(8103));
        let mut frames = Frames::new();
        let theme = crate::theme::Theme::default();
        theme.apply(&frames.ctx, 1.0);
        let p = theme.palette();
        let icons = Icons::default();
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.inventory = tests::view_inventory(false);
        assert_ne!(world.inventory.items[&note].parent, folder, "the note is outside the folder");
        let word = world.inventory.items[&note].name.to_string();
        // the same name in the folder: what the search has to list
        let twin = aurora_net::inventory::InvItem {
            id: Uuid::from_u128(8199),
            parent: folder,
            ..world.inventory.items[&note].clone()
        };
        let found = twin.id;
        assert!(!world.inventory.items.contains_key(&found));
        world.inventory.add_items(vec![twin]);
        let mut left = InventoryUi {
            browse: folder,
            ..Default::default()
        };
        let mut right = InventoryUi {
            browse: folder,
            ..InventoryUi::dual_pane()
        };
        let mut prefs = InventoryPreferences::default();
        let images = std::collections::HashMap::new();
        let scripts = Default::default();

        for (step, left_word, right_word) in [
            ("nothing typed", "", ""),
            ("typed on the left", word.as_str(), ""),
            ("typed on both sides", word.as_str(), word.as_str()),
        ] {
            left.search = left_word.to_owned();
            right.search = right_word.to_owned();
            for _ in 0..6 {
                frames.run(Vec::new(), |ui| {
                    let _ = show(
                        ui.ctx(),
                        &p,
                        &icons,
                        &mut world,
                        &mut left,
                        Some(&mut right),
                        &mut prefs,
                        &mut true,
                        false,
                        &images,
                        &Default::default(),
                        &Default::default(),
                        &scripts,
                        false,
                    );
                });
            }

            for (side, pane) in [("left", &left), ("right", &right)] {
                assert!(
                    pane.aurora.is_some_and(|frame| frame.layout != aurora::Layout::Compact),
                    "{step}: the {side} pane stays an explorer"
                );
                assert!(
                    !pane.view.results.contains(&note),
                    "{step}: the {side} pane searches its folder only"
                );
                assert_eq!(
                    pane.view.results.contains(&found),
                    !pane.search.is_empty(),
                    "{step}: the {side} pane lists its folder's matches"
                );
            }
        }
    }

    /// The dual-panel button of the main window, in both styles, asks the
    /// app for the layout (`InvAction::DualPanel`) and is lit while the
    /// layout shows; the right pane has no such button.
    #[test]
    fn the_main_window_button_switches_the_dual_panel_layout() {
        use crate::ui::widgets::elide_tests::Frames;
        let button_id = egui::Id::unique("inventory_dual_button");
        for classic in [false, true] {
            let mut frames = Frames::new();
            let ctx = frames.ctx.clone();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let icons = Icons::load(&ctx, None);
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            crate::world::appearance::seed_demo(&mut world.inventory, crate::demo::DEMO_AGENT);
            let mut st = InventoryUi::default();
            let mut dual = InventoryUi::dual_pane();
            let mut prefs = InventoryPreferences::default();
            let images = Default::default();
            let scripts = Default::default();
            let mut frame = |st: &mut InventoryUi, mut dual: Option<&mut InventoryUi>, events: Vec<egui::Event>| {
                let mut actions = Vec::new();
                frames.run(events, |ui| {
                    actions = show(
                        ui.ctx(),
                        &p,
                        &icons,
                        &mut world,
                        st,
                        dual.as_deref_mut(),
                        &mut prefs,
                        &mut true,
                        false,
                        &images,
                        &Default::default(),
                        &Default::default(),
                        &scripts,
                        classic,
                    );
                });
                actions
            };
            for _ in 0..3 {
                frame(&mut st, None, Vec::new());
            }
            assert!(!st.dual_layout, "classic={classic}");
            let pos = ctx
                .data(|d| d.get_temp::<egui::Rect>(button_id))
                .expect("the main window draws the button")
                .center();
            let mut asked = false;
            for pressed in [true, false] {
                let events = vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ];
                asked |= frame(&mut st, None, events).iter().any(|a| matches!(a, InvAction::DualPanel));
            }
            asked |= frame(&mut st, None, Vec::new()).iter().any(|a| matches!(a, InvAction::DualPanel));
            assert!(asked, "classic={classic}: the click asks for the layout");
            let actions = frame(&mut st, Some(&mut dual), Vec::new());
            assert!(st.dual_layout, "classic={classic}: lit in the layout");
            assert!(
                !actions.iter().any(|a| matches!(a, InvAction::DualPanel)),
                "classic={classic}: asked once"
            );
            assert!(!dual.is_main(), "classic={classic}: the right pane has no button");
        }
    }

    /// #4735: "Show in a new window" and "Open in a new window" open their
    /// own windows, one per folder each, as the Legacy Viewer's
    /// fs_partial_inventory and LLPanelMainInventory::newFolderWindow; only
    /// the single folder window has "Open", which goes into the folder.
    #[test]
    fn show_and_open_in_a_new_window_open_their_own_window_once_per_folder() {
        use crate::ui::widgets::elide_tests::Frames;
        let (outfits, sub) = (Uuid::from_u128(8000), Uuid::from_u128(8001));
        for classic in [false, true] {
            let mut frames = Frames::new();
            let ctx = frames.ctx.clone();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let icons = Icons::load(&ctx, None);
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            crate::world::inventory::demo::seed(&mut world.inventory, crate::demo::DEMO_AGENT);
            assert!(world.inventory.folders.contains_key(&outfits) && world.inventory.folders.contains_key(&sub));
            let mut st = InventoryUi::default();
            let mut prefs = InventoryPreferences::default();
            let images = Default::default();
            let scripts = Default::default();
            let mut frame = |st: &mut InventoryUi| {
                frames.run(Vec::new(), |ui| {
                    show(
                        ui.ctx(),
                        &p,
                        &icons,
                        &mut world,
                        st,
                        None,
                        &mut prefs,
                        &mut true,
                        false,
                        &images,
                        &Default::default(),
                        &Default::default(),
                        &scripts,
                        classic,
                    );
                })
            };
            st.open_folder_window(outfits);
            st.open_single_folder_window(outfits);
            frame(&mut st);
            st.open_folder_window(outfits);
            st.open_single_folder_window(outfits);
            frame(&mut st);
            frame(&mut st);
            let kinds: Vec<_> = st.windows.iter().map(shown_folder).collect();
            assert_eq!(kinds, [Some((false, outfits)), Some((true, outfits))], "classic={classic}");
            assert!(st.windows.iter().all(|w| w.open && !w.state.fresh));
            let (tree, single) = (&st.windows[0].state, &st.windows[1].state);
            if classic {
                // the Legacy style lists the single folder flat, the tree not
                assert!(single.lists_flat() && !tree.lists_flat());
            } else {
                // Aurora's windows keep to their scope: the second is the
                // whole inventory
                assert!(tree.scope == outfits && single.scope.is_nil());
            }
            // Elsewhere in the single folder window the same folder opens a
            // new window: the first one moved on.
            st.windows[1].state.browse = sub;
            st.open_single_folder_window(outfits);
            frame(&mut st);
            frame(&mut st);
            assert_eq!(st.windows.len(), 3, "classic={classic}");
            // RLVa off: nothing closes them; @showinv closes the single
            // folder windows (inventory floaters), not the tree.
            frame(&mut st);
            assert!(st.windows.iter().all(|w| w.open));
            st.close_showinv_windows();
            frame(&mut st);
            let kinds: Vec<_> = st.windows.iter().map(shown_folder).collect();
            assert_eq!(kinds, [Some((false, outfits))], "classic={classic}: @showinv");
        }
    }

    /// A single folder window opened from a narrow window keeps the width it
    /// opens at: narrower than its row of buttons, it would jump wider on the
    /// next frame (#6210).
    #[test]
    fn a_narrow_single_folder_window_keeps_its_width() {
        use crate::ui::widgets::elide_tests::Frames;

        let mut frames = Frames::new();
        let ctx = frames.ctx.clone();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let icons = Icons::load(&ctx, None);
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        crate::world::inventory::demo::seed(&mut world.inventory, crate::demo::DEMO_AGENT);
        let mut st = InventoryUi::default();
        let mut prefs = InventoryPreferences::default();
        let images = Default::default();
        let scripts = Default::default();
        let mut frame = |st: &mut InventoryUi| {
            frames.run(Vec::new(), |ui| {
                show(
                    ui.ctx(),
                    &p,
                    &icons,
                    &mut world,
                    st,
                    None,
                    &mut prefs,
                    &mut true,
                    false,
                    &images,
                    &Default::default(),
                    &Default::default(),
                    &scripts,
                    false,
                );
            });
        };
        for _ in 0..3 {
            frame(&mut st);
        }

        st.open_single_folder_window(Uuid::from_u128(8000));
        let window = st.windows.last().expect("the single folder window");
        assert!(window.state.spawn_compact, "opened from the narrow window");
        let id = egui::Id::unique(floater_id(window.id).as_str());
        for _ in 0..3 {
            frame(&mut st);
        }
        let asked = single_window_size(false, true).x;
        let drawn = ctx.memory(|memory| memory.area_rect(id)).expect("the window is drawn").width();
        assert!((drawn - asked).abs() < 1.0, "it opens at {asked} and grows to {drawn}");
    }

    /// #1090: the main window's button opens the additional window on the
    /// whole inventory and stays lit while it shows; that window has neither
    /// the button nor the Received tab; a second click closes it and forgets
    /// its search.
    #[test]
    fn the_main_window_toggles_one_additional_inventory_window() {
        use crate::ui::widgets::elide_tests::Frames;
        let button_id = egui::Id::unique("inventory_additional_button");
        for classic in [false, true] {
            let mut frames = Frames::new();
            let ctx = frames.ctx.clone();
            let theme = crate::theme::Theme::default();
            theme.apply(&ctx, 1.0);
            let p = theme.palette();
            let icons = Icons::load(&ctx, None);
            let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
            crate::world::appearance::seed_demo(&mut world.inventory, crate::demo::DEMO_AGENT);
            let mut st = InventoryUi::default();
            let mut prefs = InventoryPreferences::default();
            let images = Default::default();
            let scripts = Default::default();
            let mut frame = |st: &mut InventoryUi, mut open: bool, events: Vec<egui::Event>| {
                frames.run(events, |ui| {
                    show(
                        ui.ctx(),
                        &p,
                        &icons,
                        &mut world,
                        st,
                        None,
                        &mut prefs,
                        &mut open,
                        false,
                        &images,
                        &Default::default(),
                        &Default::default(),
                        &scripts,
                        classic,
                    );
                })
            };
            let click = |ctx: &egui::Context| {
                let pos = ctx
                    .data(|d| d.get_temp::<egui::Rect>(button_id))
                    .expect("the main window draws the button")
                    .center();
                [true, false].map(|pressed| {
                    vec![
                        egui::Event::PointerMoved(pos),
                        egui::Event::PointerButton {
                            pos,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ]
                })
            };
            for _ in 0..3 {
                frame(&mut st, true, Vec::new());
            }
            assert!(!st.additional_open(), "classic={classic}");
            for events in click(&ctx) {
                frame(&mut st, true, events);
            }
            for _ in 0..2 {
                frame(&mut st, true, Vec::new());
            }
            assert!(st.additional_open(), "classic={classic}: the click opens it");
            let [w] = st.windows.as_slice() else {
                panic!("classic={classic}: one window")
            };
            assert!(w.additional && w.root.is_nil() && w.state.ui_id == ADDITIONAL_WINDOW);
            assert!(w.state.scope.is_nil(), "classic={classic}: the whole inventory");

            // Alone on screen, the additional window shows its tabs but no
            // Received tab, and has no button of its own.
            ctx.data_mut(|d| d.remove::<egui::Rect>(button_id));
            let texts = frame(&mut st, false, Vec::new());
            let received = if classic {
                aurora_i18n::tr!("ui-inventory-received-purchases")
            } else {
                aurora_i18n::tr!("inventory-tab-received")
            };
            let all = if classic {
                aurora_i18n::tr!("common-inventory")
            } else {
                aurora_i18n::tr!("inventory-tab-all")
            };
            assert!(texts.iter().any(|t| t.source == all), "classic={classic}: its tabs");
            assert!(!texts.iter().any(|t| t.source == received), "classic={classic}: no Received tab");
            assert!(
                ctx.data(|d| d.get_temp::<egui::Rect>(button_id)).is_none(),
                "classic={classic}: no button"
            );

            // The lit button closes it; once reopened it starts afresh.
            st.windows[0].state.search = "shirt".into();
            for _ in 0..2 {
                frame(&mut st, true, Vec::new());
            }
            for events in click(&ctx) {
                frame(&mut st, true, events);
            }
            frame(&mut st, true, Vec::new());
            assert!(!st.additional_open(), "classic={classic}: the second click closes it");
            assert!(st.windows.is_empty(), "classic={classic}: dropped once closed");
            for events in click(&ctx) {
                frame(&mut st, true, events);
            }
            frame(&mut st, true, Vec::new());
            assert!(st.additional_open());
            assert!(st.windows[0].state.search.is_empty(), "classic={classic}: a fresh window");
            st.close_showinv_windows();
            frame(&mut st, true, Vec::new());
            assert!(!st.additional_open(), "classic={classic}: @showinv closes it");
        }
    }

    #[test]
    fn outfit_menu_loads_missing_links_without_opening_appearance() {
        use crate::world::appearance as model;
        let agent = crate::demo::DEMO_AGENT;
        let outfit = Uuid::from_u128(704);
        let mut inv = Inventory::default();
        model::seed_demo(&mut inv, agent);
        let original = inv.items.remove(&Uuid::from_u128(723)).expect("saved outfit's spare attachment");
        let links: Vec<_> = inv.folders[&outfit].items.iter().filter_map(|id| inv.items.remove(id)).collect();
        let folder = inv.folders.get_mut(&outfit).expect("outfit");
        folder.items.clear();
        folder.state = FetchState::Unknown;
        let ctx = egui::Context::default();
        let theme = crate::theme::Theme::default();
        theme.apply(&ctx, 1.0);
        let p = theme.palette();
        let mut st = InventoryUi::default();
        let mut prefs = InventoryPreferences::default();
        let mut appearance = super::super::appearance::AppearanceUi::default();
        let facts = Facts {
            agent,
            ..Default::default()
        };
        let mut frame = |inv: &Inventory, events| {
            let mut actions = Vec::new();
            let output = headless_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1200.0))),
                    events,
                    ..Default::default()
                },
                |ui| context::show(ui, &p, inv, outfit, &mut st, &mut prefs, &facts, &mut actions),
            ));
            (output, actions)
        };
        let mut pos = egui::Pos2::ZERO;
        for _ in 0..3 {
            let (output, actions) = frame(&inv, Vec::new());
            assert!(actions.iter().any(|a| matches!(a, InvAction::PrepareOutfit(id) if *id == outfit)));
            for shape in output.shapes {
                if let egui::epaint::Shape::Text(text) = shape.shape
                    && text.galley.text() == aurora_i18n::tr!("ui-inventory-context-replace-current-outfit")
                {
                    pos = text.pos + text.galley.size() * 0.5;
                }
            }
        }
        assert_ne!(pos, egui::Pos2::ZERO, "replace entry is drawn");
        let click = |pressed| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]
        };
        frame(&inv, click(true));
        let (_, actions) = frame(&inv, click(false));
        assert!(
            !actions.iter().any(|a| matches!(a, InvAction::Appearance(_))),
            "incomplete replacement stays disabled"
        );
        assert!(appearance.prepare_contents(&mut inv, agent, outfit).is_empty());
        assert!(inv.queue.contains(&(outfit, false)), "the menu fetches the cold folder first");
        inv.apply(vec![aurora_net::inventory::FolderContents {
            folder_id: outfit,
            owner_id: agent,
            version: 2,
            folders: Vec::new(),
            items: links,
        }]);
        let (_, actions) = frame(&inv, Vec::new());
        assert!(actions.iter().any(|a| matches!(a, InvAction::PrepareOutfit(id) if *id == outfit)));
        let commands = appearance.prepare_contents(&mut inv, agent, outfit);
        assert!(matches!(commands.as_slice(), [aurora_net::NetCommand::FetchItems { items, owner }]
            if items == &[original.id] && *owner == agent));
        assert!(
            appearance.prepare_contents(&mut inv, agent, outfit).is_empty(),
            "no request per frame"
        );
        inv.add_items(vec![original]);
        frame(&inv, Vec::new());
        frame(&inv, click(true));
        let (_, actions) = frame(&inv, click(false));
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, InvAction::Appearance(model::Action::WearContents {
            folder,
            mode: model::WearMode::ReplaceOutfit,
        }) if *folder == outfit)),
            "replacement unlocks when the original arrives"
        );
        assert!(!actions.iter().any(|a| matches!(a, InvAction::PrepareOutfit(_))));
        model::plan(
            &inv,
            model::Action::WearContents {
                folder: outfit,
                mode: model::WearMode::ReplaceOutfit,
            },
            &Default::default(),
        )
        .expect("replacement can be planned without opening Appearance");
    }

    /// "Show in inventory" of a rezzed object: the ItemID first, else an
    /// exact name stem and creator, else nothing in its place.
    #[test]
    fn rezzed_origin_prefers_the_item_id_then_an_exact_name() {
        use aurora_net::inventory::InvItem;
        let id = Uuid::from_u128;
        let (me, other) = (id(100), id(101));
        let object = |n: u128, name: &str, creator| InvItem {
            id: id(n),
            name: name.into(),
            asset_type: 6,
            inv_type: 6,
            creator,
            ..Default::default()
        };
        let mut inv = Inventory::default();
        for it in [
            object(1, "Chair", me),
            object(2, "Armchair", me),
            object(3, "Chair cushion", me),
            object(4, "Table v2", me),
            object(5, "Table 3", me),
            object(6, "Lamp", other),
            InvItem {
                asset_type: 24,
                ..object(7, "Chair", me)
            },
            InvItem {
                inv_type: 0,
                asset_type: 0,
                ..object(8, "Lamp", me)
            },
        ] {
            inv.items.insert(it.id, it);
        }
        // the exact item, whatever its name now
        assert_eq!(rezzed_origin(&inv, id(2), "Renamed", me), RezzedOrigin::Item(id(2)));
        // an ItemID inventory no longer holds (no copy): the name decides,
        // and "Chair" is neither "Armchair", "Chair cushion" nor a link
        assert_eq!(rezzed_origin(&inv, id(99), "Chair", me), RezzedOrigin::Item(id(1)));
        assert_eq!(rezzed_origin(&inv, Uuid::nil(), "chair", Uuid::nil()), RezzedOrigin::Item(id(1)));
        // versions of one object are the same stem
        assert_eq!(
            rezzed_origin(&inv, Uuid::nil(), "Table 1", me),
            RezzedOrigin::Items(vec![id(4), id(5)])
        );
        // the creator, when known, must match; a texture is not an object
        assert_eq!(rezzed_origin(&inv, Uuid::nil(), "Lamp", me), RezzedOrigin::None);
        assert_eq!(rezzed_origin(&inv, Uuid::nil(), "Lamp", other), RezzedOrigin::Item(id(6)));
        assert_eq!(rezzed_origin(&inv, Uuid::nil(), "Sofa", me), RezzedOrigin::None);
        assert_eq!(rezzed_origin(&inv, Uuid::nil(), "  ", me), RezzedOrigin::None);
    }

    #[test]
    fn inventory_shortcuts_follow_target_metadata_and_handle_broken_chains() {
        use aurora_net::inventory::InvItem;
        let p = crate::theme::Theme::default().palette();
        let mut inv = Inventory::default();
        let id = Uuid::from_u128;
        let link = InvItem {
            id: id(2),
            asset_type: 24,
            asset_id: id(1),
            flags: u32::MAX,
            ..Default::default()
        };
        inv.items.insert(link.id, link.clone());
        let snapshot_link = InvItem {
            inv_type: 15,
            ..link.clone()
        };
        assert_eq!(inventory_item_icon(&inv, &snapshot_link, &p), ("Inv_LinkItem", p.muted));
        assert_eq!(inventory_item_icon(&inv, &link, &p), ("Inv_LinkItem", p.muted));
        let mut types = vec![
            (0, 0, 0),
            (0, 15, 0),
            (1, 1, 0),
            (2, 2, 0),
            (3, 3, 0),
            (6, 6, 0),
            (6, 6, OBJECT_HAS_MULTIPLE_ITEMS),
            (7, 7, 0),
            (10, 10, 0),
            (20, 19, 0),
            (21, 20, 0),
            (49, 22, 0),
            (56, 25, 0),
            (57, 26, 0),
            (5, 18, 255),
            (99, 99, 0),
        ];
        types.extend((0..=16).map(|kind| (if kind < 4 { 13 } else { 5 }, 18, kind)));
        for (asset_type, inv_type, flags) in types {
            let target = InvItem {
                id: id(1),
                asset_type,
                inv_type,
                flags,
                ..Default::default()
            };
            inv.items.insert(target.id, target.clone());
            let (name, tint) = inventory_item_icon(&inv, &link, &p);
            assert_eq!(name, format!("{}_Link", item_icon(asset_type, inv_type, flags)));
            assert_eq!(tint, item_icon_color(asset_type, inv_type, &p));
            assert_eq!(
                inventory_item_icon(&inv, &target, &p),
                (item_icon(asset_type, inv_type, flags), tint)
            );
        }
        inv.items.insert(
            id(1),
            InvItem {
                id: id(1),
                asset_type: 24,
                asset_id: id(3),
                ..Default::default()
            },
        );
        inv.items.insert(
            id(3),
            InvItem {
                id: id(3),
                asset_type: 13,
                flags: 1,
                ..Default::default()
            },
        );
        assert_eq!(inventory_item_icon(&inv, &link, &p), ("Inv_Skin_Link", p.violet_light));
        inv.items.get_mut(&id(3)).expect("target").asset_type = 24;
        inv.items.get_mut(&id(3)).expect("target").asset_id = link.id;
        assert_eq!(inventory_item_icon(&inv, &link, &p), ("Inv_LinkItem", p.muted));
        inv.items.remove(&id(1));
        inv.created_folders(vec![aurora_net::inventory::InvFolder {
            id: id(1),
            type_default: -1,
            ..Default::default()
        }]);
        let folder_link = InvItem { asset_type: 25, ..link };
        inv.items.insert(folder_link.id, folder_link.clone());
        assert_eq!(
            inventory_item_icon(&inv, &folder_link, &p),
            ("Inv_FolderClosed_Link", p.violet_light)
        );
        inv.folders.remove(&id(1));
        assert_eq!(inventory_item_icon(&inv, &folder_link, &p), ("Inv_LinkFolder", p.muted));
    }

    #[test]
    fn object_group_icons_follow_item_flags_without_changing_other_types() {
        assert_eq!(item_icon(6, 6, 0), "Inv_Object");
        assert_eq!(item_icon(6, 6, OBJECT_HAS_MULTIPLE_ITEMS | 0x100), "Inv_Object_Multi");
        assert_eq!(item_icon(6, 6, 0x100), "Inv_Object");
        assert_eq!(item_icon(0, 0, OBJECT_HAS_MULTIPLE_ITEMS), "Inv_Texture");
        assert_eq!(item_icon(0, 15, 0), "Inv_Snapshot");
        assert_eq!(item_icon(24, 24, OBJECT_HAS_MULTIPLE_ITEMS), "Inv_LinkItem");
    }

    #[test]
    fn settings_icons_follow_the_settings_type_of_their_flags() {
        assert_eq!(item_icon(56, 25, 0), "Inv_SettingsSky");
        assert_eq!(item_icon(56, 25, 1), "Inv_SettingsWater");
        assert_eq!(item_icon(56, 25, 2), "Inv_SettingsDay");
        // ST_INVALID and unknown kinds keep the generic icon
        assert_eq!(item_icon(56, 25, 255), "Inv_Settings");
        assert_eq!(item_icon(56, 25, 7), "Inv_Settings");
        // only the low byte is the kind
        assert_eq!(item_icon(56, 25, 0x100 | 1), "Inv_SettingsWater");
        // and each has its own embedded icon and link icon
        for name in ["Inv_SettingsSky", "Inv_SettingsWater", "Inv_SettingsDay", "Inv_Settings"] {
            assert!(super::super::icons::embedded(name), "{name}");
            assert_ne!(super::super::icons::inventory_link_name(name), "Inv_LinkItem", "{name}");
        }
    }

    #[test]
    fn system_folder_icons_follow_their_type_and_keep_trash_and_suitcase() {
        use tree::folder_icon;
        assert_eq!(folder_icon(0, false), "Inv_TexturesClosed");
        assert_eq!(folder_icon(0, true), "Inv_TexturesOpen");
        assert_eq!(folder_icon(46, false), "Inv_CurrentOutfitClosed");
        assert_eq!(folder_icon(48, true), "Inv_LookFolderOpen");
        assert_eq!(folder_icon(53, false), "Inv_MarketplaceClosed");
        assert_eq!(folder_icon(54, false), "Inv_StockFolderClosed");
        assert_eq!(folder_icon(55, true), "Inv_VersionFolderOpen");
        assert_eq!(folder_icon(14, true), "Inv_TrashClosed");
        assert_eq!(folder_icon(100, false), "Inv_SuitcaseClosed");
        assert_eq!(folder_icon(100, true), "Inv_SuitcaseOpen");
        assert_eq!(folder_icon(-1, false), "Inv_FolderClosed");
        assert_eq!(folder_icon(8, true), "Inv_FolderOpen");
        for folder_type in -1..=100 {
            for open in [false, true] {
                let name = folder_icon(folder_type, open);
                assert!(super::super::icons::embedded(name), "{folder_type}: {name}");
                if folder_type != 14 {
                    assert!(
                        category::is_folder_icon(name) || name.starts_with("Inv_Suitcase"),
                        "{name} is drawn as a folder"
                    );
                }
            }
            // a link to the folder keeps its symbol (My Suitcase has no link
            // icon yet, as before)
            if folder_type == 100 {
                continue;
            }
            let link = super::super::icons::inventory_link_name(folder_icon(folder_type, false));
            assert!(link.ends_with("_Link"), "{folder_type}: {link}");
        }
    }

    #[test]
    fn item_icon_colors_group_types_by_family() {
        let p = crate::theme::Theme::default().palette();
        assert_eq!(item_icon_color(6, 6, &p), p.amber);
        assert_eq!(item_icon_color(5, 18, &p), p.rose);
        assert_eq!(item_icon_color(13, 18, &p), p.violet_light);
        assert_eq!(item_icon_color(21, 20, &p), p.teal);
        // A snapshot is a texture whatever its asset type says.
        assert_eq!(item_icon_color(0, 15, &p), p.indigo_light);
        assert_eq!(item_icon_color(24, 24, &p), p.muted);
        assert_eq!(item_icon_color(10, 10, &p), p.teal);
    }

    #[test]
    fn worn_labels_follow_actual_points_and_inventory_links() {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        world.agent_id = crate::demo::DEMO_AGENT;
        crate::world::inventory::demo::seed(&mut world.inventory, world.agent_id);
        world.objects.upsert(1, crate::demo::action_avatar(false));
        let attach = |item: u128, point| {
            let mut object = crate::demo::hud::object(point, false);
            object.full_id = Uuid::from_u128(item);
            object.name_values = format!("AttachItemID STRING RW SV {}", object.full_id);
            object
        };
        let object = Uuid::from_u128(8100);
        let link = Uuid::from_u128(8113);
        let hud = Uuid::from_u128(8110);
        let unknown = Uuid::from_u128(8109);
        world.objects.upsert(1, attach(8100, 6));
        world.objects.upsert(1, attach(8110, 32));
        world.objects.upsert(1, attach(8109, 250));
        let facts = Facts::from_world(&world, false);
        let light = Facts::permissions_only(&world, false);
        assert_eq!(light.worn, facts.worn);
        assert_eq!(light.worn, facts.worn_labels.keys().copied().collect::<HashSet<_>>());
        assert!(light.worn.contains(&Uuid::from_u128(714)), "COF clothing remains worn");
        assert!(!light.worn.contains(&Uuid::from_u128(717)), "COF alone does not attach an object");
        assert_eq!(
            facts.worn_label(&world.inventory, object),
            Some(
                aurora_i18n::tr!(
                    "ui-appearance-items-worn-on",
                    value0 = "",
                    name = aurora_i18n::tr!("ui-appearance-items-right-hand")
                )
                .as_str()
            )
        );
        assert_eq!(
            facts.worn_label(&world.inventory, link),
            Some(
                aurora_i18n::tr!(
                    "ui-appearance-items-worn-on",
                    value0 = "",
                    name = aurora_i18n::tr!("ui-appearance-items-right-hand")
                )
                .as_str()
            )
        );
        assert_eq!(
            facts.worn_label(&world.inventory, hud),
            Some(
                aurora_i18n::tr!(
                    "ui-appearance-items-worn-on",
                    value0 = "HUD : ",
                    name = aurora_i18n::tr!("ui-appearance-items-top-right")
                )
                .as_str()
            )
        );
        assert_eq!(
            facts.worn_label(&world.inventory, unknown),
            Some(
                aurora_i18n::tr!(
                    "ui-appearance-items-worn-on",
                    value0 = "",
                    name = aurora_i18n::tr!("attachment-point", point = 250)
                )
                .as_str()
            )
        );
        assert_eq!(
            facts.worn_label(&world.inventory, Uuid::from_u128(714)),
            Some(aurora_i18n::tr!("common-worn"))
        );
        assert_eq!(
            facts.worn_label(&world.inventory, Uuid::from_u128(717)),
            None,
            "COF alone does not attach an object"
        );
        let idx = world.objects.index_of_uuid(&object).expect("attached object");
        world.objects.get_mut(idx).expect("attached object").state = 5_u8.rotate_left(4);
        let facts = Facts::from_world(&world, false);
        assert_eq!(
            facts.worn_label(&world.inventory, link),
            Some(
                aurora_i18n::tr!(
                    "ui-appearance-items-worn-on",
                    value0 = "",
                    name = aurora_i18n::tr!("ui-appearance-items-left-hand-2")
                )
                .as_str()
            )
        );
        world.objects.remove_idx(idx);
        let facts = Facts::from_world(&world, false);
        assert_eq!(facts.worn_label(&world.inventory, object), None);
        assert_eq!(facts.worn_label(&world.inventory, link), None);
    }

    pub(super) fn view_inventory(large: bool) -> Inventory {
        let mut inv = Inventory {
            root: Uuid::from_u128(1),
            ..Default::default()
        };
        inv.folders.insert(
            inv.root,
            crate::world::inventory::Folder {
                info: aurora_net::inventory::InvFolder {
                    id: inv.root,
                    name: aurora_i18n::tr!("common-my-inventory").into(),
                    type_default: 8,
                    ..Default::default()
                },
                children: vec![],
                items: vec![],
                state: FetchState::Fetched,
                library: false,
            },
        );
        let agent = Uuid::from_u128(2);
        crate::world::inventory::demo::seed(&mut inv, agent);
        crate::world::inventory::demo::seed_view(&mut inv, agent, large);
        inv
    }

    #[test]
    fn long_names_allow_narrowing_the_inventory_and_folder_windows() {
        for (folder_window, tab, filtered) in [
            (false, 0, false),
            (false, 0, true),
            (false, 2, false),
            (false, 3, false),
            (true, 0, false),
            (true, 0, true),
        ] {
            let ctx = egui::Context::default();
            let mut inv = view_inventory(false);
            let agent = Uuid::from_u128(2);
            crate::world::inventory::demo::seed_long_names(&mut inv);
            let facts = Facts {
                agent,
                worn: inv.items.keys().copied().collect(),
                worn_labels: Default::default(),
                worn_at: Default::default(),
                points: vec![],
                appearance_busy: false,
                active_gestures: Default::default(),
                touchable: Default::default(),
                names: Default::default(),
                ..Default::default()
            };
            let palette = crate::theme::Theme::default().palette();
            let mut prefs = InventoryPreferences::default();
            let mut st = InventoryUi {
                tab,
                expand_all: Some(true),
                search: if filtered { "JEANS_SUBSTANCE".into() } else { String::new() },
                ..Default::default()
            };
            let mut frame = 0;
            let mut run = |events| {
                frame += 1;
                st.visible.clear();
                headless_output(ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0))),
                        time: Some(frame as f64 / 60.0),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        super::super::widgets::Floater::new(
                            "narrow_inventory",
                            aurora_i18n::tr!("common-inventory"),
                            egui::pos2(100.0, 56.0),
                            Vec2::new(600.0, 550.0),
                        )
                        .silent()
                        .show(ui.ctx(), &palette, &mut true, |ui| {
                            if folder_window {
                                folder_window_contents(
                                    ui,
                                    &palette,
                                    &Icons::default(),
                                    &mut inv,
                                    Uuid::from_u128(8000),
                                    &mut st,
                                    &mut prefs,
                                    &facts,
                                    &mut vec![],
                                );
                            } else {
                                inventory_contents(ui, &palette, &Icons::default(), &mut inv, &mut st, &mut prefs, &facts, &mut vec![]);
                            }
                        });
                    },
                ));
                ctx.memory(|memory| memory.area_rect(egui::Id::unique("narrow_inventory")).unwrap())
            };
            let mut rect = run(vec![]);
            for _ in 0..8 {
                rect = run(vec![]);
            }
            let original_height = rect.height();
            let start = rect.right_center();
            let target = egui::pos2(rect.left() + 234.0, start.y);
            run(vec![egui::Event::PointerMoved(start)]);
            run(vec![egui::Event::PointerButton {
                pos: start,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            }]);
            run(vec![egui::Event::PointerMoved(target)]);
            for _ in 0..5 {
                run(vec![]);
            }
            run(vec![egui::Event::PointerButton {
                pos: target,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }]);
            for _ in 0..30 {
                rect = run(vec![]);
            }
            assert!(
                rect.width() <= 250.0,
                "folder={folder_window}, tab={tab}, filtered={filtered}: {rect:?}"
            );
            assert!(
                rect.height() <= original_height + 1.0,
                "narrowing must not make the window grow vertically"
            );
        }
    }

    #[test]
    fn filtered_horizontal_scroll_reaches_long_names_and_keeps_its_range_offscreen() {
        let ctx = egui::Context::default();
        let mut inv = view_inventory(true);
        let agent = Uuid::from_u128(2);
        inv.items.get_mut(&Uuid::from_u128(10000)).unwrap().name = format!(
            "{}with a very long name to check horizontal scrolling. ",
            aurora_i18n::tr!("world-inventory-demo-item", n = "")
        )
        .repeat(4);
        inv.generation += 1;
        let facts = Facts {
            agent,
            worn: HashSet::new(),
            worn_labels: Default::default(),
            worn_at: Default::default(),
            points: vec![],
            appearance_busy: false,
            active_gestures: Default::default(),
            touchable: Default::default(),
            names: Default::default(),
            ..Default::default()
        };
        let mut prefs = InventoryPreferences::default();
        let mut st = InventoryUi {
            search: aurora_i18n::tr!("world-inventory-demo-item", n = "").trim().into(),
            ..Default::default()
        };
        st.view
            .search(&inv, inv.root, &st.search, &prefs, &st.filters, 0, None, &facts, agent, view::now());
        prepare_result_tree(&mut st, &inv, inv.root);
        let mut run = || {
            st.visible.clear();
            let mut scroll = None;
            headless_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(260.0, 200.0))),
                    ..Default::default()
                },
                |ui| {
                    scroll = Some(search_scroll(
                        ui,
                        &crate::theme::Theme::default().palette(),
                        &Icons::default(),
                        &mut inv,
                        &mut st,
                        &mut prefs,
                        &facts,
                        &mut vec![],
                        180.0,
                    ));
                },
            ));
            assert!(st.visible.len() < 20, "horizontal scrolling preserves virtual drawing");
            scroll.unwrap()
        };
        let first = run();
        assert!(first.content_size.x > first.inner_rect.width() * 2.0);
        crate::ui::widgets::scroll_offset::set(&ctx, first.id, egui::vec2(100_000.0, 100_000.0));
        let _ = run();
        let last = run();
        assert!(last.state.unclamped_offset().x > 200.0, "the end of the long label is reachable");
        assert!(
            (last.content_size.x - first.content_size.x).abs() < 1.0,
            "the horizontal range survives virtual scrolling"
        );
        assert!(
            last.state.unclamped_offset().y > 10_000.0,
            "the last results are reachable vertically"
        );
    }

    #[test]
    fn revealing_a_long_name_keeps_the_folder_carets_in_view() {
        let ctx = egui::Context::default();
        let mut inv = view_inventory(false);
        let agent = Uuid::from_u128(2);
        crate::world::inventory::demo::seed_long_names(&mut inv);
        let facts = Facts {
            agent,
            worn: HashSet::new(),
            worn_labels: Default::default(),
            worn_at: Default::default(),
            points: vec![],
            appearance_busy: false,
            active_gestures: Default::default(),
            touchable: Default::default(),
            names: Default::default(),
            ..Default::default()
        };
        let mut prefs = InventoryPreferences::default();
        let mut st = InventoryUi::default();
        st.show_original(&inv, Uuid::from_u128(8100));
        for frame in 0..30 {
            let mut horizontal_offset = 0.0;
            headless_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(260.0, 200.0))),
                    time: Some(frame as f64 / 60.0),
                    ..Default::default()
                },
                |ui| {
                    let root = inv.root;
                    let scroll = rows::scroll(
                        ui,
                        &crate::theme::Theme::default().palette(),
                        &Icons::default(),
                        &mut inv,
                        &mut st,
                        &mut prefs,
                        &facts,
                        &mut vec![],
                        180.0,
                        root,
                        true,
                    );
                    assert!(
                        scroll.content_size.x > scroll.inner_rect.width(),
                        "frame {frame}: {:?}, {:?}",
                        scroll.content_size,
                        scroll.inner_rect
                    );
                    horizontal_offset = scroll.state.unclamped_offset().x;
                },
            ));
            assert!(
                horizontal_offset.abs() < 0.5,
                "revealing an item must not pan away from the folder controls"
            );
        }
        assert!(st.reveal.is_none(), "the selected item was revealed");
    }

    #[test]
    fn inventory_size_stays_stable_during_loading_filtering_and_tab_changes() {
        for window_size in [DEFAULT_SIZE, Vec2::new(680.0, 610.0), Vec2::new(1000.0, 700.0)] {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let mut inv = view_inventory(false);
            let agent = Uuid::from_u128(2);
            let loading = Uuid::from_u128(8001);
            inv.folders.get_mut(&loading).unwrap().state = FetchState::Unknown;
            let facts = Facts {
                agent,
                worn: inv.items.keys().copied().collect(),
                worn_labels: Default::default(),
                worn_at: Default::default(),
                points: vec![],
                appearance_busy: false,
                active_gestures: Default::default(),
                touchable: Default::default(),
                names: Default::default(),
                ..Default::default()
            };
            let palette = crate::theme::Theme::default().palette();
            let mut prefs = InventoryPreferences::default();
            let mut st = InventoryUi {
                selected: Some(Uuid::from_u128(8100)),
                selection: HashSet::from([Uuid::from_u128(8100)]),
                ..Default::default()
            };
            let mut initial_size = None;
            for frame in 0..240 {
                st.visible.clear();
                st.tab = [2, 3, 0, 2][frame / 60];
                st.filters.types = if st.tab == 0 && frame >= 150 { 1 << 6 } else { u32::MAX };
                if frame == 120 {
                    inv.folders.get_mut(&loading).unwrap().state = FetchState::Fetched;
                    inv.generation += 1;
                    st.fetch_poll = None;
                }
                if frame == 150 {
                    st.message = "Un message de statut très long. ".repeat(30);
                }
                if frame == 180 {
                    st.message.clear();
                }
                headless_output(ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1280.0, 900.0))),
                        time: Some(frame as f64 / 60.0),
                        ..Default::default()
                    },
                    |ui| {
                        let ctx = ui.ctx();
                        super::super::widgets::Floater::new(
                            "inventory",
                            aurora_i18n::tr!("common-inventory"),
                            egui::pos2(1280.0 - window_size.x - 20.0, 56.0),
                            window_size,
                        )
                        .compact_header()
                        .silent()
                        .show(ctx, &palette, &mut true, |ui| {
                            inventory_contents(ui, &palette, &Icons::default(), &mut inv, &mut st, &mut prefs, &facts, &mut vec![]);
                        });
                    },
                ));
                if st.tab == 0 && !st.filters.active() {
                    assert!(
                        st.visible.contains(&inv.root),
                        "the complete tree stays available at every window width"
                    );
                }
                let size = ctx.memory(|memory| memory.area_rect(egui::Id::unique("inventory")).unwrap().size());
                if frame == 8 {
                    assert!(
                        size.x <= window_size.x + 1.0 && size.y <= window_size.y + 1.0,
                        "initial layout exceeds requested size: {window_size:?} -> {size:?}"
                    );
                    initial_size = Some(size);
                }
                if let Some(initial) = initial_size {
                    assert!(size.y <= initial.y + 1.0, "window grew at frame {frame}: {initial:?} -> {size:?}");
                    assert!(
                        size.x <= initial.x + 1.0,
                        "window widened at frame {frame}: {initial:?} -> {size:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn search_selector_is_right_of_the_field_and_filters_share_the_toolbar() {
        let ctx = egui::Context::default();
        let palette = crate::theme::Theme::default().palette();
        let mut st = InventoryUi::default();
        let mut prefs = InventoryPreferences::default();
        let output = headless_output(ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(440.0, 220.0))),
                ..Default::default()
            },
            |ui| {
                controls::toolbar(ui, &palette, &mut st, &mut prefs);
                controls::search(ui, &palette, &Inventory::default(), &mut st, &mut prefs, "Rechercher ici");
            },
        ));
        let position = |label| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == label => Some(text.pos),
                    _ => None,
                })
                .expect(label)
        };
        let field = position("Rechercher ici");
        let selector = position(aurora_i18n::tr!("common-name"));
        assert!(selector.x > field.x);
        assert!((selector.y - field.y).abs() < 4.0);
        let filters = position(aurora_i18n::tr!("ui-inventory-controls-filters"));
        let preferences = position(aurora_i18n::tr!("common-preferences"));
        assert!((preferences.y - filters.y).abs() < 1.0);
        assert!(preferences.x > filters.x);
        let collapse = position(aurora_i18n::tr!("common-collapse"));
        let expand = position(aurora_i18n::tr!("common-expand"));
        assert!((collapse.y - filters.y).abs() < 1.0);
        assert!((expand.y - filters.y).abs() < 1.0);
        assert!(collapse.x > preferences.x && expand.x > collapse.x);
        assert!(field.y > filters.y);
    }

    #[test]
    fn clearing_search_reveals_the_selection_in_large_inventory_trees() {
        for folder_window in [false, true] {
            for keep_filter in [false, true] {
                for (target, keyboard) in [(100, false), (21, true)] {
                    let id = Uuid::from_u128;
                    let ctx = egui::Context::default();
                    crate::theme::Theme::default().apply(&ctx, 1.0);
                    let palette = crate::theme::Theme::default().palette();
                    let mut inv = Inventory {
                        root: id(1),
                        ..Default::default()
                    };
                    let mut folders: Vec<_> = [(1, 0, "Inventory"), (20, 1, "Z parent"), (21, 20, "Needle folder")]
                        .into_iter()
                        .map(|(n, parent, name)| aurora_net::inventory::InvFolder {
                            id: id(n),
                            parent: id(parent),
                            name: name.into(),
                            type_default: -1,
                            ..Default::default()
                        })
                        .collect();
                    folders.extend((1000..1200).map(|n| aurora_net::inventory::InvFolder {
                        id: id(n),
                        parent: inv.root,
                        name: format!("A folder {n}"),
                        type_default: -1,
                        ..Default::default()
                    }));
                    inv.created_folders(folders);
                    for folder in inv.folders.values_mut() {
                        folder.state = FetchState::Fetched;
                    }
                    let item = |n, parent, name| aurora_net::inventory::InvItem {
                        id: id(n),
                        parent: id(parent),
                        name,
                        asset_type: 6,
                        inv_type: 6,
                        ..Default::default()
                    };
                    let mut items: Vec<_> = (1000..1200).map(|n| item(n + 10000, n, format!("Filler {n}"))).collect();
                    items.push(item(100, 21, "Needle item".into()));
                    inv.add_items(items);
                    let mut st = InventoryUi {
                        search: "Needle".into(),
                        filters_initialized: true,
                        ..Default::default()
                    };
                    let mut prefs = InventoryPreferences::default();
                    if keep_filter {
                        st.filters.types = 1 << 6;
                    }
                    let mut field = egui::Rect::NOTHING;
                    let mut time = 0.0;
                    let mut frame = |st: &mut InventoryUi, events| {
                        time += 0.05;
                        st.visible.clear();
                        let output = headless_output(ctx.run_ui(
                            egui::RawInput {
                                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(440.0, 420.0))),
                                time: Some(time),
                                events,
                                ..Default::default()
                            },
                            |ui| {
                                if folder_window {
                                    folder_window_contents(
                                        ui,
                                        &palette,
                                        &Icons::default(),
                                        &mut inv,
                                        id(1),
                                        st,
                                        &mut prefs,
                                        &Facts::default(),
                                        &mut vec![],
                                    );
                                } else {
                                    inventory_contents(
                                        ui,
                                        &palette,
                                        &Icons::default(),
                                        &mut inv,
                                        st,
                                        &mut prefs,
                                        &Facts::default(),
                                        &mut vec![],
                                    );
                                }
                            },
                        ));
                        if let Some(rect) = output
                            .shapes
                            .iter()
                            .filter_map(|shape| match &shape.shape {
                                egui::Shape::Rect(rect) if rect.fill == palette.field && rect.rect.height() < 40.0 => Some(rect.rect),
                                _ => None,
                            })
                            .max_by(|a, b| a.width().total_cmp(&b.width()))
                        {
                            field = rect;
                        }
                        field
                    };
                    let pointer = |pos, pressed| {
                        vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: Default::default(),
                            },
                        ]
                    };
                    frame(&mut st, vec![]);
                    let field = frame(&mut st, vec![]);
                    assert!(st.visible.contains(&id(target)), "search exposes the target");
                    let row = ctx
                        .data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("inventory_drag_row", st.ui_id, id(target)))))
                        .expect("target row");
                    frame(&mut st, pointer(row.center(), true));
                    frame(&mut st, pointer(row.center(), false));
                    assert_eq!(st.selected, Some(id(target)));
                    if keyboard {
                        frame(&mut st, pointer(field.left_center() + Vec2::new(15.0, 0.0), true));
                        frame(&mut st, pointer(field.left_center() + Vec2::new(15.0, 0.0), false));
                        let key = |key, modifiers| egui::Event::Key {
                            key,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers,
                        };
                        frame(
                            &mut st,
                            vec![
                                key(egui::Key::A, egui::Modifiers::COMMAND),
                                key(egui::Key::Backspace, egui::Modifiers::NONE),
                            ],
                        );
                    } else {
                        let clear = field.right_center() - Vec2::new(14.0, 0.0);
                        frame(&mut st, pointer(clear, true));
                        frame(&mut st, pointer(clear, false));
                    }
                    for _ in 0..5 {
                        frame(&mut st, vec![]);
                    }
                    assert!(st.search.is_empty());
                    // the clear button takes the text alone, like the keys (#5494)
                    assert_eq!(st.filters.active(), keep_filter);
                    assert_eq!(st.selection, HashSet::from([id(target)]));
                    assert!(
                        st.visible.contains(&id(target)),
                        "the selected row is drawn after clearing ({folder_window}, {keep_filter}, {target})"
                    );
                    assert!(st.visible.len() < 20, "revealing keeps virtual drawing");
                    assert!(st.reveal.is_none(), "the reveal completes once");
                    if !st.result_view() {
                        assert!(st.plain.is_open(id(20)));
                    }
                    if !keep_filter && target == 21 {
                        assert!(!st.plain.is_open(id(21)), "a selected folder stays expandable");
                    }
                }
            }
        }
    }

    #[test]
    fn clearing_search_with_nothing_to_reveal_returns_the_list_to_its_place() {
        let id = Uuid::from_u128;
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let palette = crate::theme::Theme::default().palette();
        let mut inv = Inventory {
            root: id(1),
            ..Default::default()
        };
        let mut folders = vec![aurora_net::inventory::InvFolder {
            id: id(1),
            name: "Inventory".into(),
            type_default: -1,
            ..Default::default()
        }];
        folders.extend((1000..1200).map(|n| aurora_net::inventory::InvFolder {
            id: id(n),
            parent: inv.root,
            name: format!("A folder {n}"),
            type_default: -1,
            ..Default::default()
        }));
        inv.created_folders(folders);
        for folder in inv.folders.values_mut() {
            folder.state = FetchState::Fetched;
        }
        inv.add_items(vec![aurora_net::inventory::InvItem {
            id: id(100),
            parent: id(1150),
            name: "Needle item".into(),
            asset_type: 6,
            inv_type: 6,
            ..Default::default()
        }]);
        let mut st = InventoryUi {
            filters_initialized: true,
            ..Default::default()
        };
        let mut prefs = InventoryPreferences::default();
        let mut field = egui::Rect::NOTHING;
        let mut time = 0.0;
        let mut frame = |st: &mut InventoryUi, events| {
            time += 0.05;
            st.visible.clear();
            let output = headless_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(440.0, 420.0))),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    inventory_contents(
                        ui,
                        &palette,
                        &Icons::default(),
                        &mut inv,
                        st,
                        &mut prefs,
                        &Facts::default(),
                        &mut vec![],
                    );
                },
            ));
            if let Some(rect) = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.fill == palette.field && rect.rect.height() < 40.0 => Some(rect.rect),
                    _ => None,
                })
                .max_by(|a, b| a.width().total_cmp(&b.width()))
            {
                field = rect;
            }
            field
        };
        frame(&mut st, vec![]);
        frame(&mut st, vec![]);
        // Scroll the plain list well down, then search.
        let list = egui::pos2(220.0, 300.0);
        for _ in 0..4 {
            frame(
                &mut st,
                vec![
                    egui::Event::PointerMoved(list),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: egui::vec2(0.0, -600.0),
                        phase: egui::TouchPhase::Move,
                        source: egui::MouseWheelSource::Unknown,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
            );
        }
        for _ in 0..30 {
            frame(&mut st, vec![]);
        }
        let mut before = st.visible.clone();
        before.sort();
        assert!(!before.contains(&id(1000)), "the plain list is scrolled down: {before:?}");
        st.search = "Needle".into();
        for _ in 0..3 {
            frame(&mut st, vec![]);
        }
        assert!(st.visible.contains(&id(100)), "the search shows its one result");
        // Cleared with its × and nothing selected: no row to reveal.
        let clear = frame(&mut st, vec![]).right_center() - Vec2::new(14.0, 0.0);
        let click = |pressed| {
            vec![
                egui::Event::PointerMoved(clear),
                egui::Event::PointerButton {
                    pos: clear,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ]
        };
        frame(&mut st, click(true));
        frame(&mut st, click(false));
        for _ in 0..3 {
            frame(&mut st, vec![]);
        }
        assert!(st.search.is_empty() && st.selected.is_none());
        let mut after = st.visible.clone();
        after.sort();
        assert_eq!(after, before, "the plain list is back where it was before the search");
    }

    #[test]
    fn typing_and_clearing_keep_inventory_search_layout_stable() {
        for width in [234.0, 350.0, 440.0] {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            let palette = crate::theme::Theme::default().palette();
            let mut st = InventoryUi::default();
            let mut prefs = InventoryPreferences::default();
            let frame = |st: &mut InventoryUi, prefs: &mut InventoryPreferences, events| {
                headless_output(ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 240.0))),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        controls::toolbar(ui, &palette, st, prefs);
                        controls::search(ui, &palette, &Inventory::default(), st, prefs, "Chercher");
                        ui.label("below_controls");
                    },
                ))
            };
            let field_rect = |output: &egui::FullOutput| {
                output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Rect(rect) if rect.fill == palette.field => Some(rect.rect),
                        _ => None,
                    })
                    .max_by(|a, b| a.width().total_cmp(&b.width()))
                    .expect("search field")
            };
            let text_rect = |output: &egui::FullOutput, label: &str| {
                output
                    .shapes
                    .iter()
                    .find_map(|shape| match &shape.shape {
                        egui::Shape::Text(text) if text.galley.text() == label => {
                            Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                        }
                        _ => None,
                    })
                    .expect(label)
            };
            let pointer = |pos, pressed| {
                vec![
                    egui::Event::PointerMoved(pos),
                    egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]
            };
            let output = frame(&mut st, &mut prefs, vec![]);
            let field = field_rect(&output);
            let below = text_rect(&output, "below_controls");
            assert!((text_rect(&output, "Chercher").center().y - field.center().y).abs() < 1.0);
            let input_pos = field.left_center() + egui::vec2(12.0, 0.0);
            frame(&mut st, &mut prefs, pointer(input_pos, true));
            frame(&mut st, &mut prefs, pointer(input_pos, false));
            frame(&mut st, &mut prefs, vec![egui::Event::Text("fe".into())]);
            assert_eq!(st.search, "fe");
            let output = frame(&mut st, &mut prefs, vec![]);
            assert_eq!(field_rect(&output), field, "typing must not resize the field");
            assert_eq!(text_rect(&output, "below_controls"), below, "typing must not move following rows");
            assert!((text_rect(&output, "fe").center().y - field.center().y).abs() < 1.0);
            let focus = ctx.memory(|memory| memory.focused());
            st.filters.types = 1 << 6;
            frame(&mut st, &mut prefs, vec![]);
            let clear_pos = field.right_center() - egui::vec2(14.0, 0.0);
            frame(&mut st, &mut prefs, pointer(clear_pos, true));
            frame(&mut st, &mut prefs, pointer(clear_pos, false));
            // the text goes, the filter stays (#5494); a second press, the
            // field empty, clears the filter
            assert!(st.search.is_empty() && st.filters.active());
            frame(&mut st, &mut prefs, pointer(clear_pos, true));
            let output = frame(&mut st, &mut prefs, pointer(clear_pos, false));
            assert!(st.search.is_empty() && !st.filters.active());
            assert_eq!(
                ctx.memory(|memory| memory.focused()),
                focus,
                "clearing keeps the search ready for typing"
            );
            assert_eq!(field_rect(&output), field);
            assert_eq!(text_rect(&output, "below_controls"), below);

            st.search = "link-query".into();
            st.links_filter = Some(Uuid::from_u128(8100));
            st.saved_filters = Some(view::Filters {
                permissions: rules::COPY,
                ..Default::default()
            });
            frame(&mut st, &mut prefs, vec![]);
            frame(&mut st, &mut prefs, pointer(clear_pos, true));
            frame(&mut st, &mut prefs, pointer(clear_pos, false));
            assert!(st.links_filter.is_none());
            assert_eq!(
                st.filters.permissions,
                rules::COPY,
                "leaving linked mode restores the previous filters"
            );
            assert_eq!(st.search, "link-query");
        }
    }

    /// A long-time buyer's Received Items: the purchases arrive closed, one
    /// opened stays open, and only the rows in sight are drawn, even with
    /// everything expanded (the tab used to lay out its thousands of rows
    /// every frame, all open: ~17 ms of interface for 3,000 items).
    #[test]
    fn received_purchases_start_closed_and_only_rows_in_sight_are_drawn() {
        let ctx = egui::Context::default();
        let mut inv = view_inventory(false);
        let agent = Uuid::from_u128(2);
        crate::world::inventory::demo::seed_received_big(&mut inv, agent, 150, 20);
        let facts = Facts {
            agent,
            worn: Default::default(),
            worn_labels: Default::default(),
            worn_at: Default::default(),
            points: vec![],
            appearance_busy: false,
            active_gestures: Default::default(),
            touchable: Default::default(),
            names: Default::default(),
            ..Default::default()
        };
        let mut prefs = InventoryPreferences::default();
        let mut st = InventoryUi {
            tab: RECEIVED_TAB,
            ..Default::default()
        };
        let mut actions = vec![];
        let mut frame = |inv: &mut Inventory, st: &mut InventoryUi| {
            st.visible.clear();
            headless_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(440.0, 610.0))),
                    ..Default::default()
                },
                |ui| {
                    inventory_contents(
                        ui,
                        &crate::theme::Theme::default().palette(),
                        &Icons::default(),
                        inv,
                        st,
                        &mut prefs,
                        &facts,
                        &mut actions,
                    )
                },
            ));
        };
        assert!(st.received_badge.unseen(&inv) > 0);
        frame(&mut inv, &mut st);
        frame(&mut inv, &mut st);
        assert_eq!(st.received_badge.unseen(&inv), 0, "showing Received acknowledges its deliveries");
        let inbox = rules::system(&inv, 50).expect("Marketplace container");
        assert_eq!(st.result_tree.rows.len(), 1, "Marketplace starts as one closed folder");
        assert_eq!(st.result_tree.rows[0].id, inbox);
        st.result_tree.toggle(inbox, RECEIVED_TAB);
        frame(&mut inv, &mut st);
        frame(&mut inv, &mut st);
        // the demo purchase and the 150 big ones, all closed
        assert_eq!(st.result_tree.rows.len(), 152);
        assert!(st.result_tree.rows.iter().skip(1).all(|r| r.folder && !r.open));
        let first = Uuid::from_u128(8_400_000);
        st.result_tree.toggle(first, RECEIVED_TAB);
        frame(&mut inv, &mut st);
        frame(&mut inv, &mut st);
        assert_eq!(st.result_tree.rows.len(), 172, "the opened purchase stays open");
        st.expand_all = Some(true);
        frame(&mut inv, &mut st);
        frame(&mut inv, &mut st);
        assert!(st.result_tree.rows.len() > 3_100);
        assert!(st.visible.len() < 60, "{} rows drawn", st.visible.len());
    }

    /// Recent (#5606) starts like Received: a folder closes the first time
    /// it shows, a collapse or an expand survives a refresh, and a folder
    /// that arrives later (with items in it) starts closed too.
    #[test]
    fn recent_folders_start_closed_and_a_new_folder_stays_closed() {
        let ctx = egui::Context::default();
        let agent = Uuid::from_u128(2);
        let root = Uuid::from_u128(1);
        let gifts = Uuid::from_u128(10);
        let hat = Uuid::from_u128(11);
        let arrived = Uuid::from_u128(20);
        let shoes = Uuid::from_u128(21);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let mut inv = Inventory {
            root,
            owner: agent,
            ..Default::default()
        };
        let folder = |id, parent, name: &str| aurora_net::inventory::InvFolder {
            id,
            parent,
            name: name.into(),
            type_default: if parent.is_nil() { 8 } else { -1 },
            version: 1,
            ..Default::default()
        };
        let thing = |id, parent, name: &str| aurora_net::inventory::InvItem {
            id,
            parent,
            name: name.into(),
            asset_type: 6,
            inv_type: 6,
            created_at: now,
            owner: agent,
            creator: agent,
            ..Default::default()
        };
        inv.created_folders(vec![folder(root, Uuid::nil(), "Inventory"), folder(gifts, root, "Gifts")]);
        inv.add_items(vec![thing(hat, gifts, "Hat")]);
        let facts = Facts {
            agent,
            ..Default::default()
        };
        let mut prefs = InventoryPreferences {
            recent_hours: 48,
            ..Default::default()
        };
        let mut st = InventoryUi {
            tab: RECENT_TAB,
            ..Default::default()
        };
        let mut actions = vec![];
        let mut frame = |inv: &mut Inventory, st: &mut InventoryUi| {
            headless_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(440.0, 610.0))),
                    ..Default::default()
                },
                |ui| {
                    inventory_contents(
                        ui,
                        &crate::theme::Theme::default().palette(),
                        &Icons::default(),
                        inv,
                        st,
                        &mut prefs,
                        &facts,
                        &mut actions,
                    )
                },
            ));
        };
        let open = |st: &InventoryUi, id| st.result_tree.rows.iter().find(|row| row.id == id).map(|row| row.open);
        frame(&mut inv, &mut st);
        frame(&mut inv, &mut st);
        assert_eq!(open(&st, gifts), Some(false), "a Recent folder starts closed");
        assert!(!st.result_tree.order.contains(&hat), "its items stay hidden until it is opened");
        st.result_tree.toggle(gifts, RECENT_TAB);
        frame(&mut inv, &mut st);
        assert_eq!(open(&st, gifts), Some(true));
        assert!(st.result_tree.order.contains(&hat));
        inv.generation = inv.generation.wrapping_add(1);
        frame(&mut inv, &mut st);
        assert_eq!(open(&st, gifts), Some(true), "an expand survives a refresh");
        st.result_tree.toggle(gifts, RECENT_TAB);
        frame(&mut inv, &mut st);
        inv.generation = inv.generation.wrapping_add(1);
        frame(&mut inv, &mut st);
        assert_eq!(open(&st, gifts), Some(false), "a collapse survives a refresh");
        assert!(!st.result_tree.order.contains(&hat));
        inv.created_folders(vec![folder(arrived, root, "New box")]);
        inv.add_items(vec![thing(shoes, arrived, "Shoes")]);
        frame(&mut inv, &mut st);
        frame(&mut inv, &mut st);
        assert_eq!(open(&st, arrived), Some(false), "a folder that arrives with items starts closed");
        assert!(!st.result_tree.order.contains(&shoes));
        assert_eq!(open(&st, gifts), Some(false), "the folder the resident closed stays closed");

        // A search on Recent opens the folders of the matches, and clearing it
        // brings the closed folders back as they were (#5606, Firestorm's
        // LLOpenFilteredFolders and LLSaveFolderState).
        st.search = "Hat".into();
        frame(&mut inv, &mut st);
        frame(&mut inv, &mut st);
        assert_eq!(open(&st, gifts), Some(true), "searching Recent opens the folder of the match");
        assert!(
            st.result_tree.order.contains(&hat),
            "the match is listed, not hidden in a closed folder"
        );
        st.search.clear();
        frame(&mut inv, &mut st);
        frame(&mut inv, &mut st);
        assert_eq!(open(&st, gifts), Some(false), "clearing the search brings Gifts back closed");
        assert!(!st.result_tree.order.contains(&hat));
        assert_eq!(open(&st, arrived), Some(false), "a folder closed before the search is closed again");

        // Advanced search with no rules is not a search: folders stay closed
        // and a new folder still arrives closed (#5606).
        st.filters.smart = Some(Default::default());
        frame(&mut inv, &mut st);
        frame(&mut inv, &mut st);
        assert_eq!(open(&st, gifts), Some(false), "Advanced search with no rules leaves Gifts closed");
        let extra = Uuid::from_u128(30);
        let gloves = Uuid::from_u128(31);
        inv.created_folders(vec![folder(extra, root, "Extra box")]);
        inv.add_items(vec![thing(gloves, extra, "Gloves")]);
        frame(&mut inv, &mut st);
        frame(&mut inv, &mut st);
        assert_eq!(
            open(&st, extra),
            Some(false),
            "a new folder arrives closed while Advanced search has no rules"
        );
        assert!(!st.result_tree.order.contains(&gloves));
        st.filters.smart = None;

        // My Inventory is not part of the arrival rule: a search there still
        // opens the folder that holds the match.
        let mut plain = InventoryUi {
            search: "Hat".into(),
            ..Default::default()
        };
        frame(&mut inv, &mut plain);
        assert_eq!(plain.tab, 0);
        assert_eq!(
            open(&plain, gifts),
            Some(true),
            "My Inventory search still opens the matching folder"
        );
    }

    #[test]
    fn received_tab_fetches_and_searches_only_the_marketplace_inbox() {
        let ctx = egui::Context::default();
        let mut inv = view_inventory(false);
        let agent = Uuid::from_u128(2);
        crate::world::inventory::demo::seed_received(&mut inv, agent);
        let inbox = rules::system(&inv, 50).expect("inbox");
        inv.folders.get_mut(&inbox).expect("inbox").state = FetchState::Unknown;
        inv.folders.get_mut(&Uuid::from_u128(8000)).expect("personal folder").state = FetchState::Unknown;
        let facts = Facts {
            agent,
            worn: Default::default(),
            worn_labels: Default::default(),
            worn_at: Default::default(),
            points: vec![],
            appearance_busy: false,
            active_gestures: Default::default(),
            touchable: Default::default(),
            names: Default::default(),
            ..Default::default()
        };
        let mut prefs = InventoryPreferences::default();
        let mut st = InventoryUi {
            tab: RECEIVED_TAB,
            expand_all: Some(true),
            ..Default::default()
        };
        let mut actions = vec![];
        for query in ["", aurora_i18n::tr!("world-inventory-demo-instructions")] {
            st.search = query.into();
            st.visible.clear();
            headless_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(440.0, 610.0))),
                    ..Default::default()
                },
                |ui| {
                    inventory_contents(
                        ui,
                        &crate::theme::Theme::default().palette(),
                        &Icons::default(),
                        &mut inv,
                        &mut st,
                        &mut prefs,
                        &facts,
                        &mut actions,
                    )
                },
            ));
            assert!(st.visible.contains(&Uuid::from_u128(8_300_003)));
            assert!(!st.visible.contains(&Uuid::from_u128(8100)));
            assert!(!st.visible.contains(&inv.root));
            if !query.is_empty() {
                assert_eq!(st.view.results, vec![Uuid::from_u128(8_300_003), inbox]);
            }
        }
        assert!(inv.queue.iter().any(|(id, _)| *id == inbox));
        assert!(!inv.queue.iter().any(|(id, _)| *id == Uuid::from_u128(8000)));
        inv.folders.remove(&inbox);
        inv.generation = inv.generation.wrapping_add(1);
        st.visible.clear();
        headless_output(ctx.run_ui(Default::default(), |ui| {
            inventory_contents(
                ui,
                &crate::theme::Theme::default().palette(),
                &Icons::default(),
                &mut inv,
                &mut st,
                &mut prefs,
                &facts,
                &mut actions,
            );
        }));
        assert!(st.visible.is_empty());
        assert!(
            st.view.results.is_empty(),
            "a missing inbox must never fall back to personal inventory"
        );
        assert!(actions.is_empty());
    }

    #[test]
    fn search_draws_only_the_viewport_and_can_reach_the_last_result() {
        let ctx = egui::Context::default();
        let mut inv = view_inventory(true);
        let agent = Uuid::from_u128(2);
        let facts = Facts {
            agent,
            worn: HashSet::new(),
            worn_labels: Default::default(),
            worn_at: Default::default(),
            points: vec![],
            appearance_busy: false,
            active_gestures: Default::default(),
            touchable: Default::default(),
            names: Default::default(),
            ..Default::default()
        };
        let mut prefs = InventoryPreferences::default();
        let mut st = InventoryUi {
            search: aurora_i18n::tr!("world-inventory-demo-item", n = "").trim().into(),
            ..Default::default()
        };
        st.view
            .search(&inv, inv.root, &st.search, &prefs, &st.filters, 0, None, &facts, agent, view::now());
        // and the other demo names that hold the word, in some languages
        let word = st.search.to_lowercase();
        let others = inv
            .items
            .values()
            .filter(|it| !(10_000..11_500).contains(&it.id.as_u128()) && it.name.to_lowercase().contains(&word))
            .count();
        assert_eq!(st.view.results.len(), 1500 + others);
        prepare_result_tree(&mut st, &inv, inv.root);
        let last = *st.view.results.last().expect("last result");
        for offset in [0.0, 100_000.0, 100_000.0] {
            st.visible.clear();
            headless_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(500.0, 220.0))),
                    ..Default::default()
                },
                |ui| {
                    tree_spacing(ui);
                    crate::ui::scroll_area::ScrollArea::vertical()
                        .max_height(180.0)
                        .vertical_scroll_offset(offset)
                        .show_rows(ui, 20.0, st.result_tree.rows.len(), |ui, range| {
                            search_rows(
                                ui,
                                &crate::theme::Theme::default().palette(),
                                &Icons::default(),
                                &mut inv,
                                &mut st,
                                &mut prefs,
                                &facts,
                                &mut vec![],
                                range,
                            );
                        });
                },
            ));
            assert!(st.visible.len() < 20, "only viewport rows are built");
        }
        assert!(st.visible.contains(&last), "last result remains reachable");
    }

    #[test]
    fn enabling_trash_search_fetches_its_contents_and_scopes_invalidate_fetch_cache() {
        let mut inv = Inventory {
            root: Uuid::from_u128(80),
            ..Default::default()
        };
        inv.folders.insert(
            inv.root,
            crate::world::inventory::Folder {
                info: aurora_net::inventory::InvFolder {
                    id: inv.root,
                    type_default: 8,
                    ..Default::default()
                },
                children: vec![],
                items: vec![],
                state: FetchState::Fetched,
                library: false,
            },
        );
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        let trash = rules::system(&inv, 14).expect("trash");
        inv.folders.get_mut(&trash).expect("trash").state = FetchState::Unknown;
        let mut prefs = InventoryPreferences::default();
        let mut st = InventoryUi::default();
        let root = inv.root;
        request_search(&mut inv, root, &mut st, &prefs);
        assert!(!inv.queue.iter().any(|(id, _)| *id == trash));
        prefs.search_trash = true;
        st.fetch_poll = None;
        request_search(&mut inv, root, &mut st, &prefs);
        assert!(inv.queue.iter().any(|(id, _)| *id == trash));
    }

    #[test]
    fn double_click_preferences_add_objects_and_clothes_but_keep_body_replacements() {
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        let prefs = InventoryPreferences {
            double_click_add_objects: true,
            double_click_add_clothes: true,
            ..Default::default()
        };
        for (id, replace) in [(8100, false), (8111, false), (8112, true)] {
            let mut actions = vec![];
            context::double_click(
                &inv,
                Uuid::from_u128(id),
                &mut InventoryUi::default(),
                &prefs,
                &Facts::default(),
                &mut actions,
            );
            assert!(
                matches!(actions.as_slice(), [InvAction::Appearance(crate::world::appearance::Action::WearItem { replace: actual, .. })] if *actual == replace)
            );
        }
    }

    /// LLObjectBridge::openItem / LLWearableBridge::openItem: a second
    /// double-click on what is worn takes it off, through a link too; a worn
    /// body part stays put.
    #[test]
    fn double_click_takes_off_what_is_worn_except_body_parts() {
        use crate::world::appearance::Action as Wear;
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        let mut physics = inv.items[&Uuid::from_u128(8111)].clone();
        physics.id = Uuid::from_u128(8190);
        physics.flags = 15;
        inv.add_items(vec![physics]);
        let worn: HashSet<Uuid> = [8100, 8111, 8112, 8190].into_iter().map(Uuid::from_u128).collect();
        let facts = Facts {
            worn,
            ..Default::default()
        };
        let click = |id: u128| {
            let mut actions = vec![];
            context::double_click(
                &inv,
                Uuid::from_u128(id),
                &mut InventoryUi::default(),
                &InventoryPreferences::default(),
                &facts,
                &mut actions,
            );
            actions
        };
        // object, its link (acts on the original), clothing, physics
        for (row, item) in [(8100, 8100), (8113, 8100), (8111, 8111), (8190, 8190)] {
            assert!(
                matches!(&click(row)[..], [InvAction::Appearance(Wear::Remove(id))] if *id == Uuid::from_u128(item)),
                "row {row}"
            );
        }
        assert!(click(8112).is_empty(), "a worn body part is only replaced");
        // not worn: the same rows put the item on again, replacing by default
        let mut actions = vec![];
        context::double_click(
            &inv,
            Uuid::from_u128(8113),
            &mut InventoryUi::default(),
            &InventoryPreferences::default(),
            &Facts::default(),
            &mut actions,
        );
        assert!(
            matches!(&actions[..], [InvAction::Appearance(Wear::WearItem { item, replace: true, point: 0 })] if *item == Uuid::from_u128(8100))
        );
    }

    /// LLSoundBridgeAction: a double-click plays a sound in the world, where
    /// "Open" shows its preview; a null sound sends nothing.
    #[test]
    fn double_click_triggers_a_sound_in_the_world() {
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        let sound = Uuid::from_u128(8105);
        let asset = inv.items[&sound].asset_id;
        let click = |inv: &Inventory| {
            let mut actions = vec![];
            context::double_click(
                inv,
                sound,
                &mut InventoryUi::default(),
                &InventoryPreferences::default(),
                &Facts::default(),
                &mut actions,
            );
            actions
        };
        assert!(matches!(&click(&inv)[..], [InvAction::TriggerSound(id)] if *id == asset));
        if let Some(it) = inv.items.get_mut(&sound) {
            it.asset_id = Uuid::nil();
        }
        assert!(click(&inv).is_empty());
    }

    /// LLAppearanceMgr::wearItemsOnAvatar: a Library wearable is copied into
    /// the inventory, then the copy is worn, replacing as the double-click
    /// preferences say (body parts always replace).
    #[test]
    fn double_click_on_a_library_wearable_copies_it_then_wears_it() {
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        let library: Vec<_> = [8100u128, 8111, 8112]
            .into_iter()
            .map(|n| {
                let mut it = inv.items[&Uuid::from_u128(n)].clone();
                it.id = Uuid::from_u128(n + 500);
                it.parent = inv.lib_root;
                it.owner = inv.lib_owner;
                it
            })
            .collect();
        inv.add_items(library);
        for (add, expected) in [(false, [true, true, true]), (true, [false, false, true])] {
            let prefs = InventoryPreferences {
                double_click_add_objects: add,
                double_click_add_clothes: add,
                ..Default::default()
            };
            for (n, replace) in [8600u128, 8611, 8612].into_iter().zip(expected) {
                let mut actions = vec![];
                let item = Uuid::from_u128(n);
                context::double_click(&inv, item, &mut InventoryUi::default(), &prefs, &Facts::default(), &mut actions);
                assert!(
                    matches!(&actions[..], [InvAction::WearCopy { item: id, replace: r }] if *id == item && *r == replace),
                    "item {n}, add {add}"
                );
            }
        }
    }

    fn folder_window_frame(ctx: &egui::Context, inv: &mut Inventory, root: Uuid, st: &mut InventoryUi) -> egui::FullOutput {
        st.visible.clear();
        headless_output(ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 700.0))),
                ..Default::default()
            },
            |ui| {
                folder_window_contents(
                    ui,
                    &crate::theme::Theme::default().palette(),
                    &Icons::default(),
                    inv,
                    root,
                    st,
                    &mut InventoryPreferences::default(),
                    &Facts {
                        agent: Uuid::nil(),
                        worn: HashSet::new(),
                        worn_labels: Default::default(),
                        worn_at: Default::default(),
                        points: Vec::new(),
                        appearance_busy: false,
                        active_gestures: Default::default(),
                        touchable: Default::default(),
                        names: Default::default(),
                        ..Default::default()
                    },
                    &mut Vec::new(),
                );
            },
        ))
    }

    #[test]
    fn folder_window_shows_children_without_its_root_or_other_inventory_branches() {
        let ctx = egui::Context::default();
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        let root = Uuid::from_u128(8000);
        let mut st = InventoryUi::default();
        let output = folder_window_frame(&ctx, &mut inv, root, &mut st);
        assert!(st.visible.contains(&Uuid::from_u128(8001)));
        assert!(st.visible.contains(&Uuid::from_u128(8100)));
        for id in [inv.root, inv.lib_root, root, Uuid::from_u128(8002)] {
            assert!(!st.visible.contains(&id), "outside or enclosing folder: {id}");
        }
        for label in [
            aurora_i18n::tr!("common-my-inventory"),
            aurora_i18n::tr!("common-library"),
            aurora_i18n::tr!("world-inventory-demo-right-click-tests"),
            aurora_i18n::tr!("common-inventory"),
            aurora_i18n::tr!("common-favorites"),
        ] {
            assert!(
                !output
                    .shapes
                    .iter()
                    .any(|s| matches!(&s.shape, egui::epaint::Shape::Text(t) if t.galley.text() == label))
            );
        }
    }

    #[test]
    fn folder_window_search_finds_nested_items_and_excludes_matching_items_elsewhere() {
        let ctx = egui::Context::default();
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        let root = Uuid::from_u128(8000);
        let mut nested = inv.items[&Uuid::from_u128(8103)].clone();
        nested.parent = Uuid::from_u128(8001);
        let mut outside = nested.clone();
        outside.id = Uuid::from_u128(8200);
        outside.parent = Uuid::from_u128(8002);
        // the item's own name ("Instructions…"), in the language's words
        let search = inv.items[&Uuid::from_u128(8103)].name.clone();
        inv.add_items(vec![nested, outside]);
        let mut st = InventoryUi {
            search,
            ..Default::default()
        };
        folder_window_frame(&ctx, &mut inv, root, &mut st);
        assert_eq!(st.visible, vec![Uuid::from_u128(8001), Uuid::from_u128(8103)]);
        st.search = inv.folders[&Uuid::from_u128(8001)].info.name.clone();
        folder_window_frame(&ctx, &mut inv, root, &mut st);
        assert_eq!(st.visible, vec![Uuid::from_u128(8001)]);
        st.search = inv.folders[&Uuid::from_u128(8002)].info.name.clone();
        folder_window_frame(&ctx, &mut inv, root, &mut st);
        assert!(st.visible.is_empty());
    }

    #[test]
    fn folder_window_name_search_preserves_trailing_spaces() {
        let ctx = egui::Context::default();
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        let root = Uuid::from_u128(8000);
        let mut first = inv.items[&Uuid::from_u128(8100)].clone();
        first.name = "Teegle horse".into();
        first.parent = root;
        let mut second = first.clone();
        second.id = Uuid::from_u128(8200);
        second.name = "Teeglepet horse".into();
        inv.add_items(vec![first, second]);
        let mut st = InventoryUi {
            search: "teegle ".into(),
            ..Default::default()
        };
        folder_window_frame(&ctx, &mut inv, root, &mut st);
        assert!(st.view.results.contains(&Uuid::from_u128(8100)));
        assert!(!st.view.results.contains(&Uuid::from_u128(8200)));
        st.search.pop();
        folder_window_frame(&ctx, &mut inv, root, &mut st);
        assert!(st.view.results.contains(&Uuid::from_u128(8200)));
    }

    #[test]
    fn folder_window_fetches_its_hidden_root_and_limits_search_fetches_to_descendants() {
        for (search, fetch_all) in [("", false), ("instructions", false), ("", true)] {
            let ctx = egui::Context::default();
            let mut inv = Inventory::default();
            crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
            let root = Uuid::from_u128(8000);
            for id in [root, Uuid::from_u128(8001), Uuid::from_u128(8002)] {
                inv.folders.get_mut(&id).expect("folder").state = FetchState::Unknown;
            }
            let mut st = InventoryUi {
                search: search.into(),
                fetch_all,
                ..Default::default()
            };
            folder_window_frame(&ctx, &mut inv, root, &mut st);
            assert!(inv.queue.iter().any(|(id, _)| *id == root));
            assert!(!inv.queue.iter().any(|(id, _)| *id == Uuid::from_u128(8002)));
            assert_eq!(
                inv.queue.iter().any(|(id, _)| *id == Uuid::from_u128(8001)),
                !search.is_empty() || fetch_all
            );
        }
    }

    fn rename_frame(ctx: &egui::Context, inv: &Inventory, state: &mut InventoryUi, events: Vec<egui::Event>) -> Vec<InvAction> {
        let mut actions = Vec::new();
        let _ = headless_output(ctx.run_ui(
            egui::RawInput {
                events,
                ..Default::default()
            },
            |ui| {
                item_row(
                    ui,
                    &crate::theme::Theme::default().palette(),
                    &Icons::default(),
                    inv,
                    &Uuid::from_u128(8100),
                    state,
                    &mut InventoryPreferences::default(),
                    &Facts {
                        agent: Uuid::nil(),
                        worn: HashSet::new(),
                        worn_labels: Default::default(),
                        worn_at: Default::default(),
                        points: Vec::new(),
                        appearance_busy: false,
                        active_gestures: Default::default(),
                        touchable: Default::default(),
                        names: Default::default(),
                        ..Default::default()
                    },
                    &mut actions,
                );
                ui.add(egui::TextEdit::singleline(&mut String::new()).id(egui::Id::unique("other_field")));
            },
        ));
        actions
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

    #[test]
    fn inline_rename_submits_on_enter_and_leaves_the_item_unchanged_until_confirmation() {
        let ctx = egui::Context::default();
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        let id = Uuid::from_u128(8100);
        let old = inv.items[&id].name.clone();
        let mut st = InventoryUi::default();
        st.begin_rename(&inv, id);
        rename_frame(&ctx, &inv, &mut st, Vec::new());
        for input in [egui::Event::Text("桜".into()), egui::Event::Paste("Objet renommé".into())] {
            assert!(rename_frame(&ctx, &inv, &mut st, vec![input]).is_empty());
            assert_eq!(st.rename.as_ref().expect("rename remains open").name, old);
        }
        rename_frame(&ctx, &inv, &mut st, vec![egui::Event::Text("Renamed object".into())]);
        let actions = rename_frame(&ctx, &inv, &mut st, vec![key(egui::Key::Enter)]);
        assert!(st.rename.is_none());
        assert!(st.dialog.is_none());
        assert_eq!(inv.items[&id].name, old);
        assert!(matches!(&actions[..], [InvAction::Edit(change)] if matches!(&change.operations[..],
            [aurora_net::inventory::operations::Operation::Patch { id: target, body, .. }] if *target == id && body["name"].as_str() == "Renamed object")));
    }

    #[test]
    fn tab_while_renaming_goes_on_to_rename_the_next_row() {
        let ctx = egui::Context::default();
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        let (first, next) = (Uuid::from_u128(8100), Uuid::from_u128(8102));
        assert!(rules::renameable(&inv, next));
        let mut st = InventoryUi::default();
        st.plain.order = vec![first, next];
        st.begin_rename(&inv, first);
        rename_frame(&ctx, &inv, &mut st, Vec::new());
        rename_frame(&ctx, &inv, &mut st, vec![egui::Event::Text("Renamed".into())]);
        let actions = rename_frame(&ctx, &inv, &mut st, vec![key(egui::Key::Tab)]);
        assert!(matches!(&actions[..], [InvAction::Edit(_)]), "the first name is submitted");
        assert_eq!(st.rename.as_ref().map(|edit| edit.id), Some(next));
        assert_eq!(st.selected, Some(next));
        assert!(st.selection.contains(&next) && !st.selection.contains(&first));
    }

    #[test]
    fn inline_rename_cancels_on_escape_and_keeps_the_default_on_enter_or_focus_loss() {
        for finish in [egui::Key::Escape, egui::Key::Enter, egui::Key::Tab] {
            let ctx = egui::Context::default();
            let mut inv = Inventory::default();
            crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
            let id = Uuid::from_u128(8100);
            inv.items.get_mut(&id).expect("demo object").name = "Objet de démonstration 桜".into();
            let mut st = InventoryUi::default();
            st.begin_rename(&inv, id);
            rename_frame(&ctx, &inv, &mut st, Vec::new());
            if finish == egui::Key::Escape {
                rename_frame(&ctx, &inv, &mut st, vec![egui::Event::Text("Annulé".into())]);
            }
            let mut actions = rename_frame(&ctx, &inv, &mut st, vec![key(finish)]);
            actions.extend(rename_frame(&ctx, &inv, &mut st, Vec::new()));
            assert!(actions.is_empty(), "{finish:?}");
            assert!(st.rename.is_none(), "{finish:?}");
            assert!(st.dialog.is_none());
        }
    }

    #[test]
    fn inline_rename_saves_changes_when_another_field_takes_focus() {
        let ctx = egui::Context::default();
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        let mut st = InventoryUi::default();
        st.begin_rename(&inv, Uuid::from_u128(8100));
        rename_frame(&ctx, &inv, &mut st, Vec::new());
        rename_frame(&ctx, &inv, &mut st, vec![egui::Event::Text("Nouveau nom".into())]);
        ctx.memory_mut(|m| m.request_focus(egui::Id::unique("other_field")));
        let actions = rename_frame(&ctx, &inv, &mut st, Vec::new());
        assert!(st.rename.is_none());
        assert!(matches!(&actions[..], [InvAction::Edit(change)] if matches!(&change.operations[..],
            [aurora_net::inventory::operations::Operation::Patch { body, .. }] if body["name"].as_str() == "Nouveau nom")));
        st.begin_rename(&inv, Uuid::from_u128(8100));
        rename_frame(&ctx, &inv, &mut st, Vec::new());
        rename_frame(&ctx, &inv, &mut st, vec![egui::Event::Text("Nom avant fermeture".into())]);
        st.visible.clear();
        let mut actions = Vec::new();
        finish_hidden_rename(&inv, &mut st, &mut actions);
        assert!(st.rename.is_none());
        assert!(matches!(&actions[..], [InvAction::Edit(change)] if matches!(&change.operations[..],
            [aurora_net::inventory::operations::Operation::Patch { body, .. }] if body["name"].as_str() == "Nom avant fermeture")));
    }

    fn item_frame(ctx: &egui::Context, inv: &Inventory, state: &mut InventoryUi, events: Vec<egui::Event>) -> egui::FullOutput {
        headless_output(ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 900.0))),
                events,
                ..Default::default()
            },
            |ui| {
                clipboard::list_focus(ui, state, 24.0);
                item_row(
                    ui,
                    &crate::theme::Theme::default().palette(),
                    &Icons::default(),
                    inv,
                    &Uuid::from_u128(8100),
                    state,
                    &mut InventoryPreferences::default(),
                    &Facts {
                        agent: Uuid::nil(),
                        worn: HashSet::new(),
                        worn_labels: Default::default(),
                        worn_at: Default::default(),
                        points: Vec::new(),
                        appearance_busy: false,
                        active_gestures: Default::default(),
                        touchable: Default::default(),
                        names: Default::default(),
                        ..Default::default()
                    },
                    &mut Vec::new(),
                );
            },
        ))
    }

    #[test]
    fn root_opens_once_and_library_is_a_left_aligned_virtual_child() {
        let ctx = egui::Context::default();
        let p = crate::theme::Theme::default().palette();
        let root = Uuid::from_u128(1);
        let lib = Uuid::from_u128(2);
        let mut inv = Inventory {
            root,
            lib_root: lib,
            ..Default::default()
        };
        for (id, name, library) in [(root, aurora_i18n::tr!("common-my-inventory"), false), (lib, "Library", true)] {
            inv.folders.insert(
                id,
                crate::world::inventory::Folder {
                    info: aurora_net::inventory::InvFolder {
                        id,
                        name: name.into(),
                        ..Default::default()
                    },
                    children: Vec::new(),
                    items: Vec::new(),
                    state: FetchState::Fetched,
                    library,
                },
            );
        }
        let mut st = InventoryUi::default();
        let mut output = None;
        for frame in 0..4 {
            output = Some(headless_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0))),
                    ..Default::default()
                },
                |ui| {
                    if frame == 0 {
                        // Closed in an earlier session.
                        st.plain.set_open(root, false);
                    }
                    rows::scroll(
                        ui,
                        &p,
                        &Icons::default(),
                        &mut inv,
                        &mut st,
                        &mut InventoryPreferences::default(),
                        &Facts {
                            agent: Uuid::nil(),
                            worn: HashSet::new(),
                            worn_labels: Default::default(),
                            worn_at: Default::default(),
                            points: Vec::new(),
                            appearance_busy: false,
                            active_gestures: Default::default(),
                            touchable: Default::default(),
                            names: Default::default(),
                            ..Default::default()
                        },
                        &mut Vec::new(),
                        500.0,
                        root,
                        true,
                    );
                },
            )));
        }
        let output = output.expect("frame");
        for label in [aurora_i18n::tr!("common-my-inventory"), aurora_i18n::tr!("common-library")] {
            let text = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::epaint::Shape::Text(t) if t.galley.text() == label => Some(t),
                    _ => None,
                })
                .expect("tree label");
            assert!(text.pos.x < 100.0, "{label} must remain next to its icon");
        }
        assert!(st.visible.contains(&lib));
        assert_eq!(inv.folders[&lib].info.parent, Uuid::nil());
        assert!(inv.folders[&lib].library);
    }

    /// Real row responses inside the production virtualized lists. The target
    /// is clipped deliberately, so a test cannot pass with a wholly visible row.
    struct ClickScroll {
        ctx: egui::Context,
        inv: Inventory,
        st: InventoryUi,
        prefs: InventoryPreferences,
        filtered: bool,
        time: f64,
        area: Option<(egui::Id, egui::Rect, Vec2)>,
        actions: Vec<InvAction>,
    }

    impl ClickScroll {
        fn new(filtered: bool, aurora: bool, scale: f32) -> Self {
            let ctx = egui::Context::default();
            crate::theme::Theme::default().apply(&ctx, 1.0);
            crate::ui::fonts::set_scale(&ctx, scale);
            let mut inv = Inventory {
                root: Uuid::from_u128(1),
                ..Default::default()
            };
            inv.created_folders(vec![aurora_net::inventory::InvFolder {
                id: inv.root,
                type_default: 8,
                ..Default::default()
            }]);
            inv.created_folders(
                (100..140)
                    .map(|n| aurora_net::inventory::InvFolder {
                        id: Uuid::from_u128(n),
                        parent: inv.root,
                        name: format!("Folder {n} {}", "wide label ".repeat(12)),
                        type_default: -1,
                        ..Default::default()
                    })
                    .collect(),
            );
            for folder in inv.folders.values_mut() {
                folder.state = FetchState::Fetched;
            }
            inv.add_items(
                (200..240)
                    .map(|n| aurora_net::inventory::InvItem {
                        id: Uuid::from_u128(n),
                        parent: inv.root,
                        name: format!("Item {n} {}", "wide label ".repeat(12)),
                        asset_type: 6,
                        inv_type: 6,
                        owner: Uuid::from_u128(2),
                        owner_mask: rules::COPY | rules::MODIFY | rules::TRANSFER,
                        ..Default::default()
                    })
                    .collect(),
            );
            let mut st = InventoryUi {
                ui_id: Uuid::from_u128(900),
                ..Default::default()
            };
            if filtered {
                st.search = "wide".into();
            }
            if aurora {
                st.aurora = Some(aurora::Frame {
                    layout: aurora::Layout::Compact,
                    rights: permissions::Rights::default(),
                    columns: view::ExplorerPreferences::default(),
                    explorer: false,
                });
            }
            let mut fixture = Self {
                ctx,
                inv,
                st,
                prefs: InventoryPreferences::default(),
                filtered,
                time: 0.0,
                area: None,
                actions: vec![],
            };
            fixture.settle();
            fixture
        }

        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.05;
            self.st.visible.clear();
            let root = self.inv.root;
            let facts = Facts {
                agent: Uuid::from_u128(2),
                ..Default::default()
            };
            let mut output = self.ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(440.0, 240.0))),
                    time: Some(self.time),
                    focused: true,
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_width(420.0);
                    let p = crate::theme::Theme::default().palette();
                    if self.filtered {
                        self.st.view.search(
                            &self.inv,
                            root,
                            &self.st.search,
                            &self.prefs,
                            &self.st.filters,
                            0,
                            None,
                            &facts,
                            facts.agent,
                            view::now(),
                        );
                    }
                    let out = list(
                        ui,
                        &p,
                        &Icons::default(),
                        &mut self.inv,
                        &mut self.st,
                        &mut self.prefs,
                        &facts,
                        &mut self.actions,
                        130.0,
                        root,
                        self.filtered,
                        false,
                    );
                    self.area = Some((out.id, out.inner_rect, out.state.unclamped_offset()));
                },
            );
            output.textures_delta.clear();
        }

        fn settle(&mut self) {
            for _ in 0..8 {
                self.frame(vec![]);
            }
        }

        fn row(&self, id: Uuid) -> egui::Rect {
            assert!(self.st.visible.contains(&id), "target must actually be drawn");
            self.ctx
                .data(|d| d.get_temp(egui::Id::unique(("inventory_drag_row", self.st.ui_id, id))))
                .expect("drawn row")
        }

        fn place(&mut self, id: Uuid, edge: Option<bool>) -> egui::Pos2 {
            self.st.reveal = Some(id);
            self.settle();
            let (area, clip, offset) = self.area.expect("list");
            let row = self.row(id);
            let top = match edge {
                Some(true) => clip.top() - row.height() / 2.0,
                Some(false) => clip.bottom() - row.height() / 2.0,
                None => clip.center().y - row.height() / 2.0,
            };
            let x = if self.st.aurora.is_none() { 30.0 } else { 0.0 };
            crate::ui::widgets::scroll_offset::set(&self.ctx, area, egui::vec2(x, offset.y + row.top() - top));
            self.settle();
            let (_, clip, _) = self.area.expect("list");
            let row = self.row(id);
            match edge {
                Some(true) => assert!(row.top() < clip.top() && row.bottom() > clip.top(), "top must be clipped"),
                Some(false) => assert!(row.bottom() > clip.bottom() && row.top() < clip.bottom(), "bottom must be clipped"),
                None => assert!(clip.y_range().contains(row.top()) && clip.y_range().contains(row.bottom())),
            }
            row.intersect(clip).center()
        }

        fn pointer(&mut self, pos: egui::Pos2, pressed: bool, modifiers: egui::Modifiers) {
            self.frame(vec![
                egui::Event::ModifiersChanged(modifiers),
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers,
                },
            ]);
        }
    }

    #[test]
    fn inventory_click_demo_places_its_target_half_outside_each_edge() {
        for filtered in [false, true] {
            for aurora in [false, true] {
                for top in [false, true] {
                    let mut f = ClickScroll::new(filtered, aurora, 1.46);
                    let id = Uuid::from_u128(220);
                    f.place(id, None);
                    let viewport = f.area.expect("list");
                    let row = f.row(id);
                    f.st.selection = HashSet::from([id]);
                    clipboard::position_click_demo(&f.ctx, &mut f.st, row, viewport, top);
                    f.settle();
                    let (_, clip, after) = f.area.expect("list");
                    let row = f.row(id);
                    let edge = if top { clip.top() } else { clip.bottom() };
                    assert!(
                        (row.center().y - edge).abs() < 1.0,
                        "target must straddle the requested edge: {row:?}, {clip:?}"
                    );
                    assert_eq!(after.x, viewport.2.x, "demo preserves horizontal position");
                    assert!(f.st.selection.is_empty() && f.st.selected.is_none());
                }
            }
        }
    }

    #[test]
    fn inventory_click_reveals_both_clipped_edges_in_each_list_and_style() {
        for filtered in [false, true] {
            for aurora in [false, true] {
                for scale in [1.0, 1.46, 2.0] {
                    let mut f = ClickScroll::new(filtered, aurora, scale);
                    for id in [Uuid::from_u128(120), Uuid::from_u128(220)] {
                        for edge in [Some(true), Some(false), None] {
                            let pos = f.place(id, edge);
                            let before = f.area.expect("list").2;
                            f.pointer(pos, true, egui::Modifiers::NONE);
                            assert_eq!(f.area.expect("list").2, before, "press must not move the row under the pointer");
                            f.pointer(pos, false, egui::Modifiers::NONE);
                            f.settle();
                            assert_eq!(f.st.selection, HashSet::from([id]));
                            let (_, clip, after) = f.area.expect("list");
                            let row = f.row(id);
                            assert!(
                                row.top() >= clip.top() - 0.5 && row.bottom() <= clip.bottom() + 0.5,
                                "whole row after click: {row:?}, {clip:?}"
                            );
                            assert_eq!(after.x, before.x, "click must not scroll horizontally");
                            match edge {
                                Some(true) => assert!(after.y < before.y),
                                Some(false) => assert!(after.y > before.y),
                                None => assert_eq!(after.y, before.y, "whole rows must stay put"),
                            }
                            let settled = after;
                            f.settle();
                            assert_eq!(f.area.expect("list").2, settled, "reveal only once");
                            let (area, _, _) = f.area.expect("list");
                            let manual = settled + egui::vec2(0.0, 12.0);
                            crate::ui::widgets::scroll_offset::set(&f.ctx, area, manual);
                            f.settle();
                            assert_eq!(f.area.expect("list").2, manual, "later manual scrolling must not snap back");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn inventory_click_reveal_keeps_multiselection_deselection_and_drag() {
        for filtered in [false, true] {
            for aurora in [false, true] {
                let mut f = ClickScroll::new(filtered, aurora, 1.46);
                let (first, target) = (Uuid::from_u128(219), Uuid::from_u128(220));
                let ctrl = egui::Modifiers {
                    ctrl: true,
                    command: true,
                    ..Default::default()
                };
                for modifiers in [ctrl, egui::Modifiers::SHIFT] {
                    let pos = f.place(target, Some(false));
                    f.st.selected = Some(first);
                    f.st.anchor = Some(first);
                    f.st.selection = HashSet::from([first]);
                    f.pointer(pos, true, modifiers);
                    f.pointer(pos, false, modifiers);
                    f.settle();
                    assert_eq!(f.st.selection, HashSet::from([first, target]));
                }
                let pos = f.place(target, Some(true));
                let before = f.area.expect("list").2;
                f.pointer(pos, true, ctrl);
                f.pointer(pos, false, ctrl);
                f.settle();
                assert_eq!(f.st.selection, HashSet::from([first]));
                assert_eq!(f.area.expect("list").2, before, "deselection must not reveal the row");
                // A sideways drag of a fully visible row keeps the viewport;
                // the existing edge-auto-scroll tests cover actual edge drags.
                let pos = f.place(target, None);
                let before = f.area.expect("list").2;
                f.pointer(pos, true, egui::Modifiers::NONE);
                f.frame(vec![egui::Event::PointerMoved(pos + egui::vec2(45.0, 0.0))]);
                f.pointer(pos + egui::vec2(45.0, 0.0), false, egui::Modifiers::NONE);
                f.settle();
                assert_eq!(f.area.expect("list").2, before, "drag is not a click-to-reveal");
            }
        }
    }

    #[test]
    fn inventory_click_reveal_keeps_double_click_on_the_same_item() {
        for filtered in [false, true] {
            for aurora in [false, true] {
                for top in [false, true] {
                    let mut f = ClickScroll::new(filtered, aurora, 1.46);
                    let id = Uuid::from_u128(220);
                    let pos = f.place(id, Some(top));
                    f.pointer(pos, true, egui::Modifiers::NONE);
                    f.pointer(pos, false, egui::Modifiers::NONE);
                    f.frame(vec![]);
                    assert!(f.row(id).contains(pos), "reveal keeps the next click over the same row");
                    f.pointer(pos, true, egui::Modifiers::NONE);
                    f.pointer(pos, false, egui::Modifiers::NONE);
                    assert_eq!(f.st.selected, Some(id));
                    assert!(
                        matches!(f.actions.as_slice(), [InvAction::Appearance(crate::world::appearance::Action::WearItem { item, .. })] if *item == id)
                    );
                }
            }
        }
    }

    #[test]
    fn a_secondary_click_on_an_item_selects_it_and_opens_its_menu() {
        let ctx = egui::Context::default();
        crate::theme::Theme::default().apply(&ctx, 1.0);
        let p = crate::theme::Theme::default().palette();
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        let id = Uuid::from_u128(8100);
        let mut state = InventoryUi::default();
        let pos = egui::pos2(200.0, 18.0);
        let mut output = None;
        for n in 0..8 {
            let mut events = vec![egui::Event::PointerMoved(pos)];
            if matches!(n, 4 | 5) {
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Secondary,
                    pressed: n == 4,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            output = Some(item_frame(&ctx, &inv, &mut state, events));
        }
        assert_eq!(state.selected, Some(id));
        let output = output.expect("frame");
        assert!(
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::epaint::Shape::Text(t) if t.galley.text() == aurora_i18n::tr!("common-properties")))
        );
        assert!(
            output
                .shapes
                .iter()
                .any(|s| matches!(&s.shape, egui::epaint::Shape::Rect(r) if r.fill == p.violet)),
            "selection must be visible"
        );
    }

    #[test]
    fn f2_starts_inline_rename_after_selecting_a_row() {
        let ctx = egui::Context::default();
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        let mut st = InventoryUi::default();
        let pos = egui::pos2(200.0, 18.0);
        for n in 0..8 {
            let mut events = vec![egui::Event::PointerMoved(pos)];
            if matches!(n, 4 | 5) {
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: n == 4,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            item_frame(&ctx, &inv, &mut st, events);
        }
        assert_eq!(st.selected, Some(Uuid::from_u128(8100)));
        item_frame(&ctx, &inv, &mut st, vec![key(egui::Key::F2)]);
        assert_eq!(st.rename.as_ref().map(|e| e.id), st.selected);
        assert!(st.dialog.is_none());
    }

    #[test]
    fn item_rows_still_supply_the_inventory_payload_when_dragged() {
        let ctx = egui::Context::default();
        let mut inv = Inventory::default();
        crate::world::inventory::demo::seed(&mut inv, Uuid::from_u128(2));
        let mut state = InventoryUi::default();
        for n in 0..7 {
            let pos = egui::pos2(if n < 5 { 200.0 } else { 260.0 }, 18.0);
            let mut events = vec![egui::Event::PointerMoved(pos)];
            if n == 4 {
                events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: egui::Modifiers::NONE,
                });
            }
            item_frame(&ctx, &inv, &mut state, events);
        }
        assert_eq!(
            egui::DragAndDrop::payload::<InvDrag>(&ctx).expect("drag payload").0,
            Uuid::from_u128(8100)
        );
    }

    #[test]
    fn showing_an_original_clears_filters_and_expands_its_ancestors() {
        let mut inv = Inventory::default();
        crate::world::appearance::seed_demo(&mut inv, Uuid::from_u128(1));
        let original = Uuid::from_u128(715);
        let mut parent = inv.folders[&Uuid::from_u128(704)].clone();
        parent.info.parent = inv.root;
        inv.items.get_mut(&original).expect("original").parent = parent.info.id;
        let parent_id = parent.info.id;
        inv.folders.insert(parent_id, parent);
        let mut st = InventoryUi {
            search: "ancien filtre".into(),
            tab: 1,
            expand_all: Some(false),
            ..Default::default()
        };
        st.show_original(&inv, original);
        assert!(st.search.is_empty());
        assert_eq!(st.tab, 0);
        assert_eq!(st.selected, Some(original));
        assert_eq!(st.reveal, Some(original));
        assert!(st.reveal_path.contains(&parent_id));
        assert!(st.expand_all.is_none());
    }

    #[test]
    fn world_drop_reads_released_cargo_before_end_pass_and_respects_ui_and_escape() {
        let ctx = egui::Context::default();
        let id = Uuid::from_u128(8100);
        let mut read = None;
        let mut frame = |pos, events: Vec<egui::Event>| {
            read = None;
            let mut events = events;
            events.insert(0, egui::Event::PointerMoved(pos));
            headless_output(ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1000.0, 600.0))),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::Area::new(egui::Id::unique("drop_test_window"))
                        .fixed_pos(egui::pos2(50.0, 50.0))
                        .show(ui.ctx(), |ui| {
                            ui.set_min_size(egui::vec2(200.0, 200.0));
                        });
                    read = world_drag(ui.ctx());
                    if read.as_ref().is_some_and(|drag| drag.released) {
                        egui::DragAndDrop::clear_payload(ui.ctx());
                    }
                },
            ));
            read.take()
        };
        for _ in 0..3 {
            frame(egui::pos2(600.0, 400.0), vec![]);
        }
        egui::DragAndDrop::set_payload(&ctx, InvDrag(id));
        assert!(frame(egui::pos2(100.0, 100.0), vec![]).is_none(), "window is not a world target");
        let pos = egui::pos2(600.0, 400.0);
        let released = frame(
            pos,
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
        )
        .expect("release seen inside pass");
        assert_eq!(released.item, id);
        assert!(released.released);
        assert!(egui::DragAndDrop::payload::<InvDrag>(&ctx).is_none());
        assert!(frame(pos, vec![]).is_none(), "no duplicate drop next frame");
        egui::DragAndDrop::set_payload(&ctx, InvDrag(id));
        assert!(frame(pos, vec![key(egui::Key::Escape)]).is_none());
    }
}

#[cfg(test)]
mod dual_size_tests {
    use super::*;
    use crate::ui::widgets;

    #[test]
    fn a_wide_pane_row_cannot_grow_the_split_layout() {
        let mut frames = widgets::elide_tests::Frames::new();
        frames.run(Vec::new(), |ui| {
            let row = ui.horizontal(|ui| {
                fixed_dual_pane(ui, Vec2::new(240.0, 100.0), |pane| {
                    pane.set_min_width(800.0);
                });
                fixed_dual_pane(ui, Vec2::new(240.0, 100.0), |pane| {
                    pane.set_min_width(800.0);
                });
            });
            assert!(row.response.rect.width() < 500.0, "{:?}", row.response.rect);
        });
    }

    /// The dual-panel button on a minimized Inventory expands it at twice
    /// the width it had expanded, and back to one pane at that width and
    /// height again, not from its title bar's size.
    #[test]
    fn a_minimized_inventory_turns_dual_from_its_expanded_size() {
        let mut frames = widgets::elide_tests::Frames::new();
        let p = crate::theme::Theme::default().palette();
        let ctx = frames.ctx.clone();
        let mut open = true;
        let draw = |frames: &mut widgets::elide_tests::Frames, open: &mut bool| {
            frames.run(Vec::new(), |ui| {
                widgets::Floater::new("inventory", "Inventory", egui::pos2(10.0, 10.0), Vec2::new(400.0, 500.0))
                    .silent()
                    .show(ui.ctx(), &p, open, |ui| {
                        ui.label("body");
                    });
            });
        };
        draw(&mut frames, &mut open);
        draw(&mut frames, &mut open);
        let single = widgets::floater_size(&ctx, "inventory").expect("drawn");
        for dual in [true, false] {
            widgets::minimize_floater(&ctx, "inventory");
            draw(&mut frames, &mut open);
            assert!(widgets::floater_minimized(&ctx, "inventory"));
            widgets::open_floater(&ctx, "inventory", &mut open);
            resize_for_dual(&ctx, dual);
            draw(&mut frames, &mut open);
            draw(&mut frames, &mut open);
            assert!(!widgets::floater_minimized(&ctx, "inventory"));
            let size = widgets::floater_size(&ctx, "inventory").expect("drawn");
            let want = if dual {
                Vec2::new((single.x * 2.0).max(DUAL_SIZE.x), single.y.max(DUAL_SIZE.y))
            } else {
                Vec2::new((single.x * 2.0).max(DUAL_SIZE.x) * 0.5, single.y.max(DUAL_SIZE.y))
            };
            assert!((size - want).length() < 1.0, "dual {dual}: {size:?}, want {want:?}");
        }
    }

    /// A window closed as its last tab is dragged to another one is closed by
    /// the user: the additional one opens inside the next time.
    #[test]
    fn a_window_left_without_tabs_opens_inside_the_next_time() {
        let ctx = egui::Context::default();
        let window = |id, tabs_emptied| InventoryWindow {
            id,
            root: Uuid::nil(),
            additional: id == ADDITIONAL_WINDOW,
            state: Box::new(InventoryUi {
                tabs_emptied,
                ..Default::default()
            }),
            open: true,
        };
        let other = Uuid::from_u128(7);
        let mut windows = [window(ADDITIONAL_WINDOW, true), window(other, false)];
        let ids = [ADDITIONAL_WINDOW, other].map(|id| egui::Id::unique(floater_id(id).as_str()));
        for id in ids {
            crate::outside::want(&ctx, id, true);
        }
        close_emptied(&ctx, &mut windows);
        assert_eq!(windows.each_ref().map(|w| w.open), [false, true]);
        assert_eq!(ids.map(|id| crate::outside::wanted(&ctx, id)), [false, true]);
    }
}
