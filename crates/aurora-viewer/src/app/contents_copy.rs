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
use aurora_net::build::{TaskMoveInterruption, TaskMoveProgress};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use uuid::Uuid;

#[cfg(test)]
#[path = "contents_copy_tests.rs"]
mod tests;

/// The items reach the inventory one by one after the moves; past this, the
/// outfit is left as it is.
const WEAR_TIMEOUT: Duration = Duration::from_secs(60);
// Unlike Firestorm's single burst (move_task_inventory_callback), Aurora paces
// original requests in the network session, refetches a stalled destination
// and stops after 60 seconds without new arrivals (#5250: simulator load rejections).
const COPY_TIMEOUT: Duration = Duration::from_secs(60);
// Arrival-confirmed batch size for mixed/no-copy transfers and Copy and wear.
const COPY_WINDOW: usize = 16;
const COPY_RECONCILE: Duration = Duration::from_secs(10);

/// Keep the per-item transfer path's recheck after a move confirmation and
/// after asynchronous folder creation: the current listing owns permissions.
fn refresh_copy(request: CopyRequest, build: &crate::build::BuildTool, world: &crate::world::World) -> Result<CopyRequest, String> {
    let listing = build.contents.objects.get(&request.object).map(|inv| inv.items.as_slice());
    refresh_copy_from(request, build, world, listing)
}

fn refresh_copy_from(
    mut request: CopyRequest,
    build: &crate::build::BuildTool,
    world: &crate::world::World,
    listing: Option<&[aurora_net::build::TaskItem]>,
) -> Result<CopyRequest, String> {
    use crate::build::task_inventory;
    if let Some(items) = listing {
        // A mixed transfer only needs the rows in its ready batch. Do not
        // rebuild a full source map for each arrival-confirmed submission.
        let selected = (request.items.len() < items.len()).then(|| request.items.iter().map(|item| item.item_id).collect::<HashSet<_>>());
        let current: HashMap<_, _> = items
            .iter()
            .filter(|item| selected.as_ref().is_none_or(|ids| ids.contains(&item.item_id)))
            .map(|item| (item.item_id, item))
            .collect();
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
    request.transfer.scripted |= listing.is_some_and(|items| items.iter().any(|item| item.asset_type == 10));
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
    main_region: Option<aurora_net::RegionHandle>,
    region_changed: bool,
}

/// MoveTaskInventory assigns new item IDs. Match destination records by name
/// and type, including multiplicity. A no-copy move also needs a source
/// listing that shows the original has left.
#[derive(Clone)]
struct PendingCopy {
    request: Uuid,
    folder: Uuid,
    name: String,
    source: CopyRequest,
    expected: HashMap<(String, i32, i32), usize>,
    unconfirmed: HashMap<(String, i32, i32), usize>,
    count: usize,
    // Requests staged once; actual dispatch attempts are tracked by the session.
    sent: usize,
    batch_start: usize,
    progress: Arc<TaskMoveProgress>,
    moved_sent: bool,
    moved_batch: Vec<Uuid>,
    source_read: SourceRead,
    active: bool,
    started: Option<Instant>,
    last_read: Option<Instant>,
    reported: Option<usize>,
    wear: Option<WearMode>,
    since: Instant,
    generation: Option<u64>,
    seen: HashSet<Uuid>,
    counted_dispatches: usize,
    matched: usize,
}

/// A confirmation read is retried only after its reply (including the
/// network request's timeout), not while its listing is on the way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SourceRead {
    Ready,
    Pending,
    Finished(Instant),
}

#[derive(Debug, PartialEq)]
enum CopyState {
    Pending,
    Complete,
    Unavailable,
    Interrupted,
    Timeout,
}

impl PendingCopy {
    fn timeout_message(&self) -> String {
        aurora_i18n::tr!(
            "contents-copy-timeout-unconfirmed",
            folder = self.name.as_str(),
            missing = self.count.saturating_sub(self.received()),
            count = self.count
        )
    }

