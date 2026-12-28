// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llfloateropenobject.cpp, newview/llfloateropenobject.h,
//   newview/llinventorybridge.cpp, newview/llinventoryobserver.cpp,
//   newview/llviewerobject.cpp, newview/llviewerobject.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! "Copy to inventory" of an object's contents: a new folder named after the
//! object, every item moved into it, then the folder worn on request. Port of
//! LLFloaterOpenObject::moveToInventory / callbackCreateInventoryCategory,
//! move_inv_category_world_to_agent and LLInventoryCopyAndWearObserver
//! (indra/newview/llfloateropenobject.cpp, llinventorybridge.cpp,
//! llinventoryobserver.cpp, originally LGPL 2.1).

use super::*;
use crate::ui::object_actions::{CopyConfirm, CopyRequest};
use crate::world::appearance::{FT_CLOTHING, WearMode};
use crate::world::inventory::actions as rules;
use crate::world::notifications::{Data, Kind};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

#[cfg(test)]
#[path = "contents_copy_tests.rs"]
mod tests;

/// The items reach the inventory one by one after the moves; past this, the
/// outfit is left as it is.
const WEAR_TIMEOUT: Duration = Duration::from_secs(60);
const COPY_TIMEOUT: Duration = Duration::from_secs(60);

/// Keep the per-item transfer path's recheck after a move confirmation and
/// after asynchronous folder creation: the current listing owns permissions.
fn refresh_copy(mut request: CopyRequest, build: &crate::build::BuildTool, world: &crate::world::World) -> Result<CopyRequest, String> {
    use crate::build::task_inventory;
    if let Some(inv) = build.contents.objects.get(&request.object) {
        let current: HashMap<_, _> = inv.items.iter().map(|item| (item.item_id, item)).collect();
        for item in &mut request.items {
            *item = (*current
                .get(&item.item_id)
                .ok_or_else(|| aurora_i18n::tr!("task-transfer-unavailable").to_owned())?)
            .clone();
        }
    }
    request.transfer = task_inventory::contents_transfer(
        world,
        request.object,
        &request.items,
        task_inventory::owned(world, request.object, build.props.get(&request.object)),
    )?;
    request.transfer.scripted |= build
        .contents
        .objects
        .get(&request.object)
        .is_some_and(|inv| inv.items.iter().any(|item| item.asset_type == 10));
    Ok(request)
}

fn copy_approval_covers(
    before: &crate::build::task_inventory::ContentsTransfer,
    after: &crate::build::task_inventory::ContentsTransfer,
) -> bool {
    if after.moved.is_empty() {
        return true;
    }
    let approved: HashSet<_> = before.moved.iter().copied().collect();
    after.moved.iter().all(|item| approved.contains(item)) && (!after.scripted || before.scripted)
}

#[derive(Default)]
pub(super) struct ContentsCopies {
    /// A copy that moves no-copy items, waiting for the user's answer.
    pub confirm: Option<CopyConfirm>,
    /// Folder creations on their way, by request: the copy and the
    /// folder's id as asked.
    folders: HashMap<Uuid, FolderCreation>,
    copies: Vec<PendingCopy>,
    /// Folders to wear once all their items are in.
    wear: Vec<Wear>,
}

struct FolderCreation {
    request: CopyRequest,
    folder: Uuid,
    since: Instant,
    timed_out: bool,
}

/// MoveTaskInventory assigns new item IDs. Match the destination's actual
/// records by name and type, including multiplicity, rather than counting
/// unrelated entries or trusting a folder's advertised descendant count.
#[derive(Clone)]
struct PendingCopy {
    request: Uuid,
    folder: Uuid,
    name: String,
    expected: HashMap<(String, i32, i32), usize>,
    count: usize,
    wear: Option<WearMode>,
    since: Instant,
    generation: Option<u64>,
    arrived: usize,
}

#[derive(Debug, PartialEq)]
enum CopyState {
    Pending,
    Complete,
    Unavailable,
    Timeout,
}

impl PendingCopy {
    fn new(request: Uuid, folder: Uuid, source: &CopyRequest, now: Instant) -> Self {
        let mut expected = HashMap::new();
        let mut count = 0;
        for item in source.items.iter().filter(|item| !item.is_folder) {
            *expected
                .entry((item.name.clone(), i32::from(item.asset_type), i32::from(item.inv_type)))
                .or_default() += 1;
            count += 1;
        }
        Self {
            request,
            folder,
            name: crate::build::task_inventory::contents_folder_name(&source.name),
            expected,
            count,
            wear: source.wear,
            since: now,
            generation: None,
            arrived: 0,
        }
    }

