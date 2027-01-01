// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llagent.cpp, newview/llagent.h, newview/llfloateropenobject.cpp,
//   newview/llfloateropenobject.h, newview/llpanelcontents.cpp,
//   newview/llpanelcontents.h, newview/llpanelobjectinventory.cpp,
//   newview/llpanelobjectinventory.h, llinventory/llpermissionsflags.h,
//   newview/llpreview.cpp, newview/llpreview.h, newview/llpreviewscript.cpp,
//   newview/llsidepaneliteminfo.cpp, newview/llsidepaneliteminfo.h,
//   newview/lltooldraganddrop.cpp, newview/lltooldraganddrop.h,
//   newview/llviewerassettype.cpp, newview/llviewerassettype.h,
//   newview/llviewermenu.cpp, newview/llviewerobject.cpp,
//   newview/llviewerobject.h, newview/roles_constants.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/rlvlocks.cpp, newview/rlvlocks.h
//     Copyright (c) 2009-2011, Kitty Barnett
//     originally LGPL 2.1
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Object inventories for the Contents tab (LLPanelContents,
//! LLPanelObjectInventory, LLViewerObject::requestInventory / saveScript /
//! removeInventory / updateInventory / moveInventory, LLToolDragAndDrop::
//! dropScript / dropInventory; originally LGPL 2.1).

use super::BuildTool;
use crate::world::World;
use aurora_net::build::{BuildCmd, TaskItem, perm};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// GP_OBJECT_MANIPULATE (roles_constants.h).
const GP_OBJECT_MANIPULATE: u64 = 1 << 38;
/// AT_LSL_TEXT / IT_LSL.
pub const AT_LSL_TEXT: i8 = 10;
pub const IT_LSL: i8 = 10;
/// AT_NOTECARD / IT_NOTECARD.
pub const AT_NOTECARD: i8 = 7;
pub const IT_NOTECARD: i8 = 7;
/// The capability that makes new contents items (LLPanelContents::getState).
pub const CREATE_TASK_ITEM_CAP: &str = "CreateTaskInventoryItem";
/// PERM_ALL (llpermissionsflags.h).
const PERM_ALL: u32 = 0x7fff_ffff;
/// DEFAULT_PRICE of new items.
const DEFAULT_PRICE: i32 = 10;
/// A request without answer is sent again after this long.
const RETRY: Duration = Duration::from_secs(8);

/// What we know of one object's inventory.
#[derive(Debug, Clone, Default)]
pub struct TaskInventory {
    /// The simulator's inventory serial of this listing.
    pub serial: i16,
    /// The ObjectProperties inventory serial the last request was made for.
    asked_serial: Option<i16>,
    pub items: Vec<TaskItem>,
    /// Waiting for (another) listing.
    pub loading: bool,
    pub requested: Option<Instant>,
    /// Reset every script once the listing comes ("Reset scripts"
    /// pressed before it was known).
    pub reset_pending: bool,
    /// Bumped when the listing is replaced or changed on our side; the
    /// Contents list rebuilds its cached order when it moves.
    pub generation: u64,
    /// Asked for again while a request was under way (after a save): the
    /// answer under way may list the contents from before, so they are
    /// asked once more when it comes.
    again: bool,
    /// The last request failed and no listing came since: the items are
    /// the ones listed before, if any.
    error: bool,
    /// The serial of the listing loaded last, once one came with one
    /// (LLViewerObject::mExpectedInventorySerialNum).
    loaded_serial: Option<i16>,
}

impl TaskInventory {
    /// The listing failed: nothing is under way any more, and no request
    /// waits behind it. The contents stay as last listed, settled, so that
    /// the queues go on with them rather than waiting out their time.
    pub fn failed(&mut self) {
        self.loading = false;
        self.again = false;
        self.error = true;
    }

    /// The last request failed and nothing was listed since.
    pub fn listing_failed(&self) -> bool {
        self.error
    }
}

impl TaskInventory {
    /// A listing answers every request made so far: none under way, none
    /// waiting to be sent again.
    pub fn settled(&self) -> bool {
        !self.loading && !self.again && self.requested.is_some()
    }
}

#[derive(Debug, Default)]
pub struct Contents {
    pub objects: HashMap<Uuid, TaskInventory>,
    /// ScriptRunningReply: (object, item) -> (running, compile target).
    pub running: HashMap<(Uuid, Uuid), (bool, Option<aurora_net::scripts::CompileTarget>)>,
    /// Objects a recompile still works on: kept when the listings are
    /// trimmed, as its saves read their scripts' rights from them.
    pub pinned: Vec<Uuid>,
    /// A Run or Stop asked and not confirmed yet: the state asked, whether
    /// it may be asked about once more, and when it was asked.
    pending_running_confirmation: HashMap<(Uuid, Uuid), (bool, bool, Instant)>,
    /// Saves by an editor answered so far, per object and script name (a
    /// save gives the script another item id; an empty name: the script was
    /// not listed, so any of the object's).
    editor_saves: HashMap<(Uuid, String), u64>,
}

impl Contents {
    /// An editor's save of `item` was answered. Counted on its own: a
    /// listing may leave the asset ids out, and then tells no change.
    pub fn editor_saved(&mut self, object: Uuid, item: Uuid) {
        let name = self
            .objects
            .get(&object)
            .and_then(|inv| inv.items.iter().find(|it| it.item_id == item))
            .map_or_else(String::new, |it| it.name.clone());
        *self.editor_saves.entry((object, name)).or_default() += 1;
    }

    /// A script was renamed here: its count goes with it, so that the new
    /// name alone does not look like another save. Another script may have
    /// that name already: the higher count stays, as a lower one could hide a
    /// save of that script's.
    fn editor_renamed(&mut self, object: Uuid, from: &str, to: &str) {
        let saves = self.editor_saves.get(&(object, from.to_owned())).copied().unwrap_or(0);
        let of_name = self.editor_saves.entry((object, to.to_owned())).or_default();
        *of_name = saves.max(*of_name);
    }

    /// How many editor saves may have been of the script of that name.
    pub fn editor_saves(&self, object: Uuid, name: &str) -> u64 {
        let count = |name: &str| self.editor_saves.get(&(object, name.to_owned())).copied().unwrap_or(0);
        count("") + if name.is_empty() { 0 } else { count(name) }
    }
}

/// "YYYY-MM-DD HH:MM:SS lsl2 script" (LLViewerAssetType::generateDescriptionFor:
/// new item descriptions carry their creation time, UTC here, and the
/// asset type's human-readable name).
fn new_item_description(unix: i64, kind: &str) -> String {
    let (y, m, d) = aurora_net::profile::civil_from_days(unix.div_euclid(86_400));
    let s = unix.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02} {kind}", s / 3600, s / 60 % 60, s % 60)
}