    fn new(request: Uuid, folder: Uuid, source: &CopyRequest, now: Instant, main_region: Option<aurora_net::RegionHandle>) -> Self {
        let mut source = source.clone();
        source.items.retain(|item| !item.is_folder);
        let count = source.items.len();
        Self {
            request,
            folder,
            name: crate::build::task_inventory::contents_folder_name(&source.name),
            count,
            wear: source.wear,
            source,
            expected: HashMap::new(),
            unconfirmed: HashMap::new(),
            sent: 0,
            batch_start: 0,
            progress: Arc::new(TaskMoveProgress::new(count).with_main_region(main_region)),
            moved_sent: false,
            moved_batch: Vec::new(),
            source_read: SourceRead::Ready,
            active: false,
            started: None,
            last_read: None,
            reported: None,
            since: now,
            generation: None,
            seen: HashSet::new(),
            counted_dispatches: 0,
            matched: 0,
        }
    }

    fn activate(&mut self, now: Instant) {
        if !self.active {
            self.active = true;
            self.started = Some(now);
            self.since = now;
        }
    }

    fn batch(&self) -> Option<CopyRequest> {
        if !self.active || self.sent == self.count || self.progress.cancelled() {
            return None;
        }
        // Entirely copyable contents enter the network pacer in one submission.
        // Mixed/no-copy transfers and Copy and wear retain arrival-confirmed batches.
        let end = if self.wear.is_some() || !self.source.transfer.moved.is_empty() {
            if self.progress.dispatched() != self.sent || self.sent != self.received() {
                return None;
            }
            (self.sent + COPY_WINDOW).min(self.count)
        } else {
            self.count
        };
        Some(self.request_slice(self.sent..end))
    }

    fn request_slice(&self, range: std::ops::Range<usize>) -> CopyRequest {
        CopyRequest {
            object: self.source.object,
            name: self.source.name.clone(),
            items: self.source.items[range].to_vec(),
            transfer: self.source.transfer.clone(),
            wear: self.wear,
        }
    }

    fn record_batch(&mut self, batch: &CopyRequest, now: Instant) {
        if self.sent == 0 {
            self.since = now;
            self.last_read = None;
        }
        self.batch_start = self.sent;
        self.sent += batch.items.len();
        self.moved_sent |= !batch.transfer.moved.is_empty();
        self.moved_batch.extend(batch.transfer.moved.iter().copied());
        self.source_read = SourceRead::Ready;
        self.generation = None;
    }

    fn received(&self) -> usize {
        // The matching records might include any of the unverified moves.
        self.matched.saturating_sub(self.moved_batch.len()).max(self.batch_start)
    }

    fn source_read_due(&self, now: Instant) -> bool {
        !self.moved_batch.is_empty()
            && self.matched == self.sent
            && self.progress.dispatched() == self.sent
            && match self.source_read {
                SourceRead::Ready => true,
                SourceRead::Pending => false,
                SourceRead::Finished(last) => now.saturating_duration_since(last) >= COPY_RECONCILE,
            }
    }

    fn source_read_failed(&mut self, now: Instant) {
        if self.source_read == SourceRead::Pending {
            self.source_read = SourceRead::Finished(now);
        }
    }

    fn observe_source_listing(&mut self, items: &[aurora_net::build::TaskItem], now: Instant) {
        if self.source_read != SourceRead::Pending {
            return;
        }
        self.source_read = SourceRead::Finished(now);
        let before = self.moved_batch.len();
        self.moved_batch.retain(|id| items.iter().any(|item| item.item_id == *id));
        if self.moved_batch.len() < before {
            self.since = now;
        }
    }

    fn reconcile_due(&self, now: Instant, failed: bool) -> bool {
        self.active
            && (failed || self.progress.dispatched() > self.matched)
            && now.saturating_duration_since(self.since) >= COPY_RECONCILE
            && self
                .last_read
                .is_none_or(|last| now.saturating_duration_since(last) >= COPY_RECONCILE)
    }