    fn poll(&mut self, inv: &crate::world::inventory::Inventory, now: Instant) -> CopyState {
        use crate::world::inventory::FetchState;
        let Some(folder) = inv.folders.get(&self.folder) else {
            return CopyState::Unavailable;
        };
        if folder.state == FetchState::Failed {
            return CopyState::Unavailable;
        }
        if self.generation != Some(inv.generation) {
            let mut received = HashMap::new();
            let mut seen = std::collections::HashSet::new();
            for item in folder
                .items
                .iter()
                .filter(|id| seen.insert(**id))
                .filter_map(|id| inv.items.get(id))
            {
                if item.parent == self.folder {
                    *received
                        .entry((item.name.clone(), item.asset_type, item.inv_type))
                        .or_insert(0usize) += 1;
                }
            }
            self.arrived = self
                .expected
                .iter()
                .map(|(key, count)| (*count).min(received.get(key).copied().unwrap_or(0)))
                .sum();
            self.generation = Some(inv.generation);
        }
        if folder.state == FetchState::Fetched && self.arrived == self.count {
            CopyState::Complete
        } else if now.saturating_duration_since(self.since) >= COPY_TIMEOUT {
            CopyState::Timeout
        } else {
            CopyState::Pending
        }
    }
}

struct Wear {
    folder: Uuid,
    name: String,
    count: usize,
    mode: WearMode,
    since: Instant,
}

impl ContentsCopies {
    pub fn owns(&self, request: Uuid) -> bool {
        self.folders.contains_key(&request)
    }

    fn expired_folders(&mut self, now: Instant) -> Vec<(Uuid, String)> {
        self.folders
            .iter_mut()
            .filter_map(|(id, creation)| {
                if !creation.timed_out && now.saturating_duration_since(creation.since) >= COPY_TIMEOUT {
                    creation.timed_out = true;
                    Some((*id, crate::build::task_inventory::contents_folder_name(&creation.request.name)))
                } else {
                    None
                }
            })
            .collect()
    }

    fn poll(&mut self, inv: &crate::world::inventory::Inventory, now: Instant) -> Vec<(PendingCopy, CopyState)> {
        let mut finished = Vec::new();
        self.copies.retain_mut(|copy| {
            let state = copy.poll(inv, now);
            if state == CopyState::Pending {
                true
            } else {
                finished.push((copy.clone(), state));
                false
            }
        });
        finished
    }
}

impl App {
    /// Removes items listed in the Open window (asked or confirmed):
    /// `contents_delete::delete_open_now`, then the window's selection
    /// empties, only now, so a Cancel keeps it, as in Firestorm.
    fn remove_open_contents(&mut self, object: uuid::Uuid, ids: &[uuid::Uuid]) -> Result<(), String> {
        let mut open = self.interactions.contents.as_mut();
        let done = crate::build::ui::contents_delete::delete_open_now(&mut self.build, &self.world, open.as_deref_mut(), object, ids)
            .map_err(|refused| refused.text().to_owned())?;
        if !done && open.as_ref().is_some_and(|contents| !matches!(&contents.result, Some(Ok(_)))) {
            return Err(aurora_i18n::tr!("build-contents-delete-unavailable").to_owned());
        }
        if done {
            ui::object_actions::contents_deselect(&self.egui_ctx, object);
            self.flush_build();
        }
        Ok(())
    }

    /// The DeleteItems dialog of an object's contents, whichever window
    /// asked it, drawn each frame (the Open window lives without the build
    /// floater). "Do not show again" turns the inventory's confirmation off,
    /// as the shared ignore box does in Firestorm. A question whose window
    /// closed goes with it.
    pub(super) fn contents_delete_dialog(&mut self, ctx: &egui::Context) {
        use crate::build::ui::contents_delete;
        self.build.confirm_contents_delete = self.settings.inventory.confirm_delete;
        let open_window = self.interactions.contents.as_ref().map(|c| c.target.object);
        contents_delete::drop_if_window_gone(&mut self.build, &self.world, open_window);
        let Some(delete) = contents_delete::show(ctx, &self.palette, &mut self.build) else {
            return;
        };
        if delete.dont_ask {
            self.settings.inventory.confirm_delete = false;
            self.settings.save();
        }
        let done = if delete.open_window {
            self.remove_open_contents(delete.object, &delete.items)
        } else {
            let done = contents_delete::delete_now(&mut self.build, &self.world, delete.object, &delete.items)
                .map_err(|refused| refused.text().to_owned());
            self.flush_build();
            done
        };
        if let Err(reason) = done {
            self.contents_copy_alert(reason);
        }
    }