fn new_script_description(unix: i64) -> String {
    new_item_description(unix, "lsl2 script")
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Per-item rename permission: LLTaskInvFVBridge::isItemRenameable
/// (llpanelobjectinventory.cpp), the item's Modify through
/// LLAgent::allowOperation with the object-manipulation power
/// (`actions::task_operation_mask`), a friend's grant included. The caller
/// also checks the object's modify right and RLVa's locked attachment
/// (`contents_items_editable`), which Firestorm leaves to the server.
pub(crate) fn item_renameable(world: &World, item: &TaskItem) -> bool {
    if item.is_folder {
        return false;
    }
    if world.god_level > 0 {
        return true;
    }
    let group = world.groups.group(&item.group_id).filter(|_| !item.group_id.is_nil());
    crate::world::inventory::actions::task_operation_mask(
        item,
        world.agent_id,
        group.is_some(),
        group.is_some_and(|g| g.powers & GP_OBJECT_MANIPULATE != 0),
        world.social.grants_modify(item.owner_id),
    ) & perm::MODIFY
        != 0
}

impl BuildTool {
    /// The object the Contents tab shows: the primary selected prim
    /// (its root unless "Linked edit").
    pub fn contents_target(&self, world: &World) -> Option<usize> {
        let key = self.selection.first()?;
        world.objects.index_of(key)
    }

    /// RequestTaskInventory, unless a listing is current or on its way
    /// (LLPanelObjectInventory::refresh: the ObjectProperties inventory
    /// serial changed, or nothing yet).
    pub fn request_contents(&mut self, world: &World, idx: usize, force: bool) {
        let Some(o) = world.objects.get(idx) else { return };
        let id = o.full_id;
        let serial = self.props.get(&id).map(|p| p.inventory_serial);
        let inv = self.contents.objects.entry(id).or_default();
        // asked again when the properties announce another serial (once)
        let stale = (serial.is_some() && serial != inv.asked_serial) || inv.requested.is_none();
        let waiting = inv.loading && inv.requested.is_some_and(|t| t.elapsed() < RETRY);
        if waiting || !(force || stale) {
            return;
        }
        inv.loading = true;
        inv.requested = Some(Instant::now());
        inv.asked_serial = serial;
        // `again` stays: answers are not matched to their requests, and a
        // slow answer to the last one, listing the contents from before a
        // save, may still come first
        let (handle, local_id) = (o.key.region, o.key.local_id);
        self.send(BuildCmd::RequestTaskInventory {
            handle,
            local_id,
            object_id: id,
        });
    }

    /// A listing made after now, for contents just changed on our side (a
    /// save gives a script another item id): unlike a forced request, one
    /// under way, even past `RETRY`, does not answer it, as it may list
    /// the contents from before. Asked once by the caller, never polled:
    /// each call while a request is under way asks for one more.
    pub fn refresh_contents(&mut self, world: &World, idx: usize) {
        let Some(id) = world.objects.get(idx).map(|o| o.full_id) else {
            return;
        };
        let inv = self.contents.objects.entry(id).or_default();
        let outstanding = inv.loading;
        if outstanding && inv.requested.is_some_and(|t| t.elapsed() < RETRY) {
            inv.again = true;
            return;
        }
        self.request_contents(world, idx, true);
        if outstanding && let Some(inv) = self.contents.objects.get_mut(&id) {
            inv.again = true;
        }
    }

    /// NetEvent::TaskInventory.
    pub fn on_task_inventory(&mut self, world: &World, object_id: Uuid, serial: Option<i16>, items: Vec<TaskItem>) {
        let inv = self.contents.objects.entry(object_id).or_default();
        // LLViewerObject::fetchInventoryFromCapCoro: every listing is loaded,
        // and one older than the last (its serial lower), as answers can
        // come out of order, is asked for once more: it does not settle the
        // contents. Holding it back could keep a change of the contents (a
        // copy permission) from the windows that check them, should the
        // simulator's serial have gone back. Its serial is the one to
        // compare with from then on, so a serial that went back is asked
        // for once and not in a loop. The serial is 16 bits and wraps, so
        // "older" is a wrapping difference, where they compare plainly. An
        // answer without its serial leaves it as it was.
        if let Some(serial) = serial {
            if let Some(last) = inv.loaded_serial
                && serial.wrapping_sub(last) < 0
            {
                log::info!("contents of {object_id}: a listing of serial {serial} came after serial {last}: asked once more");
                inv.again = true;
            }
            inv.serial = serial;
            inv.loaded_serial = Some(serial);
        }
        inv.items = items;
        inv.loading = false;
        inv.error = false;
        inv.generation = inv.generation.wrapping_add(1);
        let again = std::mem::take(&mut inv.again);
        // A newer successful listing supersedes an earlier request error.
        if let Some(job) = self.replacement.job.as_mut()
            && job.inventory_error.as_ref().is_some_and(|(id, _)| *id == object_id)
        {
            job.inventory_error = None;
        }
        if std::mem::take(&mut inv.reset_pending)
            && let Some(idx) = world.objects.index_of_uuid(&object_id)
        {
            self.reset_scripts_of(world, idx);
        }
        // ask whether the scripts run (LLPanelObjectInventory shows it)
        let scripts: Vec<Uuid> = self.contents.objects[&object_id]
            .items
            .iter()
            .filter(|i| i.asset_type == AT_LSL_TEXT)
            .map(|i| i.item_id)
            .collect();
        if let Some(o) = world.objects.index_of_uuid(&object_id).and_then(|i| world.objects.get(i)) {
            let handle = o.key.region;
            for item_id in scripts.into_iter().take(64) {
                self.send(BuildCmd::GetScriptRunning {
                    handle,
                    object_id,
                    item_id,
                });
            }
        }
        if self.contents.objects.len() > 256 {
            let keep: Vec<Uuid> = self
                .selection
                .iter()
                .filter_map(|k| world.objects.index_of(k).and_then(|i| world.objects.get(i)).map(|o| o.full_id))
                .collect();
            let mut keep = keep;
            if let Some(job) = self.replacement.job.as_ref().filter(|job| !job.stage.terminal()) {
                keep.extend(job.inventory_ids());
            }
            if let Some(job) = self.ui.bulk.deep.as_ref() {
                keep.extend(job.objects());
            }
            keep.extend(self.contents.pinned.iter().copied());
            self.contents.objects.retain(|k, _| keep.contains(k));
        }
        if again && let Some(idx) = world.objects.index_of_uuid(&object_id) {
            self.request_contents(world, idx, true);
        }
    }

    /// Whether an item of the object `idx`'s contents opens in a preview
    /// (`actions::task_preview_allowed`), and RLVa lets it be seen.
    pub fn task_preview_allowed(&self, world: &World, idx: usize, item: &aurora_net::inventory::InvItem) -> bool {
        world.inventory.can_preview(item.asset_type) && self.task_preview_offered(world, idx, item)
    }

    /// Whether its Open entry shows: the permissions only. RLVa greys the
    /// entry out rather than hiding it (LLTaskInvFVBridge::buildContextMenu;
    /// `World::rlva_task_open_blocked`).
    pub fn task_preview_offered(&self, world: &World, idx: usize, item: &aurora_net::inventory::InvItem) -> bool {
        let group = world.groups.group(&item.group_id);
        crate::world::inventory::actions::task_preview_allowed(
            item,
            world.agent_id,
            group.is_some(),
            group.is_some_and(|g| g.powers & GP_OBJECT_MANIPULATE != 0),
            self.can_modify(world, idx),
            world.god_level,
        )
    }

    /// LLPanelContents::getState: may we add to / reset this object's contents?
    /// A god may, whatever the object (isGodlike() first); nobody may in a
    /// locked attachment or the restraining seat (`rlva_contents_locked`).
    pub fn contents_editable(&self, world: &World, idx: usize) -> bool {
        !world.rlva_contents_locked(idx) && self.contents_modifiable(world, idx)
    }

    /// An item already inside may be renamed, and its script run or
    /// stopped: refused in an attachment that cannot be taken off, not in
    /// the seat held by @unsit or @sittp
    /// (LLTaskInvFVBridge::isItemRenameable and renameItem,
    /// llpanelobjectinventory.cpp; LLLiveLSLEditor's Running box,
    /// llpreviewscript.cpp, and handle_selected_script_action,
    /// llviewermenu.cpp, test isLockedAttachment alone). The object's modify
    /// right is enough: a friend's object they let us modify counts (#3701).
    pub fn contents_items_editable(&self, world: &World, idx: usize) -> bool {
        !world.rlva_locked_attachment(idx) && self.contents_changeable(world, idx)
    }

    /// An item already inside may be deleted: LLTaskInvFVBridge::isItemRemovable
    /// (RLVa's locked attachment and restraining seat, then `permModify() ||
    /// permYouOwner()`) and removeItem, which removes only with `permModify()`
    /// (llpanelobjectinventory.cpp). The owner of an object they may not
    /// modify gets the entry greyed out rather than Firestorm's
    /// "CantModifyContentInNoModTask" after the click. Owning the object or
    /// being in its group is not asked, unlike New Script and Reset Scripts
    /// (`contents_editable`): a friend's object they let us modify counts
    /// (#3701).
    pub fn contents_removable(&self, world: &World, idx: usize) -> bool {
        !world.rlva_contents_locked(idx) && self.contents_changeable(world, idx)
    }

    /// The object's modify right alone (LLViewerObject::permModify), any
    /// object for a god: what changing an item already inside asks of the
    /// object, without RLVa's locks.
    pub fn contents_changeable(&self, world: &World, idx: usize) -> bool {
        if world.god_level > 0 {
            return world.objects.get(idx).is_some();
        }
        self.can_modify(world, idx)
    }

    /// `contents_editable` without RLVa's locks (the object's modify right,
    /// and owning it or being in its group): the properties of an item
    /// inside are changed whatever holds the object (LLSidepanelItemInfo has no lock
    /// test, llsidepaneliteminfo.cpp).
    pub fn contents_modifiable(&self, world: &World, idx: usize) -> bool {
        if world.god_level > 0 {
            return world.objects.get(idx).is_some();
        }
        if !self.can_modify(world, idx) {
            return false;
        }
        let Some(o) = world.objects.get(idx) else { return false };
        let Some(p) = self.props.get(&o.full_id) else {
            return o.owner_id == world.agent_id;
        };
        let member = !p.group_id.is_nil() && world.groups.is_member(&p.group_id);
        p.owner_id == world.agent_id || member
    }

    /// Whether the object's region makes new contents items itself
    /// (CreateTaskInventoryItem; LLPanelContents::getState enables "New
    /// Notecard" only then).
    pub fn contents_create_cap(world: &World, idx: usize) -> bool {
        world
            .objects
            .get(idx)
            .and_then(|o| world.regions.get(&o.key.region))
            .is_some_and(|r| r.caps.contains_key(CREATE_TASK_ITEM_CAP))
    }

    /// A new item of ours for the contents of `idx`, as
    /// LLPanelContents::createTaskInventoryItemHelper fills it: full rights
    /// for us, the creation defaults of its category added on its way out
    /// (`creation_permissions::Defaults::prepare`).
    fn new_task_item(world: &World, parent: Uuid, asset_type: i8, inv_type: i8, name: String, description: String) -> TaskItem {
        let now = now_unix();
        TaskItem {
            item_id: Uuid::nil(),
            parent_id: parent,
            creator_id: world.agent_id,
            owner_id: world.agent_id,
            base_mask: PERM_ALL,
            owner_mask: PERM_ALL,
            group_mask: 0,
            everyone_mask: 0,
            // ScriptsNextOwner* defaults: move and transfer
            next_owner_mask: perm::MOVE | perm::TRANSFER,
            asset_type,
            inv_type,
            sale_price: DEFAULT_PRICE,
            name,
            description,
            creation_date: now as i32,
            ..Default::default()
        }
    }

    /// "New script" (LLPanelContents::onNewScriptFlyoutCommit +
    /// createTaskInventoryItemHelper): the region writes its default script
    /// through CreateTaskInventoryItem, running, in Luau for SLua and Mono
    /// otherwise. Without the capability, RezScript of the same item
    /// (LLViewerObject::saveScript), which uses the active group,
    /// independent of the parcel's rez group (indra/newview/llviewerobject.cpp);
    /// an SLua script carries SST_LUA in its flags and the server then
    /// writes its default SLua script.
    pub fn new_script(&mut self, world: &World, idx: usize, lua: bool) {
        let Some(o) = world.objects.get(idx) else { return };
        let mut item = Self::new_task_item(
            world,
            o.full_id,
            AT_LSL_TEXT,
            IT_LSL,
            aurora_i18n::tr!("extra-new-script").into(),
            new_script_description(now_unix()),
        );
        item.flags = u32::from(lua);
        let (handle, local_id, object_id) = (o.key.region, o.key.local_id, o.full_id);
        if Self::contents_create_cap(world, idx) {
            self.create_task_item(handle, item);
            return;
        }
        self.send(BuildCmd::RezScript {
            handle,
            local_id,
            enabled: true,
            group_id: world.groups.active,
            item: Box::new(item),
        });
        self.contents_changed(object_id);
    }

    /// "New Notecard" (LLPanelContents::onNewNotecardCommit): only through
    /// CreateTaskInventoryItem, which writes the empty notecard; there is no
    /// fallback, the button is disabled without the capability.
    pub fn new_notecard(&mut self, world: &World, idx: usize) {
        let Some(o) = world.objects.get(idx) else { return };
        if !Self::contents_create_cap(world, idx) {
            return;
        }
        let item = Self::new_task_item(
            world,
            o.full_id,
            AT_NOTECARD,
            IT_NOTECARD,
            aurora_i18n::tr!("common-new-notecard").into(),
            new_item_description(now_unix(), "note card"),
        );
        self.create_task_item(o.key.region, item);
    }

    fn create_task_item(&mut self, handle: aurora_net::RegionHandle, item: TaskItem) {
        let tag = self.next_tag;
        self.next_tag += 1;
        self.caps.insert(tag, super::edits::CapPurpose::CreateTaskItem(item.parent_id));
        self.send(BuildCmd::CreateTaskItem {
            handle,
            item: Box::new(item),
            tag,
        });
    }

    /// The CreateTaskInventoryItem answer: on success the listing is asked
    /// again (LLViewerObject::createInventoryItemCoro: dirtyInventory +
    /// requestInventory); a failure is logged, like the Legacy Viewer, and
    /// also said in the status line.
    pub(super) fn on_task_item_created(&mut self, object_id: Uuid, result: Result<aurora_llsd::Llsd, String>) {
        match result {
            Ok(v) if aurora_net::task_inventory::create_item_succeeded(&v) => self.contents_changed(object_id),
            Ok(v) => {
                let message = v["message"].as_str().to_owned();
                log::warn!("CreateTaskInventoryItem failed: {message}");
                self.status = aurora_i18n::tr!("build-contents-create-failed", message = message);
            }
            Err(e) => {
                log::warn!("CreateTaskInventoryItem failed: {e}");
                self.status = aurora_i18n::tr!("build-contents-create-failed", message = e);
            }
        }
    }

    /// RemoveTaskInventory (LLViewerObject::removeInventory).
    pub fn remove_item(&mut self, world: &World, idx: usize, item_id: Uuid) {
        let Some(o) = world.objects.get(idx) else { return };
        let (handle, local_id, object_id) = (o.key.region, o.key.local_id, o.full_id);
        self.send(BuildCmd::RemoveTaskInventory { handle, local_id, item_id });
        if let Some(inv) = self.contents.objects.get_mut(&object_id) {
            inv.items.retain(|i| i.item_id != item_id);
        }
        self.contents_changed(object_id);
    }

    /// UpdateTaskInventory with a new name (LLTaskInvFVBridge::renameItem).
    /// Both the Contents panel and script editor use the same rename guards.
    pub fn rename_item(&mut self, world: &World, idx: usize, item_id: Uuid, name: &str) {
        if !self.contents_items_editable(world, idx) {
            return;
        }
        let Ok(name) = crate::world::inventory::actions::clean_name(name) else {
            return;
        };
        let Some(o) = world.objects.get(idx) else { return };
        let (handle, local_id, object_id) = (o.key.region, o.key.local_id, o.full_id);
        let Some(inv) = self.contents.objects.get_mut(&object_id) else {
            return;
        };
        let Some(item) = inv.items.iter_mut().find(|i| i.item_id == item_id && item_renameable(world, i)) else {
            return;
        };
        if item.name == name {
            return;
        }
        let before = std::mem::replace(&mut item.name, name);
        let item = Box::new(item.clone());
        if item.asset_type == AT_LSL_TEXT {
            self.contents.editor_renamed(object_id, &before, &item.name);
        }
        self.send(BuildCmd::UpdateTaskInventory { handle, local_id, item });
        self.contents_changed(object_id);
    }

    /// LLPreview::onCommit (indra/newview/llpreview.cpp): update metadata
    /// through UpdateTaskInventory, keeping the notecard asset unchanged.
    pub fn describe_item(&mut self, world: &World, idx: usize, item_id: Uuid, description: &str) {
        let Some(o) = world.objects.get(idx) else { return };
        let (handle, local_id, object_id) = (o.key.region, o.key.local_id, o.full_id);
        let Some(inv) = self.contents.objects.get_mut(&object_id) else {
            return;
        };
        let Some(item) = inv.items.iter_mut().find(|i| i.item_id == item_id) else {
            return;
        };
        item.description = description.chars().filter(|c| *c != '|').take(127).collect();
        let item = Box::new(item.clone());
        self.send(BuildCmd::UpdateTaskInventory { handle, local_id, item });
        self.contents_changed(object_id);
    }

    /// Aurora's selected-items menu uses the Open window's folder copy
    /// (LLFloaterOpenObject::moveToInventory), rather than sorting by type.
    pub fn copy_contents_to_inventory(&mut self, world: &World, idx: usize, items: &[TaskItem]) {
        let Some(o) = world.objects.get(idx) else { return };
        self.ui.requests.push(super::ui::Request::CopyContents {
            object: o.full_id,
            items: items.to_vec(),
        });
    }

    /// "Reset scripts": ScriptReset for every script of every selected
    /// object (the reset queue), listing them first when needed.
    pub fn reset_scripts(&mut self, world: &World) {
        let targets: Vec<usize> = if self.selection_linked {
            self.sel_prims(world)
        } else {
            self.linkset_prims(world)
        };
        for idx in targets {
            let Some(id) = world.objects.get(idx).map(|o| o.full_id) else {
                continue;
            };
            match self.contents.objects.get_mut(&id) {
                Some(inv) if !inv.loading && inv.requested.is_some() => self.reset_scripts_of(world, idx),
                _ => {
                    self.contents.objects.entry(id).or_default().reset_pending = true;
                    self.request_contents(world, idx, true);
                }
            }
        }
    }

    fn reset_scripts_of(&mut self, world: &World, idx: usize) {
        let Some(o) = world.objects.get(idx) else { return };
        let (handle, object_id) = (o.key.region, o.full_id);
        let scripts: Vec<Uuid> = self
            .contents
            .objects
            .get(&object_id)
            .map(|inv| {
                inv.items
                    .iter()
                    .filter(|i| i.asset_type == AT_LSL_TEXT)
                    .map(|i| i.item_id)
                    .collect()
            })
            .unwrap_or_default();
        for item_id in scripts {
            self.send(BuildCmd::ScriptReset {
                handle,
                object_id,
                item_id,
            });
        }
    }

    /// Script running / not running ("Running" of the menu).
    pub fn script_running_for_menu(&self, object_id: Uuid, item_id: Uuid) -> bool {
        self.script_running_wanted(object_id, item_id).unwrap_or(true)
    }

    /// What the script's running state is to be: a Run or Stop asked and not
    /// confirmed yet, else what the simulator last said; None when unknown.
    pub fn script_running_wanted(&self, object_id: Uuid, item_id: Uuid) -> Option<bool> {
        let key = (object_id, item_id);
        self.contents
            .pending_running_confirmation
            .get(&key)
            .map(|(running, ..)| *running)
            .or_else(|| self.contents.running.get(&key).map(|(running, _)| *running))
    }

    /// A Run or Stop asked from here and not confirmed yet, and when.
    pub fn script_running_asked(&self, object_id: Uuid, item_id: Uuid) -> Option<(bool, Instant)> {
        self.contents
            .pending_running_confirmation
            .get(&(object_id, item_id))
            .map(|&(running, _, asked)| (running, asked))
    }

    pub fn set_script_running(&mut self, world: &World, idx: usize, item_id: Uuid, running: bool) {
        let Some(o) = world.objects.get(idx) else { return };
        let (handle, object_id) = (o.key.region, o.full_id);
        self.contents
            .pending_running_confirmation
            .insert((object_id, item_id), (running, true, Instant::now()));
        self.send(BuildCmd::SetScriptRunning {
            handle,
            object_id,
            item_id,
            running,
        });
        self.send(BuildCmd::GetScriptRunning {
            handle,
            object_id,
            item_id,
        });
    }

    pub fn take_running_confirmation_retry(&mut self, object_id: Uuid, item_id: Uuid, running: bool) -> bool {
        let key = (object_id, item_id);
        let Some((expected, can_retry, asked)) = self.contents.pending_running_confirmation.get(&key).copied() else {
            return false;
        };
        if running == expected {
            self.contents.pending_running_confirmation.remove(&key);
            false
        } else if can_retry {
            self.contents.pending_running_confirmation.insert(key, (expected, false, asked));
            true
        } else {
            self.contents.pending_running_confirmation.remove(&key);
            false
        }
    }

    pub fn running_refused(&mut self, object_id: Uuid, item_id: Uuid, running: bool) {
        let key = (object_id, item_id);
        if self
            .contents
            .pending_running_confirmation
            .get(&key)
            .is_some_and(|(expected, ..)| *expected == running)
        {
            self.contents.pending_running_confirmation.remove(&key);
        }
    }

    /// Inventory dropped on the Contents tab, every item already accepted
    /// (`contents_drop::plan`): sent in order, no-copy items leaving the
    /// inventory (LLToolDragAndDrop::dropInventory / dropScript).
    pub fn drop_inventory(&mut self, world: &mut World, idx: usize, drops: Vec<super::contents_drop::ContentsDrop>) {
        let Some(object_id) = world.objects.get(idx).map(|o| o.full_id) else {
            return;
        };
        for drop in drops {
            self.send(drop.command);
            if let Some(id) = drop.consume {
                world.inventory.consume_item(id);
            }
        }
        self.contents_changed(object_id);
    }

    /// The object's contents changed on our side: list them again soon
    /// (the simulator sends new properties with a new serial).
    pub(crate) fn contents_changed(&mut self, object_id: Uuid) {
        if let Some(inv) = self.contents.objects.get_mut(&object_id) {
            inv.loading = false;
            inv.requested = None;
            inv.generation = inv.generation.wrapping_add(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_saves_are_counted_by_the_scripts_name() {
        let (object, item) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut contents = Contents::default();
        contents.objects.entry(object).or_default().items = vec![TaskItem {
            item_id: item,
            name: "Door".into(),
            ..TaskItem::default()
        }];
        contents.editor_saved(object, item);
        assert_eq!(
            (contents.editor_saves(object, "Door"), contents.editor_saves(object, "Lamp")),
            (1, 0)
        );
        // listed under another item id since: any of them may be the one
        contents.editor_saved(object, Uuid::from_u128(3));
        assert_eq!(
            (contents.editor_saves(object, "Door"), contents.editor_saves(object, "Lamp")),
            (2, 1)
        );
        assert_eq!(contents.editor_saves(Uuid::from_u128(4), "Door"), 0);
        // its new name keeps the count
        contents.editor_renamed(object, "Door", "Lamp");
        assert_eq!(contents.editor_saves(object, "Lamp"), 2);
        // a script with fewer saves takes that name too: none is hidden
        contents.editor_renamed(object, "Chair", "Lamp");
        assert_eq!(contents.editor_saves(object, "Lamp"), 2);
    }

    /// Our own change (a rename, a removal, a new item) moves the generation,
    /// so the Contents list rebuilds its cached order.
    #[test]
    fn our_own_change_bumps_the_listing_generation() {
        let mut tool = BuildTool::default();
        let object = Uuid::from_u128(7);
        tool.contents.objects.entry(object).or_default();
        let before = tool.contents.objects[&object].generation;
        tool.contents_changed(object);
        assert_eq!(tool.contents.objects[&object].generation, before.wrapping_add(1));
    }

    #[test]
    fn contents_asked_again_while_a_listing_is_under_way_are_asked_once_more() {
        let (world, mut build, idx) = fixture(true);
        let object = world.objects.get(idx).unwrap().full_id;
        let requests = |b: &BuildTool| {
            b.out
                .iter()
                .filter(|c| matches!(c, aurora_net::NetCommand::Build(BuildCmd::RequestTaskInventory { .. })))
                .count()
        };
        build.request_contents(&world, idx, true);
        // a save under way: asked again before the first answer came
        build.refresh_contents(&world, idx);
        assert_eq!(requests(&build), 1);
        assert!(!build.contents.objects[&object].settled());
        build.on_task_inventory(&world, object, Some(1), Vec::new());
        assert_eq!(requests(&build), 2, "the answer under way may predate the save");
        assert!(!build.contents.objects[&object].settled());
        build.on_task_inventory(&world, object, Some(2), Vec::new());
        assert_eq!(requests(&build), 2);
        assert!(build.contents.objects[&object].settled());
    }

    /// A listing that fails while another is asked for behind it leaves
    /// the contents settled as last listed: the queues go on, as before a
    /// request could wait behind another.
    #[test]
    fn a_failed_listing_with_one_waiting_behind_it_settles() {
        let (world, mut build, idx) = fixture(true);
        let object = world.objects.get(idx).unwrap().full_id;
        build.request_contents(&world, idx, true);
        build.refresh_contents(&world, idx);
        assert!(!build.contents.objects[&object].settled());
        build.replacement_task_inventory_error(object, "refused".into());
        assert!(build.contents.objects[&object].settled(), "nothing waits for an answer any more");
        assert!(build.contents.objects[&object].listing_failed());
        // a listing that comes after clears it
        build.request_contents(&world, idx, true);
        build.on_task_inventory(&world, object, Some(1), Vec::new());
        assert!(!build.contents.objects[&object].listing_failed());
    }

    /// A caller that polls with `force` until the listing comes (the
    /// deep permissions' `read`, the replacement's recovery) gets it: a
    /// forced request while one is under way is not asked once more.
    #[test]
    fn a_forced_request_polled_while_one_is_under_way_lets_the_answer_settle() {
        let (world, mut build, idx) = fixture(true);
        let object = world.objects.get(idx).unwrap().full_id;
        let requests = |b: &BuildTool| {
            b.out
                .iter()
                .filter(|c| matches!(c, aurora_net::NetCommand::Build(BuildCmd::RequestTaskInventory { .. })))
                .count()
        };
        build.request_contents(&world, idx, true);
        for _ in 0..3 {
            build.request_contents(&world, idx, true);
        }
        build.on_task_inventory(&world, object, Some(1), Vec::new());
        assert_eq!(requests(&build), 1);
        assert!(build.contents.objects[&object].settled());
    }

    /// A fresh listing asked while an older request is still unanswered
    /// past RETRY: the older answer may come first and list the contents
    /// from before, so it does not settle them.
    #[test]
    fn a_fresh_listing_past_retry_waits_for_an_answer_after_it() {
        let (world, mut build, idx) = fixture(true);
        let object = world.objects.get(idx).unwrap().full_id;
        let requests = |b: &BuildTool| {
            b.out
                .iter()
                .filter(|c| matches!(c, aurora_net::NetCommand::Build(BuildCmd::RequestTaskInventory { .. })))
                .count()
        };
        build.request_contents(&world, idx, true);
        let inv = build.contents.objects.get_mut(&object).expect("listing");
        inv.requested = Some(Instant::now() - RETRY - Duration::from_secs(1));
        build.refresh_contents(&world, idx);
        assert_eq!(requests(&build), 2);
        build.on_task_inventory(&world, object, Some(1), Vec::new());
        assert!(!build.contents.objects[&object].settled(), "it may answer the older request");
        assert_eq!(requests(&build), 3);
        build.on_task_inventory(&world, object, Some(2), Vec::new());
        assert!(build.contents.objects[&object].settled());
    }

    /// Answers out of order: a listing older than the one loaded (lower
    /// serial, from before a save) is loaded but does not settle the
    /// contents, which are asked for once more.
    #[test]
    fn an_older_listing_after_a_newer_one_is_asked_once_more() {
        let (world, mut build, idx) = fixture(true);
        let object = world.objects.get(idx).unwrap().full_id;
        let item = |n: u128| TaskItem {
            item_id: Uuid::from_u128(n),
            ..Default::default()
        };
        let requests = |b: &BuildTool| {
            b.out
                .iter()
                .filter(|c| matches!(c, aurora_net::NetCommand::Build(BuildCmd::RequestTaskInventory { .. })))
                .count()
        };
        let shown = |b: &BuildTool| b.contents.objects[&object].items[0].item_id.as_u128();
        let settled = |b: &BuildTool| b.contents.objects[&object].settled();
        build.request_contents(&world, idx, true);
        build.on_task_inventory(&world, object, Some(5), vec![item(2)]);
        assert!(settled(&build));
        // an older one: loaded, but asked once more before it is relied on
        let before = requests(&build);
        build.on_task_inventory(&world, object, Some(4), vec![item(1)]);
        assert_eq!((shown(&build), settled(&build), requests(&build)), (1, false, before + 1));
        build.on_task_inventory(&world, object, Some(5), vec![item(2)]);
        assert_eq!((shown(&build), settled(&build), requests(&build)), (2, true, before + 1));
        // the simulator's serial went back for good: its contents show at
        // once, and are asked for once, not in a loop
        build.on_task_inventory(&world, object, Some(0), vec![item(9)]);
        assert_eq!((shown(&build), settled(&build), requests(&build)), (9, false, before + 2));
        build.on_task_inventory(&world, object, Some(0), vec![item(9)]);
        assert_eq!((shown(&build), settled(&build), requests(&build)), (9, true, before + 2));
        // without its serial: loaded, the serial left as it was
        build.on_task_inventory(&world, object, None, vec![item(6)]);
        assert_eq!((shown(&build), settled(&build)), (6, true));
        assert_eq!(build.contents.objects[&object].serial, 0);
        // the serial wraps: 16 bits
        build.on_task_inventory(&world, object, Some(i16::MAX), vec![item(3)]);
        build.on_task_inventory(&world, object, Some(i16::MIN), vec![item(4)]);
        assert_eq!((shown(&build), settled(&build)), (4, true));
    }

    /// Trimming the listings keeps the objects a recompile works on.
    #[test]
    fn trimming_the_listings_keeps_the_pinned_objects() {
        let (world, mut build, idx) = fixture(true);
        let object = world.objects.get(idx).unwrap().full_id;
        let pinned = Uuid::from_u128(0x5eed);
        for n in 0..300u128 {
            build.contents.objects.entry(Uuid::from_u128(0x1000 + n)).or_default();
        }
        build.contents.objects.entry(pinned).or_default();
        build.contents.pinned = vec![pinned];
        build.on_task_inventory(&world, object, Some(1), Vec::new());
        assert!(build.contents.objects.contains_key(&pinned));
        assert!(!build.contents.objects.contains_key(&Uuid::from_u128(0x1000)));
    }

    /// A slow answer (past RETRY, a request sent anew after a save changed
    /// the serial) may list the contents from before the save: it does not
    /// settle them, the contents are asked once more.
    #[test]
    fn a_slow_answer_from_before_a_save_does_not_settle_the_contents() {
        let (world, mut build, idx) = fixture(true);
        let object = world.objects.get(idx).unwrap().full_id;
        let requests = |b: &BuildTool| {
            b.out
                .iter()
                .filter(|c| matches!(c, aurora_net::NetCommand::Build(BuildCmd::RequestTaskInventory { .. })))
                .count()
        };
        build.request_contents(&world, idx, true);
        // a save: asked again while the first is under way
        build.refresh_contents(&world, idx);
        // the first is slow: past RETRY, a request goes out again
        let inv = build.contents.objects.get_mut(&object).expect("listing");
        inv.requested = Some(Instant::now() - RETRY - Duration::from_secs(1));
        build.request_contents(&world, idx, true);
        assert_eq!(requests(&build), 2);
        // the first answer comes, from before the save: asked once more
        build.on_task_inventory(&world, object, Some(1), Vec::new());
        assert!(!build.contents.objects[&object].settled(), "it may predate the save");
        assert_eq!(requests(&build), 3);
        // an answer sent after the save settles them
        build.on_task_inventory(&world, object, Some(2), Vec::new());
        assert!(build.contents.objects[&object].settled());
    }

    #[test]
    fn script_description_date() {
        // 2023-11-14 22:13:20 UTC
        assert_eq!(new_script_description(1_700_000_000), "2023-11-14 22:13:20 lsl2 script");
    }

    fn fixture(cap: bool) -> (World, BuildTool, usize) {
        let mut world = World::new(std::sync::Arc::new(crate::scene::avatar::AvatarLibrary::load()));
        for event in crate::demo::events() {
            world.apply(event);
        }
        let idx = world.objects.index_of_uuid(&crate::demo::action_id(118)).unwrap();
        let region = world.objects.get(idx).unwrap().key.region;
        let caps = std::sync::Arc::make_mut(&mut world.regions.get_mut(&region).unwrap().caps);
        if cap {
            caps.insert(CREATE_TASK_ITEM_CAP.into(), "https://cap.invalid/create".into());
        } else {
            caps.remove(CREATE_TASK_ITEM_CAP);
        }
        (world, BuildTool::default(), idx)
    }

    fn created(tool: &BuildTool) -> Vec<(u64, TaskItem)> {
        tool.out
            .iter()
            .filter_map(|c| match c {
                aurora_net::NetCommand::Build(BuildCmd::CreateTaskItem { tag, item, .. }) => Some((*tag, (**item).clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn new_items_go_through_create_task_inventory_item_when_the_region_has_it() {
        let (world, mut tool, idx) = fixture(true);
        let object = world.objects.get(idx).unwrap().full_id;
        assert!(BuildTool::contents_create_cap(&world, idx));
        tool.new_notecard(&world, idx);
        tool.new_script(&world, idx, false);
        tool.new_script(&world, idx, true);
        let items = created(&tool);
        assert_eq!(items.len(), 3, "no RezScript next to the capability");
        assert!(
            !tool
                .out
                .iter()
                .any(|c| matches!(c, aurora_net::NetCommand::Build(BuildCmd::RezScript { .. })))
        );
        let (_, note) = &items[0];
        assert_eq!((note.asset_type, note.inv_type, note.flags), (AT_NOTECARD, IT_NOTECARD, 0));
        assert_eq!(note.name, aurora_i18n::tr!("common-new-notecard"));
        assert!(note.description.ends_with(" note card"));
        assert_eq!(
            (note.parent_id, note.owner_id, note.creator_id),
            (object, world.agent_id, world.agent_id)
        );
        assert_eq!((note.base_mask, note.owner_mask), (PERM_ALL, PERM_ALL));
        let (_, lsl) = &items[1];
        assert_eq!((lsl.asset_type, lsl.inv_type), (AT_LSL_TEXT, IT_LSL));
        assert!(!aurora_net::scripts::is_slua_item(lsl.flags));
        assert!(aurora_net::scripts::is_slua_item(items[2].1.flags));
        // the answers: success lists the contents again, a refusal says why
        tool.contents.objects.entry(object).or_default().requested = Some(Instant::now());
        tool.on_task_item_created(object, Ok(aurora_llsd::llsd_map! { "success" => true }));
        assert!(tool.contents.objects[&object].requested.is_none(), "listed again");
        tool.contents.objects.get_mut(&object).unwrap().requested = Some(Instant::now());
        tool.on_task_item_created(object, Ok(aurora_llsd::llsd_map! { "success" => false, "message" => "Denied" }));
        assert!(tool.contents.objects[&object].requested.is_some());
        assert!(tool.status.contains("Denied"));
        tool.on_task_item_created(object, Err("timeout".into()));
        assert!(tool.status.contains("timeout"));
    }

    #[test]
    fn task_item_rename_respects_effective_permissions() {
        let (mut world, _, _) = fixture(false);
        let me = Uuid::from_u128(1001);
        let other = Uuid::from_u128(1002);
        let group = Uuid::from_u128(1003);
        world.agent_id = me;
        world.god_level = 0;

        let mut item = TaskItem {
            owner_id: me,
            owner_mask: perm::MODIFY,
            ..Default::default()
        };

        // The owner may rename with Modify, but not without it.
        assert!(item_renameable(&world, &item));
        item.owner_mask = 0;
        assert!(!item_renameable(&world, &item));

        // Someone else's owner mask does not give us permission.
        item.owner_id = other;
        item.owner_mask = perm::MODIFY;
        assert!(!item_renameable(&world, &item));

        // Everyone's Modify permission does.
        item.everyone_mask = perm::MODIFY;
        assert!(item_renameable(&world, &item));
        item.everyone_mask = 0;

        // Group permission works only for a member.
        item.group_id = group;
        item.group_mask = perm::MODIFY;
        assert!(!item_renameable(&world, &item));

        world.groups.groups.push(aurora_net::GroupMembership {
            id: group,
            name: "Rename test".into(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        });

        assert!(item_renameable(&world, &item));
        item.group_mask = 0;
        assert!(!item_renameable(&world, &item));

        // Group-owned contents use owner rights only for a member with the
        // object-manipulation power (LLAgent::allowOperation with
        // GP_OBJECT_MANIPULATE); a member without it keeps the group's.
        // The item names the group as its owner here; the table test of
        // `actions::task_operation_mask` covers one that names nobody.
        item.group_owned = true;
        item.owner_id = group;
        item.owner_mask = perm::MODIFY;
        assert!(!item_renameable(&world, &item));
        world.groups.groups[0].powers = GP_OBJECT_MANIPULATE;
        assert!(item_renameable(&world, &item));
        world.groups.groups.clear();
        assert!(!item_renameable(&world, &item));

        // A friend who lets us modify their objects lends us their rights
        // (LLAgent::isGrantedProxy), on their own items only.
        world.social.friends.retain(|f| f.id != other);
        item.group_owned = false;
        item.owner_id = other;
        assert!(!item_renameable(&world, &item));
        world.social.friends.push(crate::world::social::Friend {
            id: other,
            online: true,
            rights_given: 0,
            rights_has: crate::world::social::rights::MODIFY_OBJECTS,
        });
        assert!(item_renameable(&world, &item));
        item.owner_mask = perm::COPY | perm::TRANSFER;
        assert!(!item_renameable(&world, &item), "no modify stays no modify");
        world.social.friends.last_mut().unwrap().rights_has = crate::world::social::rights::MAP_LOCATION;
        item.owner_mask = perm::MODIFY;
        assert!(!item_renameable(&world, &item), "only the modify right counts");

        // God-level access overrides the item mask, but not folders.
        world.god_level = 1;
        assert!(item_renameable(&world, &item));
        item.is_folder = true;
        assert!(!item_renameable(&world, &item));
    }

    #[test]
    fn deleting_and_renaming_inside_ask_only_the_objects_modify_right() {
        use crate::ui::context::flags::{OBJECT_ANY_OWNER, OBJECT_MODIFY, OBJECT_YOU_OWNER};
        let (mut world, mut tool, idx) = fixture(false);
        world.god_level = 0;
        let object = world.objects.get(idx).unwrap().full_id;
        let root = crate::build::root_of(&world, idx);
        let me = world.agent_id;
        let other = Uuid::from_u128(0xF00D);
        let group = Uuid::from_u128(0x6A);
        world.groups.groups.push(aurora_net::GroupMembership {
            id: group,
            name: "Contents test".into(),
            insignia: Uuid::nil(),
            powers: 0,
            accept_notices: true,
            list_in_profile: true,
            contribution: 0,
        });
        // (case, owner, group, object flags, new script / reset, delete, rename / run)
        let cases = [
            (
                "own, modify",
                me,
                Uuid::nil(),
                OBJECT_ANY_OWNER | OBJECT_YOU_OWNER | OBJECT_MODIFY,
                true,
                true,
                true,
            ),
            (
                "own, no modify",
                me,
                Uuid::nil(),
                OBJECT_ANY_OWNER | OBJECT_YOU_OWNER,
                false,
                false,
                false,
            ),
            (
                "our group's, modify",
                other,
                group,
                OBJECT_ANY_OWNER | OBJECT_MODIFY,
                true,
                true,
                true,
            ),
            (
                "someone else's, modify granted",
                other,
                Uuid::nil(),
                OBJECT_ANY_OWNER | OBJECT_MODIFY,
                false,
                true,
                true,
            ),
            (
                "someone else's, no modify",
                other,
                Uuid::nil(),
                OBJECT_ANY_OWNER,
                false,
                false,
                false,
            ),
        ];
        for (case, owner, group_id, flags, editable, removable, items) in cases {
            world.objects.get_mut(root).unwrap().update_flags = flags;
            tool.props.insert(
                object,
                aurora_net::build::ObjectProps {
                    object_id: object,
                    owner_id: owner,
                    group_id,
                    ..Default::default()
                },
            );
            assert_eq!(tool.contents_editable(&world, idx), editable, "{case}: new script");
            assert_eq!(tool.contents_removable(&world, idx), removable, "{case}: delete");
            assert_eq!(tool.contents_items_editable(&world, idx), items, "{case}: rename");
        }
    }

    #[test]
    fn task_rename_enforces_object_item_and_name_guards() {
        let (mut world, mut tool, idx) = fixture(false);
        let object = world.objects.get(idx).unwrap().full_id;
        let item_id = Uuid::from_u128(12345);

        tool.contents.objects.entry(object).or_default().items.push(TaskItem {
            item_id,
            name: "Original".into(),
            owner_mask: perm::MODIFY,
            ..Default::default()
        });

        // A permitted rename sends one task inventory update.
        world.god_level = 1;
        assert!(tool.contents_items_editable(&world, idx));
        tool.rename_item(&world, idx, item_id, "  Renamed  ");

        assert_eq!(tool.contents.objects[&object].items[0].name, "Renamed");
        assert_eq!(
            tool.out
                .iter()
                .filter(|command| matches!(
                    command,
                    aurora_net::NetCommand::Build(BuildCmd::UpdateTaskInventory { item, .. })
                        if item.item_id == item_id && item.name == "Renamed"
                ))
                .count(),
            1
        );
        tool.out.clear();

        // A god can rename an item without its Modify permission.
        tool.contents.objects.get_mut(&object).unwrap().items[0].owner_mask = 0;
        tool.rename_item(&world, idx, item_id, "God override");
        assert_eq!(tool.contents.objects[&object].items[0].name, "God override");
        assert_eq!(tool.out.len(), 1);
        tool.out.clear();

        tool.rename_item(&world, idx, item_id, "Renamed");
        assert_eq!(tool.contents.objects[&object].items[0].name, "Renamed");
        tool.out.clear();

        // Invalid, unchanged, and folder names must not be sent.
        tool.contents.objects.get_mut(&object).unwrap().items[0].owner_mask = perm::MODIFY;
        for name in ["", "Invalid|Name", "Bad\nName", "Renamed"] {
            tool.rename_item(&world, idx, item_id, name);
            assert_eq!(tool.contents.objects[&object].items[0].name, "Renamed");
            assert!(tool.out.is_empty());
        }

        tool.contents.objects.get_mut(&object).unwrap().items[0].is_folder = true;
        tool.rename_item(&world, idx, item_id, "Folder rename");
        assert!(tool.out.is_empty());
        tool.contents.objects.get_mut(&object).unwrap().items[0].is_folder = false;

        // Object-level permission is also required.
        world.god_level = 0;
        world.objects.get_mut(idx).unwrap().update_flags = 0;
        assert!(!tool.contents_items_editable(&world, idx));
        tool.rename_item(&world, idx, item_id, "Not allowed");
        assert_eq!(tool.contents.objects[&object].items[0].name, "Renamed");
        assert!(tool.out.is_empty());
    }

    #[test]
    fn without_the_capability_scripts_use_rez_script_and_notecards_are_not_made() {
        let (world, mut tool, idx) = fixture(false);
        assert!(!BuildTool::contents_create_cap(&world, idx));
        tool.new_notecard(&world, idx);
        assert!(tool.out.is_empty(), "New Notecard needs CreateTaskInventoryItem");
        tool.new_script(&world, idx, true);
        assert!(created(&tool).is_empty());
        assert!(tool.out.iter().any(|c| matches!(
            c,
            aurora_net::NetCommand::Build(BuildCmd::RezScript { enabled: true, item, .. })
                if aurora_net::scripts::is_slua_item(item.flags)
        )));
    }

    #[test]
    fn the_answer_of_a_creation_reaches_its_object() {
        let (mut world, mut tool, idx) = fixture(true);
        let object = world.objects.get(idx).unwrap().full_id;
        tool.new_notecard(&world, idx);
        let (tag, _) = created(&tool)[0];
        tool.contents.objects.entry(object).or_default().requested = Some(Instant::now());
        tool.on_cap_reply(&mut world, tag, Ok(aurora_llsd::llsd_map! { "success" => true }));
        assert!(tool.contents.objects[&object].requested.is_none());
        assert!(!tool.caps.contains_key(&tag));
    }
}