    fn log_result(&self, state: &str, now: Instant) {
        log::info!(
            "contents copy result: state={state}, requested={}, received={}, dispatched={}, elapsed={:.3} s",
            self.count,
            self.received(),
            self.progress.dispatched(),
            now.saturating_duration_since(self.started.unwrap_or(self.since)).as_secs_f64()
        );
    }

    fn poll(&mut self, inv: &crate::world::inventory::Inventory, now: Instant) -> CopyState {
        let Some(folder) = inv.folders.get(&self.folder) else {
            return CopyState::Unavailable;
        };
        let dispatched = self.progress.dispatched().min(self.sent);
        for item in &self.source.items[self.counted_dispatches..dispatched] {
            let key = (item.name.clone(), i32::from(item.asset_type), i32::from(item.inv_type));
            if self.wear.is_some() {
                *self.expected.entry(key.clone()).or_default() += 1;
            }
            *self.unconfirmed.entry(key).or_default() += 1;
        }
        self.counted_dispatches = dispatched;
        if self.generation != Some(inv.generation) {
            let before = self.matched;
            // Destination IDs survive a resident moving an item out and back.
            // Keep one receipt per ID and cap each signature at the requests
            // already dispatched for it.
            for item in folder.items.iter().filter_map(|id| inv.items.get(id)) {
                if item.parent != self.folder || !self.seen.insert(item.id) {
                    continue;
                }
                let key = (item.name.clone(), item.asset_type, item.inv_type);
                if let Some(remaining) = self.unconfirmed.get_mut(&key)
                    && *remaining > 0
                {
                    *remaining -= 1;
                    self.matched += 1;
                }
            }
            if self.matched > before {
                self.since = now;
            }
            self.generation = Some(inv.generation);
        }
        if self.progress.dispatched() == self.count && self.received() == self.count {
            CopyState::Complete
        } else if self.progress.dispatched() < self.count && self.progress.cancelled() {
            CopyState::Interrupted
        } else if self.active && now.saturating_duration_since(self.since) >= COPY_TIMEOUT {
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
    expected: HashMap<(String, i32, i32), usize>,
    mode: WearMode,
    since: Instant,
}

impl ContentsCopies {
    // Aurora refuses duplicate requests while the original is pending; the
    // Firestorm has no equivalent refusal. A timed-out folder cannot send moves.
    fn object_pending(&self, object: Uuid) -> bool {
        self.confirm.as_ref().is_some_and(|confirm| confirm.request.object == object)
            || self
                .folders
                .values()
                .any(|creation| !creation.timed_out && creation.request.object == object)
            || self.copies.iter().any(|copy| copy.source.object == object)
    }

    pub(super) fn active_progress(&self) -> Option<Arc<TaskMoveProgress>> {
        let copy = self.copies.first()?;
        (copy.progress.dispatched() < copy.count && !copy.progress.cancelled()).then(|| Arc::clone(&copy.progress))
    }

    pub(super) fn recheck_dispatch_context(&mut self, world: &crate::world::World) {
        for creation in self.folders.values_mut() {
            creation.region_changed |= creation.main_region != world.main_region;
        }
        for copy in &self.copies {
            if !copy.progress.accepts_main_region(world.main_region) {
                copy.progress.interrupt(TaskMoveInterruption::CircuitChanged);
            } else if world.rlva.enabled()
                && copy.progress.dispatched() < copy.count
                && !copy.progress.cancelled()
                && !world
                    .objects
                    .index_of_uuid(&copy.source.object)
                    .is_some_and(|i| world.rlva_allows_task_contents(i))
            {
                copy.progress.interrupt(TaskMoveInterruption::Restricted);
            }
        }
    }

    pub(super) fn observe_source_listing(
        &mut self,
        build: &crate::build::BuildTool,
        world: &crate::world::World,
        object: Uuid,
        items: &[aurora_net::build::TaskItem],
        now: Instant,
    ) {
        let Some(copy) = self.copies.first_mut().filter(|copy| copy.source.object == object) else {
            return;
        };
        copy.observe_source_listing(items, now);
        let dispatched = copy.progress.dispatched();
        if dispatched < copy.sent && !copy.progress.cancelled() {
            let unsent = copy.request_slice(dispatched..copy.sent);
            let current = refresh_copy_from(unsent.clone(), build, world, Some(items));
            if !current.is_ok_and(|current| {
                batch_approval_covers(&unsent, &current)
                    && unsent
                        .items
                        .iter()
                        .all(|item| unsent.transfer.moved.contains(&item.item_id) == current.transfer.moved.contains(&item.item_id))
            }) {
                copy.progress.interrupt(TaskMoveInterruption::SourceChanged);
            }
        }
    }

    pub(super) fn source_read_failed(&mut self, object: Uuid, now: Instant) {
        if let Some(copy) = self.copies.first_mut().filter(|copy| copy.source.object == object) {
            copy.source_read_failed(now);
        }
    }

    /// A logged-out viewer cannot observe further inventory arrivals. Keep a
    /// final count without calling a fully dispatched transfer interrupted.
    pub(super) fn end_session(&mut self, build: &mut crate::build::BuildTool, inv: &crate::world::inventory::Inventory, now: Instant) {
        for mut copy in self.copies.drain(..) {
            if build.release_copy_source_read(copy.source.object) {
                build.contents_changed(copy.source.object);
            }
            copy.progress.interrupt(TaskMoveInterruption::SessionEnded);
            let state = copy.poll(inv, now);
            copy.progress.cancel();
            if state == CopyState::Pending {
                copy.log_result("SessionClosed", now);
            } else {
                copy.log_result(&format!("{state:?}"), now);
            }
        }
    }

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

fn batch_approval_covers(before: &CopyRequest, after: &CopyRequest) -> bool {
    copy_approval_covers(&before.transfer, &after.transfer)
        && before
            .items
            .iter()
            .zip(&after.items)
            .all(|(old, new)| !new.is_folder && old.name == new.name && old.asset_type == new.asset_type && old.inv_type == new.inv_type)
}

fn dispatch_contents_batch(
    build: &mut crate::build::BuildTool,
    world: &crate::world::World,
    folder: Uuid,
    batch: CopyRequest,
    progress: &Arc<TaskMoveProgress>,
) -> Result<CopyRequest, String> {
    if !rules::destination(&world.inventory, folder) {
        return Err(aurora_i18n::tr!("task-transfer-destination").to_owned());
    }
    let current = refresh_copy(batch.clone(), build, world)?;
    if !batch_approval_covers(&batch, &current) {
        return Err(aurora_i18n::tr!("task-transfer-unavailable").to_owned());
    }
    let batch = current;
    let (handle, local_id) = world
        .objects
        .index_of_uuid(&batch.object)
        .and_then(|i| world.objects.get(i))
        .map(|o| (o.key.region, o.key.local_id))
        .ok_or_else(|| aurora_i18n::tr!("task-transfer-source-gone").to_owned())?;
    progress.submit(batch.items.len());
    for item in &batch.items {
        build.send(aurora_net::build::BuildCmd::MoveTaskInventory {
            handle,
            local_id,
            item_id: item.item_id,
            folder_id: folder,
            progress: Some(Arc::clone(progress)),
        });
    }
    Ok(batch)
}

fn queue_copied_source_refresh(build: &mut crate::build::BuildTool, world: &crate::world::World, copy: &PendingCopy) -> bool {
    if copy.moved_sent
        && let Some(idx) = world.objects.index_of_uuid(&copy.source.object)
    {
        build.request_contents_for_copy(world, idx)
    } else {
        false
    }
}

impl App {
    pub(super) fn apply_contents_action(&mut self, action: ui::object_actions::ContentsAction) {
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
                for id in &ids {
                    self.build.remove_item(&self.world, idx, *id);
                }
                items.retain(|item| !ids.contains(&item.id));
                self.flush_build();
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
        if self.contents_copies.object_pending(request.object) {
            self.contents_copy_alert(aurora_i18n::tr!("contents-copy-already-pending").to_owned());
            return;
        }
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
    fn create_contents_folder(&mut self, request: CopyRequest) {
        if self.contents_copies.object_pending(request.object) {
            self.contents_copy_alert(aurora_i18n::tr!("contents-copy-already-pending").to_owned());
            return;
        }
        let id = Uuid::new_v4();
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
            return;
        }
        let change = match rules::create_folder(parent, &name) {
            Ok(change) => change,
            Err(reason) => {
                self.contents_copy_failed(id, reason);
                return;
            }
        };
        let Some(aurora_net::inventory::operations::Operation::Folder { id: folder, .. }) = change.operations.first() else {
            return;
        };
        log::info!("contents copy: folder for {} item(s) of {}", request.items.len(), request.object);
        self.contents_copies.folders.insert(
            id,
            FolderCreation {
                request,
                folder: *folder,
                since: Instant::now(),
                timed_out: false,
                main_region: self.world.main_region,
                region_changed: false,
            },
        );
        self.send(NetCommand::EditInventory { request: id, change });
    }

    /// The folder is there: schedule its contents using LLViewerObject::moveInventory's
    /// messages, but with Aurora's bounded pacing instead of the Firestorm burst.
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
        if creation.region_changed || creation.main_region != self.world.main_region {
            self.contents_copy_failed(id, aurora_i18n::tr!("contents-copy-circuit-changed").to_owned());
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
        if self.world.objects.index_of_uuid(&request.object).is_none() {
            self.contents_copy_failed(id, aurora_i18n::tr!("task-transfer-source-gone").to_owned());
            return;
        }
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
        if !self.contents_copies.copies.is_empty() {
            let name = crate::build::task_inventory::contents_folder_name(&request.name);
            self.inventory_ui
                .update_contents_copy(id, aurora_i18n::tr!("contents-copy-waiting", folder = name.as_str()), false);
        }
        self.contents_copies
            .copies
            .push(PendingCopy::new(id, folder, &request, Instant::now(), creation.main_region));
    }

    fn refresh_copied_source(&mut self, copy: &PendingCopy) {
        // A terminal copy no longer owns the read. If one is outstanding,
        // let its result refresh the contents instead of replacing it.
        let waiting = self.build.release_copy_source_read(copy.source.object);
        if copy.moved_sent
            && !waiting
            && let Some(idx) = self.world.objects.index_of_uuid(&copy.source.object)
        {
            self.build.contents_changed(copy.source.object);
            self.build.request_contents(&self.world, idx, true);
            self.flush_build();
        }
    }

    fn report_incomplete_copy(&mut self, copy: &PendingCopy, reason: &str) {
        self.contents_copy_failed(
            copy.request,
            aurora_i18n::tr!(
                "contents-copy-incomplete",
                folder = copy.name.as_str(),
                received = copy.received(),
                sent = copy.progress.dispatched(),
                count = copy.count,
                reason = reason
            ),
        );
    }

    fn advance_contents_copy(&mut self, now: Instant) {
        use crate::world::inventory::FetchState;
        let Some(copy) = self.contents_copies.copies.first_mut() else {
            return;
        };
        copy.activate(now);
        let folder = copy.folder;
        let state = self.world.inventory.folders.get(&folder).map(|f| f.state);
        if copy.reconcile_due(now, state == Some(FetchState::Failed)) {
            match state {
                Some(FetchState::Fetched) => {
                    self.world.inventory.mark_unread([folder]);
                    self.world.inventory.request(folder);
                    copy.last_read = Some(now);
                }
                Some(FetchState::Failed) => {
                    self.world.inventory.retry(folder);
                    copy.last_read = Some(now);
                }
                _ => {}
            }
        }
        if copy.source_read_due(now) && queue_copied_source_refresh(&mut self.build, &self.world, copy) {
            copy.source_read = SourceRead::Pending;
            self.flush_build();
            return;
        }
        let Some(batch) = copy.batch() else {
            return;
        };
        match dispatch_contents_batch(&mut self.build, &self.world, folder, batch, &copy.progress) {
            Ok(batch) => {
                self.contents_copies.copies[0].record_batch(&batch, now);
                self.flush_build();
            }
            Err(reason) => {
                let copy = self.contents_copies.copies.remove(0);
                copy.progress.cancel();
                copy.log_result("Unavailable", now);
                self.refresh_copied_source(&copy);
                self.report_incomplete_copy(&copy, &reason);
            }
        }
    }

    /// LLInventoryCopyAndWearObserver: the folder is worn once it holds as
    /// many items as the object gave.
    pub(super) fn contents_copy_tick(&mut self, now: Instant) {
        self.contents_copies.recheck_dispatch_context(&self.world);
        self.inventory_ui.expire_contents_notices(now);
        for (id, name) in self.contents_copies.expired_folders(now) {
            self.contents_copy_failed(id, aurora_i18n::tr!("contents-copy-folder-timeout", folder = name.as_str()));
        }
        for (copy, state) in self.contents_copies.poll(&self.world.inventory, now) {
            copy.progress.cancel();
            copy.log_result(&format!("{state:?}"), now);
            if state != CopyState::Complete {
                self.refresh_copied_source(&copy);
            }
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
                            expected: copy.expected,
                            mode,
                            since: now,
                        });
                    }
                }
                CopyState::Unavailable => self.report_incomplete_copy(&copy, aurora_i18n::tr!("contents-copy-destination-unavailable")),
                CopyState::Interrupted => {
                    let reason = match copy.progress.interruption() {
                        Some(TaskMoveInterruption::CircuitChanged) => aurora_i18n::tr!("contents-copy-circuit-changed"),
                        Some(TaskMoveInterruption::SessionEnded) => aurora_i18n::tr!("contents-copy-session-ended"),
                        Some(TaskMoveInterruption::Restricted) => aurora_i18n::tr!("contents-copy-restricted"),
                        Some(TaskMoveInterruption::SourceChanged) => aurora_i18n::tr!("task-transfer-unavailable"),
                        None => aurora_i18n::tr!("contents-copy-interrupted"),
                    };
                    self.report_incomplete_copy(&copy, reason);
                }
                CopyState::Timeout => self.contents_copy_failed(copy.request, copy.timeout_message()),
                CopyState::Pending => {}
            }
        }
        self.advance_contents_copy(now);
        if let Some(copy) = self.contents_copies.copies.first_mut()
            && copy.reported != Some(copy.received())
        {
            copy.reported = Some(copy.received());
            self.inventory_ui.update_contents_copy(
                copy.request,
                aurora_i18n::tr!(
                    "contents-copy-progress",
                    folder = copy.name.as_str(),
                    received = copy.received(),
                    count = copy.count
                ),
                true,
            );
        }
    }

    pub(super) fn contents_copy_wear_tick(&mut self, now: Instant) {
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
            let mut received = HashMap::new();
            let mut seen = HashSet::new();
            if let Some(folder) = inv.folders.get(&w.folder) {
                for item in folder.items.iter().filter_map(|id| inv.items.get(id)) {
                    if item.parent == w.folder && seen.insert(item.id) {
                        *received.entry((item.name.as_str(), item.asset_type, item.inv_type)).or_insert(0) += 1;
                    }
                }
            }
            let arrived = w
                .expected
                .iter()
                .map(|((name, asset, kind), count)| (*count).min(received.get(&(name.as_str(), *asset, *kind)).copied().unwrap_or(0)))
                .sum::<usize>();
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