    pub(super) fn apply_contents_action(&mut self, action: ui::object_actions::ContentsAction) {
        self.build.confirm_contents_delete = self.settings.inventory.confirm_delete;
        use ui::object_actions::ContentsAction;
        match action {
            ContentsAction::Script(object, item) => self.open_script(aurora_net::scripts::ScriptTarget { object, item }),
            ContentsAction::Notecard(object, item) => self.open_task_notecard(object, item),
            ContentsAction::Copy(request) => self.copy_contents(*request),
            ContentsAction::Take(object, items) => self.copy_selected_contents(object, items),
            ContentsAction::Remove(object, ids) => {
                let Some(idx) = self.world.objects.index_of_uuid(&object) else {
                    return;
                };
                if !self.build.contents_removable(&self.world, idx) {
                    return;
                }
                let Some(c) = self.interactions.contents.as_mut().filter(|c| c.target.object == object) else {
                    return;
                };
                let Some(Ok(items)) = &mut c.result else { return };
                if !ids.iter().all(|id| items.iter().any(|item| item.id == *id)) {
                    return;
                }
                // the DeleteItems question first, as in Build › Contents
                // (build::ui::contents_delete)
                let name = match &ids[..] {
                    [one] => items
                        .iter()
                        .find(|item| item.id == *one)
                        .map(|item| item.name.clone())
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                let delete = crate::build::ui::contents_delete::ContentsDelete::new(object, ids, name, true);
                if let Some(now) = crate::build::ui::contents_delete::ask(&mut self.build, delete) {
                    // checked above: the object can be modified
                    if let Err(reason) = self.remove_open_contents(now.object, &now.items) {
                        self.contents_copy_alert(reason);
                    }
                }
            }
            ContentsAction::Drop(object, ids, ctrl) => {
                let Some(idx) = self.world.objects.index_of_uuid(&object) else {
                    return;
                };
                match crate::build::contents_drop::plan(&self.world, &ids, idx, ctrl, crate::build::contents_drop::Target::Panel) {
                    Ok(drops) => {
                        self.build.drop_inventory(&mut self.world, idx, drops);
                        self.build.request_contents(&self.world, idx, true);
                        self.flush_build();
                    }
                    Err(reason) => self.contents_copy_alert(crate::build::contents_drop::reason_text(reason).into()),
                }
            }
        }
    }

    fn contents_copy_alert(&mut self, text: String) {
        self.world
            .notifications
            .push(Kind::Alert, aurora_i18n::tr!("common-object-contents").to_owned(), text, Data::None);
    }

    fn contents_copy_failed(&mut self, request: Uuid, text: String) {
        self.mcp_on_contents_copy_failed(request, text.clone());
        self.inventory_ui.finish_contents_copy(request, text.clone(), false, Instant::now());
        self.contents_copy_alert(text);
    }

    pub(super) fn copy_selected_contents(&mut self, object: Uuid, items: Vec<aurora_net::build::TaskItem>) {
        let props = self.build.props.get(&object).or_else(|| self.interactions.props.get(&object));
        match ui::object_actions::task_copy_request(object, items, props, &self.world) {
            Ok(request) => self.copy_contents(request),
            Err(reason) => self.contents_copy_alert(reason),
        }
    }

    /// The contents copy: the move warning first when no-copy
    /// items leave the object (warn_move_inventory), then the folder.
    pub(super) fn copy_contents(&mut self, request: CopyRequest) {
        let request = match refresh_copy(request, &self.build, &self.world) {
            Ok(request) => request,
            Err(reason) => {
                self.contents_copy_alert(reason);
                return;
            }
        };
        if !request.transfer.moved.is_empty() {
            let prefs = &self.settings.inventory;
            let warn = if request.transfer.scripted {
                prefs.warn_scripted_task_move
            } else {
                prefs.warn_task_move
            };
            if warn {
                self.contents_copies.confirm = Some(CopyConfirm { request, ignore: false });
                return;
            }
        }
        self.create_contents_folder(request);
    }

    pub(super) fn contents_copy_confirmed(&mut self, mut confirm: CopyConfirm) {
        let before = confirm.request.transfer.clone();
        confirm.request = match refresh_copy(confirm.request, &self.build, &self.world) {
            Ok(request) => request,
            Err(reason) => {
                self.contents_copy_alert(reason);
                return;
            }
        };
        if !copy_approval_covers(&before, &confirm.request.transfer) {
            self.copy_contents(confirm.request);
            return;
        }
        if confirm.ignore {
            let prefs = &mut self.settings.inventory;
            if confirm.request.transfer.scripted {
                prefs.warn_scripted_task_move = false;
            } else {
                prefs.warn_task_move = false;
            }
            self.settings.save();
        }
        self.create_contents_folder(confirm.request);
    }

    /// createNewCategory under the root, or under Clothing for a copy to wear.
    /// MCP (object_copy_contents_to_inventory): "Copy to Inventory" without the
    /// move warning (the agent asked for exactly this; no-copy items move, as
    /// in the window). Answers the copy request id (so MCP awaits the real
    /// folder id or failure), or why it cannot start.
    pub(crate) fn mcp_copy_contents(
        &mut self,
        object: Uuid,
        name: String,
        items: Vec<aurora_net::build::TaskItem>,
    ) -> Result<Uuid, String> {
        let request = CopyRequest {
            object,
            name,
            items,
            transfer: crate::build::task_inventory::ContentsTransfer {
                moved: Vec::new(),
                scripted: false,
            },
            wear: None,
        };
        let request = refresh_copy(request, &self.build, &self.world)?;
        let id = Uuid::new_v4();
        self.mcp_bridge.mcp_owned_copy_requests.insert(id);
        match self.create_contents_folder_with_id(id, request) {
            Some(created) => Ok(created),
            None => {
                self.mcp_bridge.mcp_owned_copy_requests.remove(&id);
                let reason = match self.mcp_bridge.early_copied_folders.remove(&id) {
                    Some(Err(reason)) => reason,
                    _ => "the folder could not be made".to_owned(),
                };
                Err(reason)
            }
        }
    }

    fn create_contents_folder(&mut self, request: CopyRequest) -> Option<Uuid> {
        self.create_contents_folder_with_id(Uuid::new_v4(), request)
    }

    fn create_contents_folder_with_id(&mut self, id: Uuid, request: CopyRequest) -> Option<Uuid> {
        let name = crate::build::task_inventory::contents_folder_name(&request.name);
        self.inventory_ui
            .begin_contents_copy(id, aurora_i18n::tr!("contents-copy-requested", folder = name.as_str()));
        let inv = &self.world.inventory;
        let parent = if request.wear.is_some() {
            crate::world::appearance::system_folder(inv, FT_CLOTHING).unwrap_or(inv.root)
        } else {
            inv.root
        };
        if !rules::destination(inv, parent) {
            self.contents_copy_failed(id, aurora_i18n::tr!("task-transfer-destination").to_owned());
            return None;
        }
        let change = match rules::create_folder(parent, &name) {
            Ok(change) => change,
            Err(reason) => {
                self.contents_copy_failed(id, reason);
                return None;
            }
        };
        let Some(aurora_net::inventory::operations::Operation::Folder { id: folder, .. }) = change.operations.first() else {
            return None;
        };
        log::info!("contents copy: folder for {} item(s) of {}", request.items.len(), request.object);
        self.contents_copies.folders.insert(
            id,
            FolderCreation {
                request,
                folder: *folder,
                since: Instant::now(),
                timed_out: false,
            },
        );
        self.send(NetCommand::EditInventory { request: id, change });
        Some(id)
    }

    /// The folder is there: every item goes into it (MoveTaskInventory, one
    /// per item, like LLViewerObject::moveInventory).
    pub(super) fn contents_copy_result(&mut self, id: Uuid, result: Result<aurora_net::inventory::operations::Reply, String>) {
        let Some(creation) = self.contents_copies.folders.remove(&id) else {
            return;
        };
        let request = creation.request;
        let asked = creation.folder;
        let reply = match result {
            Ok(reply) => reply,
            Err(reason) => {
                log::warn!("contents copy: folder not created: {reason}");
                if !creation.timed_out {
                    self.contents_copy_failed(id, aurora_i18n::tr!("contents-copy-failed", reason = reason));
                }
                return;
            }
        };
        let folder = reply.created.get(&asked).copied().unwrap_or(asked);
        self.world.inventory.remove(&reply.removed);
        self.world.inventory.apply(reply.contents);
        self.world.inventory.created_folders(reply.folders);
        // A late creation reply must not start moving no-copy contents after
        // the user has already been told this request timed out.
        if creation.timed_out {
            return;
        }
        let before = request.transfer.clone();
        let request = match refresh_copy(request, &self.build, &self.world) {
            Ok(request) if copy_approval_covers(&before, &request.transfer) => request,
            Ok(_) => {
                self.contents_copy_failed(id, aurora_i18n::tr!("task-transfer-unavailable").to_owned());
                return;
            }
            Err(reason) => {
                self.contents_copy_failed(id, reason);
                return;
            }
        };
        let Some((handle, local_id)) = self
            .world
            .objects
            .index_of_uuid(&request.object)
            .and_then(|i| self.world.objects.get(i))
            .map(|o| (o.key.region, o.key.local_id))
        else {
            self.contents_copy_failed(id, aurora_i18n::tr!("task-transfer-source-gone").to_owned());
            return;
        };
        let items: Vec<_> = request.items.iter().filter(|item| !item.is_folder).collect();
        for item in &items {
            self.build.send(aurora_net::build::BuildCmd::MoveTaskInventory {
                handle,
                local_id,
                item_id: item.item_id,
                folder_id: folder,
            });
        }
        // the moved items leave the object: both lists forget them and the
        // next look reads the contents again
        if !request.transfer.moved.is_empty() {
            let moved = &request.transfer.moved;
            if let Some(inv) = self.build.contents.objects.get_mut(&request.object) {
                inv.items.retain(|i| !moved.contains(&i.item_id));
            }
            if let Some(c) = self.interactions.contents.as_mut().filter(|c| c.target.object == request.object)
                && let Some(Ok(items)) = c.result.as_mut()
            {
                items.retain(|item| !moved.contains(&item.id));
            }
            self.build.contents_changed(request.object);
        }
        self.flush_build();
        self.world.inventory.request(folder);
        // callbackMoveInventory: the new folder selected in the active
        // inventory panel, its tab and filters kept (#5646);
        // getActiveInventoryPanel takes the window in front, or opens the
        // inventory (auto_open) unless RLVa forbids it
        let main = self.inventory_ui.show_copied_folder_in_front(
            &self.egui_ctx,
            &self.world.inventory,
            &self.settings.inventory,
            folder,
            self.panels.inventory,
        );
        if main && !self.world.rlva.has("showinv") {
            ui::widgets::open_floater(&self.egui_ctx, "inventory", &mut self.panels.inventory);
        }
        self.contents_copies
            .copies
            .push(PendingCopy::new(id, folder, &request, Instant::now()));
        self.mcp_on_contents_copy_created(id, folder);
    }

    /// LLInventoryCopyAndWearObserver: the folder is worn once it holds as
    /// many items as the object gave.
    pub(super) fn contents_copy_tick(&mut self, now: Instant) {
        for (id, name) in self.contents_copies.expired_folders(now) {
            self.contents_copy_failed(id, aurora_i18n::tr!("contents-copy-folder-timeout", folder = name.as_str()));
        }
        for (copy, state) in self.contents_copies.poll(&self.world.inventory, now) {
            match state {
                CopyState::Complete => {
                    self.inventory_ui.finish_contents_copy(
                        copy.request,
                        aurora_i18n::tr!("contents-copy-complete", folder = copy.name.as_str(), count = copy.count),
                        true,
                        now,
                    );
                    if let Some(mode) = copy.wear {
                        self.contents_copies.wear.push(Wear {
                            folder: copy.folder,
                            name: copy.name,
                            count: copy.count,
                            mode,
                            since: now,
                        });
                    }
                }
                CopyState::Unavailable => self.contents_copy_failed(
                    copy.request,
                    aurora_i18n::tr!("contents-copy-unavailable", folder = copy.name.as_str()),
                ),
                CopyState::Timeout => self.contents_copy_failed(
                    copy.request,
                    aurora_i18n::tr!(
                        "contents-copy-timeout",
                        folder = copy.name.as_str(),
                        received = copy.arrived,
                        count = copy.count
                    ),
                ),
                CopyState::Pending => {}
            }
        }
        if self.contents_copies.wear.is_empty() {
            return;
        }
        let inv = &self.world.inventory;
        // one outfit change at a time: a wear sent meanwhile would be dropped
        let busy = self.appearance_ui.pending.is_some();
        let mut ready = Vec::new();
        let mut late = Vec::new();
        let mut fetch = Vec::new();
        self.contents_copies.wear.retain(|w| {
            let arrived = inv.folders.get(&w.folder).map_or(0, |f| f.items.len());
            let complete = crate::world::appearance::complete(inv, w.folder);
            if arrived >= w.count && !complete {
                fetch.push(w.folder);
            }
            if arrived >= w.count && complete && !busy && ready.is_empty() {
                ready.push((w.folder, w.mode));
                false
            } else if now.duration_since(w.since) > WEAR_TIMEOUT {
                log::warn!("contents copy: {arrived} of {} item(s) in the folder, outfit unchanged", w.count);
                late.push((w.name.clone(), arrived >= w.count && complete));
                false
            } else {
                true
            }
        });
        for folder in fetch {
            self.world.inventory.request(folder);
        }
        for (folder, mode) in ready {
            log::info!("contents copy: all items arrived, wearing the folder ({mode:?})");
            self.apply_appearance_action(crate::world::appearance::Action::WearContents { folder, mode });
        }
        for (name, copied) in late {
            self.contents_copy_alert(if copied {
                aurora_i18n::tr!("contents-copy-wear-busy", folder = name.as_str())
            } else {
                aurora_i18n::tr!("contents-copy-wear-timeout", folder = name.as_str())
            });
        }
    }

    /// `AURORA_DEMO_ACTIONS=open-copy|open-replace|open-add[-yes]`: the
    /// contents window's copy at frame 420, the move warning confirmed at
    /// 480 with `-yes`, the inventory opened on the new folder at 540.
    pub(super) fn demo_contents_copy(&mut self, mode: &str) {
        let (action, yes) = mode.strip_suffix("-yes").map_or((mode, false), |action| (action, true));
        let wear = match action {
            "copy" | "copy-timeout" | "selected-copy" => None,
            "replace" => Some(WearMode::ReplaceOutfit),
            "add" => Some(WearMode::Append),
            _ => return,
        };
        match self.frame_count {
            420 => {
                let Some(c) = &self.interactions.contents else { return };
                if action == "selected-copy" {
                    let object = c.target.object;
                    let Some(Ok(items)) = &c.result else { return };
                    let items: Vec<_> = items
                        .iter()
                        .map(|item| crate::build::task_inventory::from_inventory(object, item))
                        .collect();
                    if let Some(props) = self.interactions.props.get(&c.target.root) {
                        self.build.props.insert(object, props.clone());
                    }
                    self.build.on_task_inventory(&self.world, object, Some(1), items.clone());
                    // Leave the script out: different asset types still share
                    // the folder, and an unselected script keeps the warning.
                    let selected = items.into_iter().filter(|item| item.asset_type != 10).collect::<Vec<_>>();
                    log::info!("demo selected contents copy: {} item(s)", selected.len());
                    self.interactions.contents = None;
                    self.on_build_request(crate::build::ui::Request::CopyContents { object, items: selected });
                    return;
                }
                match crate::ui::object_actions::copy_request(c, self.interactions.props.get(&c.target.root), &self.world) {
                    Ok(request) => {
                        log::info!(
                            "demo contents copy: {} item(s), {} moved, wear {wear:?}",
                            request.items.len(),
                            request.transfer.moved.len()
                        );
                        self.interactions.contents = None;
                        self.copy_contents(CopyRequest { wear, ..request });
                    }
                    Err(reason) => log::warn!("demo contents copy refused: {reason}"),
                }
            }
            480 if yes => {
                if let Some(confirm) = self.contents_copies.confirm.take() {
                    self.contents_copy_confirmed(CopyConfirm { ignore: false, ..confirm });
                }
            }
            540 => ui::widgets::open_floater(&self.egui_ctx, "inventory", &mut self.panels.inventory),
            600 if action == "copy-timeout" => {
                for copy in &mut self.contents_copies.copies {
                    copy.since = Instant::now() - COPY_TIMEOUT;
                }
            }
            _ => {}
        }
    }
}
