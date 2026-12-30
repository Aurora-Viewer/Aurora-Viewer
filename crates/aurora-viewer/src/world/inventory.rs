// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llaisapi.cpp, newview/llfolderviewmodelinventory.cpp,
//   newview/llinventorymodel.cpp, newview/llinventorymodel.h,
//   newview/llinventorymodelbackgroundfetch.cpp,
//   newview/llinventorymodelbackgroundfetch.h,
//   newview/llpanelmaininventory.cpp, newview/llpanelmaininventory.h,
//   newview/llviewerinventory.cpp
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Client-side inventory model: login skeleton + lazily fetched folders.

use aurora_llsd::Llsd;
use aurora_net::inventory::{FolderContents, InvFolder, InvItem, parse_skeleton};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;
#[cfg(test)]
#[path = "inventory/tests.rs"]
mod action_tests;
pub mod actions;
pub mod asset_ids;
pub mod background;
mod common_folders;
pub mod demo;
pub mod items;
mod lost;
pub mod material_variants;
pub(crate) mod outgoing;
mod parents;
pub mod preview;
mod system;
pub mod trash_origins;
pub mod undo;
pub mod wearable;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FetchState {
    Unknown,
    Fetching,
    Fetched,
    Failed,
}

#[derive(Debug, Clone)]
pub struct Folder {
    pub info: InvFolder,
    pub children: Vec<Uuid>,
    pub items: Vec<Uuid>,
    pub state: FetchState,
    pub library: bool,
}

pub(crate) struct Readback {
    pub(crate) since: std::time::Instant,
    prior_read: bool,
}

#[derive(Default)]
pub struct Inventory {
    /// Root/system lookups retained until the inventory changes.
    pub(crate) system_folders: system::Cache,
    /// Full-permission assets retained until the inventory changes.
    pub(crate) full_assets: asset_ids::Cache,
    /// Session-only RLVa preview restrictions, shared by every inventory floater.
    pub rlva_preview_mask: u8,
    pub owner: Uuid,
    pub root: Uuid,
    pub lib_root: Uuid,
    pub lib_owner: Uuid,
    pub folders: HashMap<Uuid, Folder>,
    pub items: items::Items,
    pub(crate) outgoing: outgoing::Outgoing,
    /// Folders waiting to be fetched (id, library).
    pub queue: Vec<(Uuid, bool)>,
    /// Background reads cooling down. Automatic UI requests cannot bypass
    /// their retry owner; that owner releases them when the retry is due.
    pub(crate) retrying_folders: HashSet<Uuid>,
    /// Folders the simulator changed while a read of them was on its way:
    /// that read may predate the change, so they are read again (`read_again`).
    pub(crate) changed_while_read: HashSet<Uuid>,
    /// By folder whose read is on its way, what the simulator removed or
    /// moved elsewhere meanwhile: that read may still list it, and does not
    /// put it back.
    pub(crate) removed_while_read: HashMap<Uuid, HashSet<Uuid>>,
    /// The items the simulator removed, and until when an answer about one of
    /// them alone may be older than that (`drop_removed`).
    pub(crate) removed_items: HashMap<Uuid, std::time::Instant>,
    /// The simulator's moves to a folder not known yet, by entry: done once
    /// that folder is there (`settle_moves`).
    pub(crate) waiting_moves: HashMap<Uuid, WaitingMove>,
    /// Folders asked for while the cache file is being read (`hold_requests`).
    pub held: Option<Vec<Uuid>>,
    /// The common system folders were looked for this login (`take_common_folders`).
    pub(crate) common_folders_checked: bool,
    /// Bumped whenever folders or items change (cached views rebuild).
    pub generation: u64,
    /// Link originals the server answered do not exist: broken links, which outfits skip instead
    /// of waiting for them (LLViewerInventoryItem::getIsBrokenLink).
    pub missing_items: HashSet<Uuid>,
    /// When an unreadable original exhausted its current retry round.
    pub gave_up_at: HashMap<Uuid, std::time::Instant>,
    /// How many times each unreadable item was given up this session
    /// ([`ITEM_GIVE_UP_ROUNDS`]).
    pub give_up_rounds: HashMap<Uuid, u32>,
    /// Folders the server refuses even at depth 0: over its per-folder reply
    /// limit (the Legacy Viewer's InventoryLimitReachedAIS). Their direct
    /// items cannot be read; search and refresh do not ask again in a loop.
    pub too_big: HashSet<Uuid>,
    /// When each folder's last read failed (`shown_needs_fetch`).
    pub(crate) failed_at: HashMap<Uuid, std::time::Instant>,
    /// Folders a fresh read must reconcile after an unconfirmed change.
    pub(crate) readbacks: HashMap<Uuid, Readback>,
    /// Explicit refusals that retrying the same read cannot resolve.
    pub(crate) retry_refused: HashSet<Uuid>,
    /// Unread folders left by the watchdog after their parent's last sweep.
    pub(crate) unread_recovery: HashSet<Uuid>,
    pub(crate) loading_stalled: bool,
    pub(crate) loading_retry_at: Option<std::time::Instant>,
    /// Failed item reads (network, server error), by attempt.
    pub item_failures: HashMap<Uuid, u8>,
    /// The background walk has nothing left to read (`set_background_idle`).
    pub(crate) background_idle: bool,
    /// Items first learnt from the last accepted folder snapshot, for the
    /// session to drop its duplicate reads (`take_accepted_snapshot_items`).
    pub(crate) accepted_snapshot_items: Vec<Uuid>,
    /// Failed item reads to ask for again (`take_item_retry`).
    pub item_retries: HashSet<Uuid>,
    /// Items not in the inventory with a read on its way, and until when
    /// (`claim_item_reads`): one read such an item at a time, so a failure
    /// counts once. Keyed with whether it is a worn attachment's read,
    /// whose answer is filed differently (`AttachmentInventoryItems`).
    pub items_reading: HashMap<(Uuid, bool), std::time::Instant>,
    /// The listing folders the Marketplace data holds in place, set by the
    /// listings every frame (`marketplace::Holds`).
    pub listing_holds: super::marketplace::Holds,
    pub(crate) repaired_parents: HashMap<Uuid, Uuid>,
    pub(crate) pending_parent_repairs: HashSet<Uuid>,
    pub(crate) deferred_parents: HashMap<Uuid, parents::ItemSource>,
    pub(crate) parent_retry_generation: u64,
    pub(crate) repaired_folder_parents: HashMap<Uuid, Uuid>,
    pub(crate) pending_folder_repairs: HashSet<Uuid>,
    pub(crate) hierarchy_repaired: bool,
    pub(crate) deferred_lost_folders: bool,
    pub(crate) lost_folder_retry_generation: u64,
    /// Highest InventoryDescendents listing version received per folder.
    /// Used only for stale-listing rejection; the folder's confirmed
    /// `info.version` stays the complete-listing value used for cache
    /// certification.
    pub(crate) listing_versions: HashMap<Uuid, i32>,
    /// Folders whose contents completed while name/parent are still missing
    /// (a Descendents stub that never received its folder packet). Bounded
    /// recovery files them under Lost and Found so their items stay in the tree.
    pub(crate) unresolved_folder_metadata: HashSet<Uuid>,
    /// When each unresolved folder was first noticed, for the bounded wait
    /// before a Lost and Found move (`FOLDER_METADATA_WAIT`).
    pub(crate) unresolved_folder_since: HashMap<Uuid, std::time::Instant>,
    /// Unresolved folders for which a root re-list was already requested.
    pub(crate) unresolved_folder_recovery_asked: HashSet<Uuid>,
    /// Undo and redo of the session's inventory changes, shared by every
    /// inventory window (`undo`); a new login starts it empty.
    pub undo: undo::History,
    /// The folder each entry of the Trash came from (`trash_origins`),
    /// loaded for the account at login.
    pub trash_origins: trash_origins::TrashOrigins,
    /// The original each material variant was made from
    /// (`material_variants`), loaded for the account at login.
    pub material_variants: material_variants::MaterialVariants,
    /// The user names of the residents keyed calling cards name, once known
    /// (`name_calling_cards`): a card read again takes its name at once.
    pub(crate) card_names: HashMap<Uuid, String>,
    /// Keyed calling cards waiting for their resident's name.
    pub(crate) cards_to_name: HashSet<Uuid>,
}

/// A move of the simulator's to a folder not known yet.
#[derive(Debug, Clone)]
pub(crate) struct WaitingMove {
    from: Uuid,
    to: Uuid,
    folder: bool,
    name: Option<String>,
}

/// Failed read results before the automatic producer's retry budget ends.
/// Exhaustion does not establish that the original was deleted.
pub const ITEM_FETCH_ATTEMPTS: u8 = 3;
/// An item read unanswered this long no longer stops another read of it,
/// for each chunk of the read before the item's own: the chunks go one
/// after the other (session.rs `fetch_items`), each answered within its
/// timeout (AIS: AISAPI::HTTP_TIMEOUT, 180 s; FetchInventory2: 300 s), so
/// a claim outlasts its read and a failure counts once.
pub const ITEM_READ_DEADLINE: std::time::Duration = std::time::Duration::from_secs(320);
/// An item unreadable after its attempts (never answered missing) is read
/// again after this pause.
pub const ITEM_GIVE_UP: std::time::Duration = std::time::Duration::from_secs(600);
/// How many times a session an unreadable item is given up and then read
/// again; after the last, it stays unreadable until valid data arrives.
pub const ITEM_GIVE_UP_ROUNDS: u32 = 6;

/// The pause before a folder shown open whose read failed is asked for
/// again (`Inventory::shown_needs_fetch`).
pub const SHOWN_RETRY: std::time::Duration = std::time::Duration::from_secs(10);

/// How long a Descendents stub may wait for its own folder packet before
/// recovery files it under Lost and Found. The social poll that dispatches
/// parent repairs runs every 500 ms; this bound covers several polls so a
/// late BulkUpdateInventory can still restore the intended parent.
pub const FOLDER_METADATA_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

// v3 could store a no-copy original as removed even when the offer never
// reached a simulator. The folder version alone cannot distinguish that cache.
const CACHE_VERSION: i32 = 4;

fn first_id(v: &Llsd, key: &str) -> Uuid {
    v.at(0)[key].as_uuid()
}

impl Inventory {
    pub fn can_preview(&self, asset_type: i32) -> bool {
        self.rlva_preview_mask
            & match asset_type {
                0 => 1,
                7 => 2,
                10 => 4,
                _ => 0,
            }
            == 0
    }
    /// Check ancestry in O(depth), without finding system folders by a full
    /// inventory scan. The bound also rejects malformed parent cycles.
    pub fn in_folder_type(&self, id: Uuid, kind: i32) -> bool {
        let mut current = self.items.get(&id).map_or(id, |item| item.parent);
        for _ in 0..=self.folders.len() {
            let Some(folder) = self.folders.get(&current) else { return false };
            if folder.info.type_default == kind {
                return true;
            }
            current = folder.info.parent;
        }
        false
    }
    /// Consume one original immediately after a reliable rez/drop is queued.
    /// Touch only its folder, rather than scanning the whole inventory.
    /// A failed rez is restored by the simulator's inventory update.
    pub fn consume_item(&mut self, id: Uuid) {
        self.repaired_parents.remove(&id);
        self.pending_parent_repairs.remove(&id);
        self.deferred_parents.remove(&id);
        if let Some(item) = self.items.remove(&id) {
            if let Some(folder) = self.folders.get_mut(&item.parent) {
                folder.items.retain(|other| *other != id);
            }
            self.generation += 1;
        }
    }
    pub fn from_login(raw: &Llsd) -> Inventory {
        let mut inv = Inventory {
            owner: raw["agent_id"].as_uuid(),
            root: first_id(&raw["inventory-root"], "folder_id"),
            lib_root: first_id(&raw["inventory-lib-root"], "folder_id"),
            lib_owner: first_id(&raw["inventory-lib-owner"], "agent_id"),
            ..Default::default()
        };
        inv.add_folders(parse_skeleton(&raw["inventory-skeleton"]), false);
        inv.add_folders(parse_skeleton(&raw["inventory-skel-lib"]), true);
        inv
    }

    pub(crate) fn add_folders(&mut self, list: Vec<InvFolder>, library: bool) {
        for f in list {
            self.upsert_folder(f, library);
        }
        // rebuild child lists
        let ids: Vec<(Uuid, Uuid)> = self.folders.values().map(|f| (f.info.id, f.info.parent)).collect();
        for f in self.folders.values_mut() {
            f.children.clear();
        }
        for (id, parent) in ids {
            if let Some(p) = self.folders.get_mut(&parent)
                && !p.children.contains(&id)
            {
                p.children.push(id);
            }
        }
        self.sort_all();
    }

    fn upsert_folder(&mut self, mut f: InvFolder, library: bool) {
        match self.folders.get_mut(&f.id) {
            Some(existing) => {
                if !f.favorite_known && !f.favorite {
                    f.favorite = existing.info.favorite;
                    f.favorite_known = existing.info.favorite_known;
                }
                // Neither can a skeleton, a legacy listing or a UDP update
                // say the thumbnail is gone: they do not carry it (#2716).
                if !f.thumbnail_known && f.thumbnail.is_nil() {
                    f.thumbnail = existing.info.thumbnail;
                    f.thumbnail_known = existing.info.thumbnail_known;
                }
                // A parent listing can carry older/unknown child versions.
                // Keep the version of the contents already confirmed locally.
                let version = existing.info.version;
                existing.info = f;
                existing.info.version = existing.info.version.max(version);
            }
            None => {
                self.folders.insert(
                    f.id,
                    Folder {
                        info: f,
                        children: Vec::new(),
                        items: Vec::new(),
                        state: FetchState::Unknown,
                        library,
                    },
                );
            }
        }
    }

    fn sort_children(&mut self, id: Uuid) {
        let Some(f) = self.folders.get(&id) else {
            return;
        };
        let mut kids = f.children.clone();
        let mut seen = HashSet::new();
        kids.retain(|child| self.folders.get(child).is_some_and(|f| f.info.parent == id) && seen.insert(*child));
        // system folders first, then by name; one lowercase name per entry
        // (a background reply can list thousands of folders at once)
        kids.sort_by_cached_key(|id| {
            let f = self.folders.get(id);
            let sys = f.is_some_and(|f| f.info.type_default >= 0 && f.info.type_default != 8);
            (!sys, f.map(|f| crate::natural_order::key(&f.info.name)).unwrap_or_default())
        });
        let mut items = f.items.clone();
        seen.clear();
        // FetchInventoryDescendents2 may include linked originals from other
        // folders. LLInventoryModel::updateItem indexes each by its parent.
        items.retain(|item| self.items.get(item).is_some_and(|it| it.parent == id) && seen.insert(*item));
        items.sort_by_cached_key(|i| self.items.get(i).map(item_order_key).unwrap_or_default());
        if let Some(f) = self.folders.get_mut(&id) {
            f.children = kids;
            f.items = items;
        }
    }

    fn sort_all(&mut self) {
        let ids: Vec<Uuid> = self.folders.keys().copied().collect();
        for id in ids {
            self.sort_children(id);
        }
    }

    /// Folder requests wait for the cache file to be read.
    pub fn requests_held(&self) -> bool {
        self.held.is_some()
    }

    /// Automatic demand: failures are owned by recovery, not by frame-by-frame UI callers.
    pub fn request(&mut self, id: Uuid) {
        if self.retrying_folders.contains(&id) || self.too_big.contains(&id) {
            return;
        }
        if let Some(held) = &mut self.held {
            if !held.contains(&id) {
                held.push(id);
            }
            return;
        }
        if let Some(f) = self.folders.get_mut(&id)
            && f.state == FetchState::Unknown
        {
            f.state = FetchState::Fetching;
            self.queue.push((id, f.library));
            // (a folder changed state: the background walk's idle sweep
            // looks again and times this read, even when its pump did not
            // run before the app took the queue, e.g. while the region has
            // no capabilities yet)
            self.generation += 1;
        }
    }

    /// Set folders back to unread, to be read again. Changes the
    /// generation when one changes, so the background walk's idle sweep
    /// looks at them again, like a read the user asks for
    /// ([`Self::request`]).
    pub fn mark_unread(&mut self, ids: impl IntoIterator<Item = Uuid>) {
        let mut changed = false;
        for id in ids {
            if let Some(f) = self.folders.get_mut(&id)
                && f.state != FetchState::Unknown
            {
                f.state = FetchState::Unknown;
                changed = true;
            }
        }
        if changed {
            self.generation += 1;
        }
    }

    /// An explicit recovery request (e.g. new region capabilities). It may
    /// re-arm a failed folder, but cannot steal an existing retry owner.
    pub fn retry(&mut self, id: Uuid) {
        if self.retrying_folders.contains(&id) || self.too_big.contains(&id) {
            return;
        }
        if let Some(folder) = self.folders.get_mut(&id)
            && folder.state == FetchState::Failed
        {
            folder.state = FetchState::Unknown;
        }
        self.request(id);
    }

    /// Reconcile a potentially committed write with a read. Retain cached
    /// rows and leave in-flight reads and cooldown owners in place.
    pub(crate) fn request_readback(&mut self, id: Uuid, now: std::time::Instant) {
        if !self.can_retry_loading(id) {
            return;
        }
        let prior_read = self.folders[&id].state == FetchState::Fetching;
        self.readbacks.insert(id, Readback { since: now, prior_read });
        self.queue_readback(id, now);
    }

    fn queue_readback(&mut self, id: Uuid, now: std::time::Instant) {
        if self.folders[&id].state == FetchState::Fetched {
            self.mark_unread([id]);
        }
        self.request_shown(id, now);
    }

    pub(crate) fn pump_readbacks(&mut self, now: std::time::Instant) {
        let mut ready = Vec::new();
        for &id in self.readbacks.keys() {
            if self.can_retry_loading(id) && matches!(self.folders[&id].state, FetchState::Fetched | FetchState::Unknown) {
                ready.push(id);
            }
        }
        for id in ready {
            self.queue_readback(id, now);
        }
    }

    pub(crate) fn can_retry_loading(&self, id: Uuid) -> bool {
        self.folders
            .get(&id)
            .is_some_and(|folder| folder.info.type_default != background::MARKETPLACE_LISTINGS)
            && !self.too_big.contains(&id)
            && !self.retry_refused.contains(&id)
    }

    /// A deliberate open can take over a failed background read. Leave the
    /// retry owner in place so it can reconcile the interactive result.
    pub fn open_folder(&mut self, id: Uuid) {
        if self.too_big.contains(&id) || self.requests_held() {
            self.request(id);
            return;
        }
        if let Some(folder) = self.folders.get_mut(&id)
            && matches!(folder.state, FetchState::Unknown | FetchState::Failed)
        {
            folder.state = FetchState::Fetching;
            self.queue.push((id, folder.library));
            self.generation += 1;
        }
    }

    /// A shown folder keeps main's paced retry without bypassing background
    /// ownership. Other automatic producers still only request unknown folders.
    pub fn request_shown(&mut self, id: Uuid, now: std::time::Instant) {
        if self.shown_needs_fetch(id, now) {
            self.retry(id);
        }
    }

    /// Whether a folder shown open should be asked for now: one never read,
    /// or one whose last read failed `SHOWN_RETRY` ago or more. The windows
    /// ask every frame; without the pause, a folder the server is busy with
    /// (a large link creation still running) or refuses at once was asked
    /// again and again, and stayed "loading" for good.
    pub fn shown_needs_fetch(&self, id: Uuid, now: std::time::Instant) -> bool {
        if self.retrying_folders.contains(&id) || self.too_big.contains(&id) {
            return false;
        }
        match self.folders.get(&id).map(|f| f.state) {
            Some(FetchState::Unknown) => true,
            Some(FetchState::Failed) => self.failed_at.get(&id).is_none_or(|at| now.duration_since(*at) >= SHOWN_RETRY),
            _ => false,
        }
    }

    /// Apply folder snapshots. A snapshot older than the contents already
    /// confirmed locally is not applied: the folder is queued again, like
    /// AISUpdate::parseCategory's stale-folder refetch (llaisapi.cpp).
    /// Returns the folders that were stale and queued.
    pub fn apply(&mut self, contents: Vec<FolderContents>) -> Vec<Uuid> {
        self.apply_snapshots(contents, false)
    }

    /// Complete UDP InventoryDescendents snapshot. Rejects with the same
    /// stale-listing rule as partial UDP records, including while Fetching,
    /// without consuming HTTP's [`Self::changed_while_read`] invalidation:
    /// a matching InventoryUdpContents must still apply after a newer
    /// Descendents listing marked the in-flight HTTP read, and that read
    /// keeps the flag so its older reply is rejected.
    pub(super) fn apply_udp_snapshots(&mut self, contents: Vec<FolderContents>, acknowledge: bool) -> Vec<Uuid> {
        let mut kept = Vec::with_capacity(contents.len());
        let mut stale = Vec::new();
        for c in contents {
            if self.stale_descendents_listing(c.folder_id, c.version) {
                stale.push(c.folder_id);
                continue;
            }
            kept.push(c);
        }
        // Hold HTTP invalidation aside while the complete UDP snapshot
        // applies. apply_snapshots owns changed_while_read for HTTP replies;
        // restoring the flag keeps the pending older reply rejected.
        let held: Vec<Uuid> = kept
            .iter()
            .map(|c| c.folder_id)
            .filter(|id| self.changed_while_read.remove(id))
            .collect();
        let mut queued = self.apply_snapshots(kept, acknowledge);
        for id in held {
            self.changed_while_read.insert(id);
        }
        for id in stale {
            if !queued.contains(&id) {
                queued.push(id);
            }
        }
        queued
    }

    pub(super) fn apply_snapshots(&mut self, contents: Vec<FolderContents>, acknowledge: bool) -> Vec<Uuid> {
        if acknowledge {
            self.accepted_snapshot_items.clear();
        }
        self.generation += 1;
        let mut refreshed: HashMap<Uuid, HashSet<Uuid>> = HashMap::new();
        let mut stale = Vec::new();
        for mut c in contents {
            let gone = self.removed_while_read.remove(&c.folder_id).unwrap_or_default();
            if gone.contains(&c.folder_id) && !self.folders.contains_key(&c.folder_id) {
                // removed while it was read: its contents went with it
                self.retrying_folders.remove(&c.folder_id);
                continue;
            }
            c.folders.retain(|folder| !gone.contains(&folder.id));
            c.items.retain(|item| !gone.contains(&item.id));
            // A complete InventoryDescendents listing can arrive before the
            // packet that creates the listed folder. Seed a stub so item
            // parents resolve here instead of being repaired into Lost and Found.
            // type_default: -1 so folder_of / system_folder type lookups skip
            // the stub instead of matching the Default 0 (Texture).
            if !c.folder_id.is_nil() && !self.folders.contains_key(&c.folder_id) {
                self.upsert_folder(
                    InvFolder {
                        id: c.folder_id,
                        version: -1,
                        type_default: -1,
                        ..Default::default()
                    },
                    false,
                );
            }
            // Inventory versions advance as copies arrive (Firestorm's
            // LLInventoryModel::accountForUpdate). A delayed pre-copy HTTP
            // snapshot must not replace the newer, populated folder. For a
            // Fetched folder, compare against the highest known listing
            // version too: a partial UDP delivery can raise the watermark
            // without certifying `info.version`, and a delayed older HTTP
            // snapshot must not wipe those newer records. The refetch's own
            // answer while Fetching is taken as it comes (the server's
            // version is canonical: AISUpdate::parseCategory resets the
            // version to unknown before it refetches), or a folder whose
            // local version ran ahead of the server's would be read again
            // forever. UDP complete listings use [`Self::apply_udp_snapshots`]
            // so a stale packet is rejected while Fetching without gating HTTP.
            let is_fetched = self.folders.get(&c.folder_id).is_some_and(|f| f.state == FetchState::Fetched);
            if self.changed_while_read.remove(&c.folder_id)
                || (is_fetched && self.known_descendents_version(c.folder_id).is_some_and(|known| c.version < known))
            {
                stale.push(c.folder_id);
                continue;
            }
            let library = self.folders.get(&c.folder_id).map(|f| f.library).unwrap_or(false);
            let child_ids: Vec<Uuid> = c.folders.iter().map(|f| f.id).collect();
            for mut f in c.folders {
                if let Some(parent) = self.repaired_folder_parents.get(&f.id).copied() {
                    if f.parent == parent && !self.pending_folder_repairs.contains(&f.id) {
                        self.repaired_folder_parents.remove(&f.id);
                    } else {
                        // Keep a Lost and Found (or other) repair in place when a
                        // delayed parent listing still shows the old parent.
                        f.parent = parent;
                    }
                }
                self.upsert_folder(f, library);
            }
            // A parent snapshot that supplies a child folder must adopt any
            // Descendents items waiting on that child before the next deferred
            // retry removes them without listing them under the folder.
            for &child in &child_ids {
                self.adopt_descendents_items(child);
            }
            let mut child_ids = child_ids;
            child_ids.extend(
                self.repaired_folder_parents
                    .iter()
                    .filter_map(|(id, parent)| (*parent == c.folder_id).then_some(*id)),
            );
            c.items.retain(|item| {
                item.parent.is_nil()
                    || item.parent == parents::LOST_MARKER
                    || self.repaired_parents.get(&item.id).is_none_or(|parent| *parent == item.parent)
            });
            let mut item_ids: Vec<Uuid> = c.items.iter().map(|i| i.id).collect();
            for item in &c.items {
                if self.repaired_parents.get(&item.id) == Some(&item.parent) && !self.pending_parent_repairs.contains(&item.id) {
                    self.repaired_parents.remove(&item.id);
                    self.pending_parent_repairs.remove(&item.id);
                }
            }
            // A parent read started before its reliable repair can still
            // omit the item. Retain only those explicitly pending repairs.
            item_ids.extend(self.repaired_parents.iter().filter_map(|(item, parent)| {
                (*parent == c.folder_id && self.items.get(item).is_some_and(|it| it.parent == *parent)).then_some(*item)
            }));
            // What waits to leave for a folder not known yet stays listed here
            // until then, though the server lists it there already.
            for (id, _) in self.waiting_moves.iter().filter(|(_, waiting)| waiting.from == c.folder_id) {
                if self.items.get(id).is_some_and(|item| item.parent == c.folder_id) && !item_ids.contains(id) {
                    item_ids.push(*id);
                } else if self.folders.get(id).is_some_and(|f| f.info.parent == c.folder_id) && !child_ids.contains(id) {
                    child_ids.push(*id);
                }
            }
            if c.version >= 0 {
                refreshed.insert(c.folder_id, item_ids.iter().copied().collect());
            }
            if let Some(f) = self.folders.get_mut(&c.folder_id) {
                f.children = child_ids;
                f.items = item_ids;
                f.state = FetchState::Fetched;
                f.info.version = c.version;
            }
            if c.version >= 0 && !c.folder_id.is_nil() {
                // A complete HTTP (or accepted UDP) snapshot is authoritative
                // for the folder's version, including a downward reset after
                // a refetch. Keep the listing watermark aligned so later UDP
                // deliveries are not rejected against a stale maximum.
                self.listing_versions.insert(c.folder_id, c.version);
            }
            // A contents snapshot does not carry the listed folder's own name
            // or parent. Keep unresolved metadata tracked so recovery still
            // runs when the folder packet never arrives.
            if !c.folder_id.is_nil() {
                let meta = self.folders.get(&c.folder_id).map(|f| (f.info.name.is_empty(), f.info.parent));
                let unresolved =
                    meta.is_some_and(|(empty_name, parent)| empty_name && (parent.is_nil() || !self.folders.contains_key(&parent)));
                if unresolved {
                    self.unresolved_folder_metadata.insert(c.folder_id);
                    self.unresolved_folder_since
                        .entry(c.folder_id)
                        .or_insert_with(std::time::Instant::now);
                } else {
                    self.clear_unresolved_folder_metadata(c.folder_id);
                }
            }
            self.retrying_folders.remove(&c.folder_id);
            self.failed_at.remove(&c.folder_id);
            self.unread_recovery.remove(&c.folder_id);
            if let Some(readback) = self.readbacks.get_mut(&c.folder_id) {
                if readback.prior_read {
                    readback.prior_read = false;
                } else {
                    self.readbacks.remove(&c.folder_id);
                }
            }
            self.retry_refused.remove(&c.folder_id);
            // A folder that fits again (the resident split it, or a later read
            // succeeded) is no longer over the limit.
            self.too_big.remove(&c.folder_id);
            self.repair_item_parents(&mut c.items, parents::ItemSource::Snapshot);
            if acknowledge && !library {
                for item in &c.items {
                    // A request for an item already in the model may be an
                    // explicit refresh. Folder versions don't order those reads.
                    if !self.items.contains_key(&item.id) {
                        self.accepted_snapshot_items.push(item.id);
                    }
                    self.items_reading.remove(&(item.id, false));
                }
            }
            self.add_items_inner(c.items);
            self.adopt_descendents_items(c.folder_id);
            self.sort_children(c.folder_id);
        }
        if !refreshed.is_empty() {
            // AIS SlamFolder replaces link UUIDs. Like AISUpdate::doUpdate's
            // onObjectDeletedFromServer (indra/newview/llaisapi.cpp), retire
            // the old records as well as folder membership: inventory views
            // index items by parent, so forgotten links stay visible (#1515).
            // Reconcile once per batch, including links already absent from
            // the child lists; originals and other folders remain untouched.
            // The links come from the parent index, not a scan of every
            // record: ~6 ms per readback with 220,000 items (#1963).
            for (folder, listed) in &refreshed {
                for id in self.items.links_in(*folder) {
                    if !listed.contains(&id) {
                        self.items.remove(&id);
                    }
                }
            }
            for id in refreshed.keys() {
                if let Some(folder) = self.folders.get_mut(id) {
                    folder.items.retain(|item| self.items.contains_key(item));
                }
            }
            self.repaired_parents.retain(|id, _| self.items.contains_key(id));
            self.pending_parent_repairs.retain(|id| self.repaired_parents.contains_key(id));
            self.deferred_parents.retain(|id, _| self.items.contains_key(id));
        }
        for id in &stale {
            if let Some(folder) = self.folders.get_mut(id) {
                folder.state = FetchState::Unknown;
            }
            self.request(*id);
        }
        self.settle_moves();
        stale
    }

    /// Items fetched by id (FetchInventory2), listed in their folder when
    /// that folder is loaded.
    ///
    /// A moved or renamed item is taken out of its old place and inserted at
    /// its sorted place: a folder is not sorted again for each item, which
    /// cost ~1 ms per move into a 5,000-item Trash, twice per moved item
    /// (#1580). Lists stay ordered like `sort_children`'s.
    pub fn add_items(&mut self, mut items: Vec<InvItem>) {
        self.repair_item_parents(&mut items, parents::ItemSource::Fetch);
        self.add_items_inner(items);
    }

    /// A metadata read recovering a newly script-attached original retains
    /// LLInventoryModel::updateItem's creation rules across HTTP delays.
    pub fn add_attachment_items(&mut self, mut items: Vec<InvItem>) {
        self.repair_item_parents(&mut items, parents::ItemSource::Attachment);
        self.add_items_inner(items);
    }

    pub fn add_orphan_items(&mut self, mut items: Vec<InvItem>) {
        self.repair_item_parents(&mut items, parents::ItemSource::Orphans);
        self.add_items_inner(items);
    }

    fn add_items_inner(&mut self, items: Vec<InvItem>) {
        self.generation += 1;
        for mut it in items {
            self.removed_items.remove(&it.id);
            self.item_failures.remove(&it.id);
            self.item_retries.remove(&it.id);
            self.missing_items.remove(&it.id);
            self.gave_up_at.remove(&it.id);
            self.give_up_rounds.remove(&it.id);
            self.listed_again(it.id, it.parent);
            self.preserve_favorite(&mut it);
            self.preserve_thumbnail(&mut it);
            calling_card_target(&mut it, &self.card_names, &mut self.cards_to_name);
            if !it.parent.is_nil() && self.repaired_parents.get(&it.id).is_some_and(|parent| *parent != it.parent) {
                self.repaired_parents.remove(&it.id);
                self.pending_parent_repairs.remove(&it.id);
            }
            if let Some(old) = self.items.get(&it.id)
                && (old.parent != it.parent || old.name != it.name)
                && let Some(folder) = self.folders.get_mut(&old.parent)
            {
                folder.items.retain(|id| *id != it.id);
            }
            let items = &self.items;
            if let Some(f) = self.folders.get_mut(&it.parent)
                && (f.state == FetchState::Fetched || self.repaired_parents.get(&it.id) == Some(&it.parent))
                && !f.items.contains(&it.id)
            {
                let key = item_order_key(&it);
                let at = f
                    .items
                    .partition_point(|other| items.get(other).is_some_and(|o| item_order_key(o) <= key));
                f.items.insert(at, it.id);
            }
            self.items.insert(it.id, it);
        }
    }

    /// The calling cards waiting for their resident's name get it once
    /// `user_name` knows it (LLAvatarNameCache::get, then
    /// LLViewerInventoryItem::onCallingCardNameLookup,
    /// indra/newview/llviewerinventory.cpp: `rename(getUserName())`), in our
    /// copy only, and take their sorted place again. `user_name` may queue
    /// the lookup of a name it does not know yet. Returns whether a card
    /// was renamed.
    pub fn name_calling_cards(&mut self, user_name: impl Fn(Uuid) -> Option<String>) -> bool {
        if self.cards_to_name.is_empty() {
            return false;
        }
        let mut renamed = false;
        for id in std::mem::take(&mut self.cards_to_name) {
            let Some(target) = self.items.get(&id).and_then(calling_card_key) else {
                continue;
            };
            let Some(name) = user_name(target).filter(|n| !n.is_empty()) else {
                self.cards_to_name.insert(id);
                continue;
            };
            self.card_names.insert(target, name.clone());
            let Some(item) = self.items.get_mut(&id) else { continue };
            if item.name == name {
                continue;
            }
            item.name = name;
            // `sort_children`'s order
            let (parent, key) = (item.parent, item_order_key(item));
            let items = &self.items;
            if let Some(f) = self.folders.get_mut(&parent)
                && let Some(at) = f.items.iter().position(|other| *other == id)
            {
                f.items.remove(at);
                let at = f
                    .items
                    .partition_point(|other| items.get(other).is_some_and(|o| item_order_key(o) <= key));
                f.items.insert(at, id);
            }
            renamed = true;
        }
        if renamed {
            self.generation += 1;
        }
        renamed
    }

    /// A BulkUpdateInventory (a delivery, a gift, an unpack): applied like
    /// any server change, then each of its folders not read yet is read
    /// (#3025). The Second Life viewer dates a folder by its loaded children
    /// (llfolderviewmodelinventory.cpp) and, in
    /// LLInventoryModel::processBulkUpdateInventory, only fetches a known
    /// folder whose version is unknown or a new folder's parent, so a
    /// delivered folder waits for an expand there before it sorts by date.
    /// Aurora reads the delivered folder at once so that it sorts with its
    /// contents: one FetchInventoryDescendents2 per delivered folder, a
    /// small and deliberate difference in what is sent. Folders created,
    /// moved or recovered through `server_updated` are not read.
    pub fn bulk_updated(&mut self, folders: Vec<InvFolder>, items: Vec<InvItem>) {
        let delivered: Vec<Uuid> = folders.iter().map(|folder| folder.id).collect();
        self.apply_server_records(folders, items, parents::ItemSource::Simulator);
        for id in delivered {
            if self.folders.get(&id).is_some_and(|f| !matches!(f.state, FetchState::Fetched)) {
                self.request(id);
            }
        }
    }

    /// OpenSim InventoryDescendents: same as a bulk delivery, but reject a
    /// listing whose folder already has a newer known version before any
    /// folder or item record is applied, and keep intended parents when the
    /// parent folder arrives in a later packet.
    pub fn descendents_updated(&mut self, folder_id: Uuid, version: i32, folders: Vec<InvFolder>, items: Vec<InvItem>) {
        if self.stale_descendents_listing(folder_id, version) {
            return;
        }
        let delivered: Vec<Uuid> = folders.iter().map(|folder| folder.id).collect();
        // Listing version is shared by every partial of the same reply.
        // Per-record accounting in apply_server_records must not advance the
        // listed folder between those partials, or a later partial of the
        // same version would look stale and drop its items.
        let prior_version = self.folders.get(&folder_id).map(|f| f.info.version);
        self.apply_server_records(folders, items, parents::ItemSource::Descendents);
        // Restore the confirmed version: a partial listing must not certify
        // the cache. Track the highest received listing version separately
        // for stale rejection of later packets.
        if let Some(prior) = prior_version
            && let Some(folder) = self.folders.get_mut(&folder_id)
        {
            folder.info.version = prior;
        }
        if version >= 0 && !folder_id.is_nil() && self.folders.contains_key(&folder_id) {
            let confirmed = self.folders.get(&folder_id).map(|f| f.info.version).unwrap_or(-1);
            let listing = self.listing_versions.entry(folder_id).or_insert(-1);
            let prior_listing = *listing;
            let advanced = version > *listing;
            *listing = (*listing).max(version);
            // A partial that raises a watermark already known while a read is
            // on its way must discard that reply: it may predate the listing
            // and would replace membership without the newly delivered
            // records. The first listing of a new folder (no confirmed or
            // prior listing version yet) must not force a reread. Do not
            // reject Fetching HTTP replies against the watermark itself; a
            // read started after the listing can still reset the server version.
            if advanced
                && (confirmed >= 0 || prior_listing >= 0)
                && self.folders.get(&folder_id).is_some_and(|f| f.state == FetchState::Fetching)
            {
                self.changed_while_read.insert(folder_id);
            }
        }
        for id in delivered {
            if self.folders.get(&id).is_some_and(|f| !matches!(f.state, FetchState::Fetched)) {
                self.request(id);
            }
        }
    }

    /// Highest version known for stale InventoryDescendents rejection: the
    /// confirmed folder version and any partial listing version received.
    fn known_descendents_version(&self, folder_id: Uuid) -> Option<i32> {
        let confirmed = self.folders.get(&folder_id).map(|f| f.info.version).filter(|&v| v >= 0);
        let listing = self.listing_versions.get(&folder_id).copied().filter(|&v| v >= 0);
        match (confirmed, listing) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }

    /// A delayed older InventoryDescendents listing must not overwrite names
    /// or parents already confirmed for a newer version of the same folder.
    /// Kept active for every fetch state once a version is known, including
    /// Failed and Unknown after a failed refresh that retained the confirmed
    /// version and listing watermark. Authoritative HTTP replies still apply
    /// through [`Self::apply_snapshots`], which does not use this guard.
    pub(crate) fn stale_descendents_listing(&self, folder_id: Uuid, version: i32) -> bool {
        version >= 0
            && !folder_id.is_nil()
            && self.folders.contains_key(&folder_id)
            && self.known_descendents_version(folder_id).is_some_and(|known| version < known)
    }

    /// LLInventoryModel::accountForUpdate / updateItem / updateCategory:
    /// apply server changes immediately, and advance each loaded parent's
    /// version once per update. Repeated records do not advance it again.
    pub fn server_updated(&mut self, folders: Vec<InvFolder>, items: Vec<InvItem>) {
        self.apply_server_records(folders, items, parents::ItemSource::Simulator);
    }

    fn apply_server_records(&mut self, folders: Vec<InvFolder>, mut items: Vec<InvItem>, source: parents::ItemSource) {
        items.retain(|item| !item.id.is_nil());
        for id in folders.iter().map(|f| f.id).chain(items.iter().map(|item| item.id)) {
            // where the simulator says
            self.waiting_moves.remove(&id);
        }
        for folder in &folders {
            self.listed_again(folder.id, folder.parent);
            self.listed_again(folder.id, folder.id);
        }
        for item in &mut items {
            self.preserve_favorite(item);
            self.preserve_thumbnail(item);
            // before the comparison below: a card's record is otherwise
            // always "changed"
            calling_card_target(item, &self.card_names, &mut self.cards_to_name);
        }
        let mut changed = HashSet::new();
        // Folders whose subfolders changed, sorted again below; moved items
        // take their sorted place in `add_items`.
        let mut resort = HashSet::new();
        let mut adopt = Vec::new();
        for folder in folders {
            let id = folder.id;
            let parent = folder.parent;
            // New folders, and Descendents stubs that now receive a real
            // record, both pick up items that arrived before the folder.
            let adopt_after = !self.folders.contains_key(&id) || self.descendents_parent_stub(id);
            if let Some(repaired) = self.repaired_folder_parents.get(&id).copied()
                && repaired != parent
            {
                if self.pending_folder_repairs.contains(&id) {
                    // Cancel a Lost and Found move that has not been sent yet.
                    self.repaired_folder_parents.remove(&id);
                    self.pending_folder_repairs.remove(&id);
                } else {
                    // The repair was already dispatched: reconcile the server
                    // parent to the real folder record as well as the local tree.
                    self.repaired_folder_parents.insert(id, parent);
                    self.pending_folder_repairs.insert(id);
                }
            }
            if let Some(old) = self.folders.get(&id) {
                if old.info.parent != parent || old.info.name != folder.name {
                    changed.insert(old.info.parent);
                    changed.insert(parent);
                    resort.extend([old.info.parent, parent]);
                }
                let old_parent = old.info.parent;
                if old_parent != parent
                    && let Some(old) = self.folders.get_mut(&old_parent)
                {
                    old.children.retain(|child| *child != id);
                }
            } else {
                changed.insert(parent);
                resort.insert(parent);
            }
            let resolved_meta = !folder.name.is_empty() || !parent.is_nil();
            self.upsert_folder(folder, false);
            if resolved_meta {
                self.clear_unresolved_folder_metadata(id);
            }
            if adopt_after {
                adopt.push(id);
            }
            if let Some(parent) = self.folders.get_mut(&parent)
                && !parent.children.contains(&id)
            {
                parent.children.push(id);
            }
        }
        self.repair_item_parents(&mut items, source);
        for item in &items {
            if self.items.get(&item.id) != Some(item) {
                changed.insert(item.parent);
                if let Some(old) = self.items.get(&item.id) {
                    changed.insert(old.parent);
                }
            }
        }
        for id in &changed {
            if let Some(folder) = self.folders.get_mut(id)
                && folder.state == FetchState::Fetched
                && folder.info.version >= 0
            {
                folder.info.version = folder.info.version.saturating_add(1);
            }
        }
        self.add_items_inner(items);
        for id in adopt {
            self.adopt_descendents_items(id);
        }
        for id in resort {
            self.sort_children(id);
        }
        self.generation += 1;
        self.settle_moves();
    }

    /// A folder seeded only so an InventoryDescendents item could keep its
    /// intended parent until the real folder record (or a fetch) arrives.
    pub(crate) fn descendents_parent_stub(&self, id: Uuid) -> bool {
        self.folders.get(&id).is_some_and(|f| f.info.version < 0 && f.info.name.is_empty())
    }

    pub(crate) fn clear_unresolved_folder_metadata(&mut self, id: Uuid) {
        self.unresolved_folder_metadata.remove(&id);
        self.unresolved_folder_since.remove(&id);
        self.unresolved_folder_recovery_asked.remove(&id);
    }

    /// Items delivered by InventoryDescendents before their parent folder
    /// kept that parent in `deferred_parents`. List them under the folder
    /// once it exists, without sending a Lost and Found repair.
    fn adopt_descendents_items(&mut self, folder_id: Uuid) {
        let waiting: Vec<(Uuid, crate::natural_order::Key)> = self
            .deferred_parents
            .iter()
            .filter(|(id, source)| {
                **source == parents::ItemSource::Descendents && self.items.get(*id).is_some_and(|item| item.parent == folder_id)
            })
            .filter_map(|(id, _)| self.items.get(id).map(|item| (*id, item_order_key(item))))
            .collect();
        if waiting.is_empty() {
            return;
        }
        for (id, _) in &waiting {
            self.deferred_parents.remove(id);
        }
        let items = &self.items;
        let Some(folder) = self.folders.get_mut(&folder_id) else {
            return;
        };
        for (id, key) in waiting {
            if folder.items.contains(&id) {
                continue;
            }
            let at = folder
                .items
                .partition_point(|other| items.get(other).is_some_and(|o| item_order_key(o) <= key));
            folder.items.insert(at, id);
        }
    }

    /// Partial/UDP records lack favorite metadata. Preserve what AIS already
    /// confirmed, while a complete AIS record can explicitly clear the flag.
    fn preserve_favorite(&self, item: &mut InvItem) {
        if !item.favorite_known
            && !item.favorite
            && let Some(old) = self.items.get(&item.id)
        {
            item.favorite = old.favorite;
            item.favorite_known = old.favorite_known;
        }
    }

    /// Nor can a UDP record say an item's thumbnail is gone: the message
    /// system does not carry it. The Second Life viewer lets the
    /// BulkUpdateInventory record clear it, then fetches the item again over
    /// AIS for the missing fields (LLInventoryModel::processBulkUpdateInventory,
    /// indra/newview/llinventorymodel.cpp); Aurora keeps the picture it
    /// knows, as it does for folders, so a moved item keeps showing its
    /// picture (#5775).
    fn preserve_thumbnail(&self, item: &mut InvItem) {
        if !item.thumbnail_known
            && item.thumbnail.is_nil()
            && let Some(old) = self.items.get(&item.id)
        {
            item.thumbnail = old.thumbnail;
            item.thumbnail_known = old.thumbnail_known;
        }
    }

    /// AIS has acknowledged these new, empty categories. Subsequent server
    /// item updates can populate them without waiting for a folder fetch.
    pub fn created_folders(&mut self, folders: Vec<InvFolder>) {
        for folder in folders {
            if let Some(existing) = self.folders.get_mut(&folder.id) {
                // Bulk notifications can precede the AIS response (also
                // handled by Firestorm's createNewCategory callback). Keep
                // already received children/items while completing its state.
                if existing.state != FetchState::Fetched {
                    let known_descendants = existing.children.len().saturating_add(existing.items.len());
                    let version = folder.version.saturating_add(known_descendants.min(i32::MAX as usize) as i32);
                    existing.info.version = existing.info.version.max(version);
                    existing.state = FetchState::Fetched;
                    self.generation += 1;
                }
                continue;
            }
            let id = folder.id;
            // (what waits to move into it is listed once it counts as read)
            let waiting = std::mem::take(&mut self.waiting_moves);
            self.server_updated(vec![folder], Vec::new());
            if let Some(folder) = self.folders.get_mut(&id) {
                folder.state = FetchState::Fetched;
            }
            self.waiting_moves = waiting;
            self.settle_moves();
        }
    }

    pub fn take_accepted_snapshot_items(&mut self) -> Vec<Uuid> {
        std::mem::take(&mut self.accepted_snapshot_items)
    }

    /// Skip confirmed missing originals and unreadable originals that
    /// exhausted this retry round. The latter may resume after
    /// [`ITEM_GIVE_UP`] and are never classified as broken.
    pub fn drop_broken(&mut self, items: &mut Vec<Uuid>) {
        self.expire_given_up(std::time::Instant::now());
        items.retain(|id| !self.broken(id) && !self.read_exhausted(id));
    }

    /// Temporarily unavailable items can start another read round after
    /// [`ITEM_GIVE_UP`]. The outfits and attachments that need them ask again (the
    /// generation changes, so their views look again). Called every frame
    /// by the inventory's pump; nothing to do most of the time.
    pub fn expire_given_up(&mut self, now: std::time::Instant) {
        if self.gave_up_at.is_empty() {
            return;
        }
        let expired: Vec<Uuid> = self
            .gave_up_at
            .iter()
            .filter(|(_, at)| now.saturating_duration_since(**at) >= ITEM_GIVE_UP)
            .map(|(id, _)| *id)
            .collect();
        if expired.is_empty() {
            return;
        }
        for id in expired {
            self.gave_up_at.remove(&id);
            *self.give_up_rounds.entry(id).or_insert(0) += 1;
            self.item_failures.remove(&id);
            if !self.broken(&id) && !self.items.contains_key(&id) {
                self.item_retries.insert(id);
            }
        }
        self.generation += 1;
    }

    /// Leaves out of an item read the broken links' originals and the
    /// items not in the inventory already on their way (asked again by
    /// another window or the outfit code before the first answer came: on a
    /// huge inventory the same dead link was read twenty times at once, each
    /// failure counted as an attempt), and marks those as on their way. An
    /// item already in the inventory is a refresh (a script saved, a gesture
    /// or an AO item changed): it is always sent, as on main (two such reads
    /// are sent apart, so their replies may land in either order, as there).
    /// A read never answered frees its item after [`ITEM_READ_DEADLINE`]
    /// for each chunk up to its own.
    pub fn claim_item_reads(&mut self, items: &mut Vec<Uuid>, attachment: bool, now: std::time::Instant) {
        self.drop_broken(items);
        let mut seen = HashSet::new();
        items.retain(|id| seen.insert(*id) && (self.items.contains_key(id) || !self.item_reading(*id, attachment, now)));
        let chunk = aurora_net::inventory::ais::ITEM_CHUNK;
        for (index, id) in items.iter().enumerate() {
            // (asked after its removal: the answer is to be believed)
            self.removed_items.remove(id);
            if !self.items.contains_key(id) {
                let chunks = u32::try_from(index / chunk + 1).unwrap_or(u32::MAX);
                self.items_reading
                    .insert((*id, attachment), now + ITEM_READ_DEADLINE.saturating_mul(chunks));
            }
        }
    }

    /// A read of this item is on its way (and not past its deadline).
    pub fn item_reading(&self, id: Uuid, attachment: bool, now: std::time::Instant) -> bool {
        self.items_reading.get(&(id, attachment)).is_some_and(|until| now < *until)
    }

    /// These items' reads of this kind answered (or failed): they may be
    /// asked again. The other kind's claim stays: its read is its own.
    pub fn items_answered(&mut self, ids: &[Uuid], attachment: bool) {
        for id in ids {
            self.items_reading.remove(&(*id, attachment));
        }
    }

    /// Leaves out of the answer to a read of items by id those the simulator
    /// removed since that read was asked: nothing would take them out again.
    pub fn drop_removed(&mut self, items: &mut Vec<InvItem>, now: std::time::Instant) {
        self.removed_items.retain(|_, until| now < *until);
        items.retain(|item| !self.removed_items.contains_key(&item.id));
    }

    /// Links' originals unreadable after their attempts, not answered gone
    /// (Dev Toolbox N4); the confirmed-gone ones are counted apart.
    pub fn unreadable_items(&self) -> usize {
        self.item_failures.keys().filter(|id| self.read_exhausted(id)).count()
    }

    /// A broken link's original: confirmed gone, and not received since.
    pub fn broken(&self, id: &Uuid) -> bool {
        self.missing_items.contains(id) && !self.items.contains_key(id)
    }

    pub(crate) fn set_background_idle(&mut self, idle: bool) {
        if self.background_idle != idle {
            self.background_idle = idle;
            self.generation += 1;
        }
    }

    /// Only a wear may skip an exhausted original. Other consumers still
    /// distinguish unknown metadata from a confirmed missing record.
    pub(crate) fn can_skip_wear_original(&self, id: &Uuid) -> bool {
        self.background_idle && !self.items.contains_key(id) && (self.read_exhausted(id) || self.give_up_rounds.contains_key(id))
    }

    pub(crate) fn read_exhausted(&self, id: &Uuid) -> bool {
        !self.items.contains_key(id) && self.item_failures.get(id).is_some_and(|attempts| *attempts >= ITEM_FETCH_ATTEMPTS)
    }

    /// The server answered that these items do not exist.
    pub fn items_missing(&mut self, ids: Vec<Uuid>) {
        self.generation += 1;
        for id in ids {
            if self.items.contains_key(&id) {
                continue;
            }
            self.item_failures.remove(&id);
            self.item_retries.remove(&id);
            self.gave_up_at.remove(&id);
            self.give_up_rounds.remove(&id);
            self.missing_items.insert(id);
        }
    }

    /// These item reads failed: asked again, up to `ITEM_FETCH_ATTEMPTS`.
    pub fn items_failed(&mut self, ids: &[Uuid]) {
        self.generation += 1;
        let mut exhausted = 0;
        for id in ids {
            if self.items.contains_key(id) || self.broken(id) || self.read_exhausted(id) {
                continue;
            }
            let attempts = self.item_failures.entry(*id).or_insert(0);
            *attempts = attempts.saturating_add(1).min(ITEM_FETCH_ATTEMPTS);
            if *attempts >= ITEM_FETCH_ATTEMPTS {
                exhausted += 1;
                self.item_retries.remove(id);
                // Retry rounds preserve the distinction between unreadable
                // and confirmed missing, even after their budget is used.
                if self.give_up_rounds.get(id).copied().unwrap_or(0) < ITEM_GIVE_UP_ROUNDS {
                    self.gave_up_at.insert(*id, std::time::Instant::now());
                }
            } else {
                self.item_retries.insert(*id);
            }
        }
        if exhausted > 0 {
            log::debug!("{exhausted} inventory originals still unreadable after {ITEM_FETCH_ATTEMPTS} attempts");
        }
    }

    /// Claims a retry for an original still needed by the caller.
    pub(crate) fn take_item_retry(&mut self, id: &Uuid) -> bool {
        self.item_retries.remove(id)
    }

    /// The failed item reads to send again, once each.
    #[cfg(test)]
    pub fn take_item_retries(&mut self) -> HashSet<Uuid> {
        std::mem::take(&mut self.item_retries)
    }

    pub fn failed(&mut self, folders: &[Uuid]) {
        self.failed_at_time(folders, std::time::Instant::now());
    }

    fn failed_at_time(&mut self, folders: &[Uuid], now: std::time::Instant) {
        self.generation += 1;
        for id in folders {
            if let Some(f) = self.folders.get_mut(id)
                && f.state != FetchState::Fetched
            {
                f.state = FetchState::Failed;
                self.failed_at.insert(*id, now);
                if let Some(readback) = self.readbacks.get_mut(id) {
                    readback.prior_read = false;
                }
            }
        }
    }

    /// Ask again for every folder whose fetch failed: the agent's region
    /// has its capabilities (LLInventoryModelBackgroundFetch::backgroundFetch
    /// waits for capabilitiesReceived instead of giving up).
    pub fn retry_failed(&mut self) {
        let failed: Vec<Uuid> = self
            .folders
            .iter()
            .filter(|(_, f)| f.state == FetchState::Failed)
            .map(|(id, _)| *id)
            .collect();
        for id in failed {
            self.retry(id);
        }
    }

    pub fn item_count(&self) -> usize {
        self.items.len()
    }

    /// Loaded items and folders, including both roots, the Library and links.
    /// Follows LLPanelMainInventory::updateItemcountText and
    /// LLInventoryModel::{getItemCount,getCategoryCount} (indra/newview).
    pub fn total_count(&self) -> usize {
        self.item_count() + self.folders.len()
    }

    /// AIS deletions remove descendants too; retain no stale search results.
    ///
    /// Only the folders that held a removed record have their lists
    /// trimmed: taking entries out of a sorted list leaves it sorted, as
    /// LLInventoryModel::deleteObject (indra/newview/llinventorymodel.cpp)
    /// only takes the object out of its parent's list. Sorting every folder
    /// again here cost one frame of 100 to 170 ms per wear or detach with
    /// 17,000 folders, and every AIS reply runs this, with nothing to
    /// remove when it only created links: the inventory is then only marked
    /// changed, as before (callers that edited records count on it).
    pub fn remove(&mut self, ids: &[Uuid]) {
        if ids.is_empty() {
            self.generation += 1;
            return;
        }
        let mut removed: HashSet<_> = ids.iter().copied().collect();
        loop {
            let old = removed.len();
            for f in self.folders.values() {
                if removed.contains(&f.info.parent) {
                    removed.insert(f.info.id);
                }
            }
            if old == removed.len() {
                break;
            }
        }
        // the folders whose lists named a removed record
        let mut touched: HashSet<Uuid> = removed
            .iter()
            .filter_map(|id| self.folders.get(id).map(|f| f.info.parent))
            .collect();
        let folders_removed = removed.iter().any(|id| self.folders.contains_key(id));
        if !folders_removed {
            // no folder (unlinking from the outfit, a delete, a reply about
            // links already taken out here): records sit only in folders,
            // and every folder of the account is known from the login's
            // skeleton on, so they go one by one, without reading every record
            for id in &removed {
                if let Some(it) = self.items.remove(id) {
                    touched.insert(it.parent);
                }
            }
        } else {
            self.items.retain(|id, it| {
                let keep = !removed.contains(id) && !removed.contains(&it.parent);
                if !keep {
                    touched.insert(it.parent);
                }
                keep
            });
        }
        self.repaired_parents
            .retain(|id, parent| self.items.contains_key(id) && !removed.contains(parent));
        self.pending_parent_repairs.retain(|id| self.repaired_parents.contains_key(id));
        if folders_removed {
            self.failed_at.retain(|id, _| !removed.contains(id));
            self.readbacks.retain(|id, _| !removed.contains(id));
            self.retry_refused.retain(|id| !removed.contains(id));
            self.unread_recovery.retain(|id| !removed.contains(id));
        }
        self.deferred_parents.retain(|id, _| self.items.contains_key(id));
        self.repaired_folder_parents
            .retain(|id, parent| !removed.contains(id) && !removed.contains(parent));
        self.pending_folder_repairs
            .retain(|id| self.repaired_folder_parents.contains_key(id));
        self.unresolved_folder_metadata.retain(|id| !removed.contains(id));
        self.unresolved_folder_since.retain(|id, _| !removed.contains(id));
        self.unresolved_folder_recovery_asked.retain(|id| !removed.contains(id));
        self.listing_versions.retain(|id, _| !removed.contains(id));
        self.waiting_moves.retain(|id, _| !removed.contains(id));
        if folders_removed {
            self.folders.retain(|id, _| !removed.contains(id));
            self.changed_while_read.retain(|id| !removed.contains(id));
        }
        for id in &touched {
            if let Some(folder) = self.folders.get_mut(id) {
                folder.children.retain(|child| !removed.contains(child));
                folder.items.retain(|item| !removed.contains(item));
            }
        }
        self.generation += 1;
    }

    /// LLInventoryModel::removeInventoryItem and removeInventoryFolder: what
    /// the simulator took out, a no-copy object dropped from an OpenSim
    /// avatar for one, each parent's version following (accountForUpdate).
    /// Stricter than the reference, which takes out whatever it is told:
    /// never a root, a system folder, a folder holding one, nor anything of
    /// the Library, whose loss would last until the next login.
    /// What waits to move into a folder removed before it was known goes with
    /// it.
    pub fn server_removed(&mut self, folders: &[Uuid], items: &[Uuid]) {
        let (mut folders, mut items) = (folders.to_vec(), items.to_vec());
        let ended: Vec<(Uuid, WaitingMove)> = self.waiting_moves.extract_if(|_, waiting| folders.contains(&waiting.to)).collect();
        for (id, waiting) in ended {
            // (unless moved elsewhere since, as in `settle_moves`)
            if waiting.folder && self.folders.get(&id).is_some_and(|f| f.info.parent == waiting.from) {
                folders.push(id);
            } else if self.items.get(&id).is_some_and(|item| item.parent == waiting.from) {
                items.push(id);
            }
        }
        // the system folders and every folder above them
        let mut held: HashSet<Uuid> = HashSet::new();
        if !folders.is_empty() {
            for (id, folder) in &self.folders {
                if matches!(folder.info.type_default, -1 | 47 | 54) && *id != self.root && *id != self.lib_root {
                    continue;
                }
                let mut above = Some(*id);
                while let Some(id) = above.filter(|id| held.insert(*id)) {
                    above = self.folders.get(&id).map(|folder| folder.info.parent);
                }
            }
        }
        let in_library = |id: &Uuid| self.folders.get(id).is_some_and(|folder| folder.library);
        // a read on its way may still list them, also those not known here yet
        let told: Vec<Uuid> = folders
            .iter()
            .filter(|id| !held.contains(id) && !in_library(id))
            .chain(
                items
                    .iter()
                    .filter(|id| !self.items.get(id).is_some_and(|item| in_library(&item.parent))),
            )
            .filter(|id| !id.is_nil())
            .copied()
            .collect();
        let gone: Vec<Uuid> = folders
            .iter()
            .filter(|id| self.folders.contains_key(id) && !held.contains(id) && !in_library(id))
            .chain(
                items
                    .iter()
                    .filter(|id| self.items.get(id).is_some_and(|item| !in_library(&item.parent))),
            )
            .copied()
            .collect();
        let reading = self.drop_from_reads(&told, None);
        let until = std::time::Instant::now() + ITEM_READ_DEADLINE;
        self.removed_items
            .extend(told.iter().filter(|id| items.contains(id)).map(|id| (*id, until)));
        if gone.is_empty() {
            return;
        }
        log::info!("inventory: {} entries removed by the simulator", gone.len());
        let parents: HashSet<Uuid> = gone
            .iter()
            .filter_map(|id| {
                self.items
                    .get(id)
                    .map(|item| item.parent)
                    .or_else(|| self.folders.get(id).map(|folder| folder.info.parent))
            })
            .collect();
        for id in parents {
            let Some(folder) = self.folders.get_mut(&id) else { continue };
            match folder.state {
                _ if reading.contains(&id) => {
                    self.changed_while_read.insert(id);
                }
                FetchState::Fetched if folder.info.version >= 0 => {
                    folder.info.version = folder.info.version.saturating_add(1);
                }
                _ => {}
            }
        }
        let answered = if folders.is_empty() {
            HashSet::new()
        } else {
            self.being_read(true)
        };
        self.remove(&gone);
        // the reads of the folders gone with them are not to be filed
        for id in answered.into_iter().filter(|id| !self.folders.contains_key(id)) {
            self.removed_while_read.entry(id).or_default().insert(id);
        }
    }

    /// The folders a read on its way may answer for: those asked for, and
    /// those under them not read yet, whose contents a recursive read brings
    /// along (`FetchInventoryTree`); with `read_too`, the others under them as
    /// well.
    fn being_read(&self, read_too: bool) -> HashSet<Uuid> {
        let asked = |folder: &Folder| folder.state == FetchState::Fetching;
        let mut below: Vec<Uuid> = self.folders.iter().filter(|(_, f)| asked(f)).map(|(id, _)| *id).collect();
        let mut reading: HashSet<Uuid> = below.iter().copied().collect();
        let mut seen = reading.clone();
        while let Some(folder) = below.pop().and_then(|id| self.folders.get(&id)) {
            for id in folder.children.iter().filter(|id| seen.insert(**id)) {
                if read_too || self.folders.get(id).is_some_and(|f| f.state != FetchState::Fetched) {
                    reading.insert(*id);
                }
                below.push(*id);
            }
        }
        reading
    }

    /// The reads on their way, but that of `except`, no longer file `ids`.
    /// Returns the folders being read.
    fn drop_from_reads(&mut self, ids: &[Uuid], except: Option<Uuid>) -> HashSet<Uuid> {
        if ids.is_empty() {
            return HashSet::new();
        }
        // (a recursive read lists the contents of those read before as well)
        for folder in self.being_read(true).into_iter().filter(|id| Some(*id) != except) {
            self.removed_while_read.entry(folder).or_default().extend(ids);
        }
        self.being_read(false)
    }

    /// `id` is in `parent` (again): a read of that folder from before does not
    /// know it and is asked again, while those of the others still leave it
    /// out.
    fn listed_again(&mut self, id: Uuid, parent: Uuid) {
        if self.removed_while_read.get_mut(&parent).is_some_and(|gone| gone.remove(&id)) {
            self.changed_while_read.insert(parent);
        }
    }

    /// LLInventoryModel::processMoveInventoryItem: the simulator moved an
    /// item, renamed when `name` says so, or a folder. The reference ignores
    /// an item it does not know and files one under a folder it does not
    /// know, where no list shows it; here the folder of the first is read
    /// again, and the second stays where it was until its new folder is
    /// known (`settle_moves`). Moves are applied as they come, like there:
    /// the messages carry no order of their own.
    pub fn server_moved(&mut self, id: Uuid, parent: Uuid, folder: bool, name: Option<String>) {
        let from = if folder {
            self.folders.get(&id).map(|f| f.info.parent)
        } else {
            self.items.get(&id).map(|item| item.parent)
        };
        let in_library = |id: &Uuid| self.folders.get(id).is_some_and(|folder| folder.library);
        if in_library(&parent) || from.as_ref().is_some_and(in_library) {
            return;
        }
        self.waiting_moves.remove(&id);
        let Some(from) = from else {
            if !folder {
                // a read of its old folder, whichever that is, may still list it
                self.drop_from_reads(&[id], Some(parent));
                self.listed_again(id, parent);
                self.read_again(parent);
            }
            return;
        };
        if !self.folders.contains_key(&parent) {
            log::warn!("inventory: a move to a folder not known waits for that folder");
            let waiting = WaitingMove {
                from,
                to: parent,
                folder,
                name,
            };
            self.waiting_moves.insert(id, waiting);
            return;
        }
        let reading = self.being_read(false);
        self.changed_while_read
            .extend([from, parent].into_iter().filter(|id| reading.contains(id)));
        if folder {
            if let Some(f) = self.folders.get(&id) {
                let mut moved = f.info.clone();
                moved.parent = parent;
                self.server_updated(vec![moved], Vec::new());
            }
        } else if let Some(item) = self.items.get(&id) {
            let mut moved = item.clone();
            moved.parent = parent;
            if let Some(name) = name {
                moved.name = name;
            }
            self.server_updated(Vec::new(), vec![moved]);
        }
    }

    /// The moves whose folder is known by now, unless the entry has been
    /// moved elsewhere since.
    fn settle_moves(&mut self) {
        if self.waiting_moves.is_empty() {
            return;
        }
        let (folders, items) = (&self.folders, &self.items);
        let ready: Vec<(Uuid, WaitingMove)> = self
            .waiting_moves
            .extract_if(|_, waiting| folders.contains_key(&waiting.to))
            .collect();
        let ready: Vec<_> = ready
            .into_iter()
            .filter(|(id, waiting)| {
                let parent = if waiting.folder {
                    folders.get(id).map(|f| f.info.parent)
                } else {
                    items.get(id).map(|item| item.parent)
                };
                parent == Some(waiting.from)
            })
            .collect();
        for (id, waiting) in ready {
            self.server_moved(id, waiting.to, waiting.folder, waiting.name);
        }
    }

    /// Read a folder's contents again after a change of the simulator's the
    /// model could not apply; one not read yet waits for its first read.
    fn read_again(&mut self, id: Uuid) {
        match self.folders.get(&id).map(|folder| folder.state) {
            Some(FetchState::Fetching | FetchState::Unknown) if self.being_read(false).contains(&id) => {
                self.changed_while_read.insert(id);
            }
            Some(FetchState::Fetched) if !self.too_big.contains(&id) => {
                self.mark_unread([id]);
                self.request(id);
            }
            _ => {}
        }
    }

    /// Write fetched folders and their items (LLInventoryModel::saveToFile).
    pub fn save_cache(&self, path: &std::path::Path) {
        let Some(bytes) = self.cache_bytes() else {
            return;
        };
        // The encoding is the snapshot; its sealing and writing go to a
        // save thread (saves.rs): a large inventory on a slow disk held the
        // frame for over a minute at exit (#3466). The exit waits for it
        // with a bound, and the next login's read waits for it. It is
        // sealed as it is written, without a sealed copy in memory: on a
        // PC out of memory, the save of before failed at logout while its
        // encoding grew by doubling (#5389).
        let path = path.to_path_buf();
        crate::saves::replace(path.clone(), move || {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let tmp = path.with_extension("tmp");
            let saved = crate::cache::write_streamed(&tmp, &bytes).and_then(|()| std::fs::rename(&tmp, &path));
            if let Err(e) = saved {
                log::warn!("inventory cache not saved: {e}");
            }
        });
    }

    /// The cache file's plain bytes, None when there is nothing to save.
    /// Written as binary LLSD straight from the folders and items, without
    /// the [`Llsd`] tree of before: that tree took about five times the
    /// size of its encoding (555 MB for 200,000 items, 105 MB encoded), all
    /// of it allocated on the frame thread at logout, where #4806 stood
    /// still in its copies of the names. A first pass counts the bytes, so
    /// the buffer is allocated once at its size; when the allocator refuses
    /// that memory, the save is skipped instead of ending the viewer. In
    /// #5389 mimalloc faulted inside the allocation instead of refusing it:
    /// what helps there is the smaller peak, not the skip.
    fn cache_bytes(&self) -> Option<Vec<u8>> {
        use aurora_llsd::binary::{Count, Writer};
        let excluded = self.outgoing.uncached_folders(&self.items);
        let folders: Vec<&Folder> = self
            .folders
            .values()
            .filter(|f| f.state == FetchState::Fetched && !excluded.contains(&f.info.id))
            .collect();
        if folders.is_empty() && excluded.is_empty() {
            return None;
        }
        let items: Vec<&InvItem> = folders
            .iter()
            .flat_map(|f| f.items.iter().filter_map(|id| self.items.get(id)))
            .collect();
        let mut count = Writer::new(Count::default());
        write_cache(&mut count, &folders, &items);
        let len = count.into_inner().0;
        let mut buffer = Vec::new();
        if let Err(e) = buffer.try_reserve_exact(len) {
            log::warn!("inventory cache not saved: no memory for its {len} bytes: {e}");
            return None;
        }
        let mut out = Writer::new(buffer);
        write_cache(&mut out, &folders, &items);
        let bytes = out.into_inner();
        debug_assert_eq!(bytes.len(), len);
        Some(bytes)
    }

    /// Restore cached folders whose version still matches the login
    /// skeleton (LLInventoryModel::loadSkeleton): they need no fetch. The
    /// file was read by [`read_cache`]; what is left here is cheap. What
    /// arrived while the file was being read is newer than the cache: an
    /// item already known is kept, and a folder that received one is left
    /// to the fetch.
    pub fn apply_cache(&mut self, cache: CachedInventory) -> usize {
        let touched: HashSet<Uuid> = self.items.values().map(|it| it.parent).collect();
        let excluded = self.outgoing.uncached_folders(&self.items);
        let mut valid = 0;
        for c in cache.folders {
            if excluded.contains(&c.id) {
                continue;
            }
            let Some(cur) = self.folders.get_mut(&c.id) else {
                continue;
            };
            if cur.state != FetchState::Unknown || cur.info.version != c.version || cur.info.version < 0 || touched.contains(&c.id) {
                continue;
            }
            cur.info.favorite = c.favorite;
            cur.info.favorite_known = true;
            cur.info.thumbnail = c.thumbnail;
            cur.state = FetchState::Fetched;
            let mut listed = Vec::with_capacity(c.items.len());
            let mut renamed = false;
            for mut it in c.items {
                // removed by the simulator while the file was being read
                if self.removed_items.contains_key(&it.id) {
                    continue;
                }
                // caches written before the cards' target was read
                let name_before = (it.asset_type == 2).then(|| it.name.clone());
                calling_card_target(&mut it, &self.card_names, &mut self.cards_to_name);
                renamed |= name_before.is_some_and(|name| name != it.name);
                if !self.items.contains_key(&it.id) {
                    listed.push(it.id);
                    self.items.insert(it.id, it);
                }
            }
            // a card renamed from a name another card of that resident has
            // already taken moves to its sorted place, as the file's order is
            // the old name's (`item_order_key`)
            if renamed {
                let items = &self.items;
                listed.sort_by_cached_key(|id| items.get(id).map(item_order_key).unwrap_or_default());
            }
            if let Some(cur) = self.folders.get_mut(&c.id) {
                cur.items = listed;
            }
            valid += 1;
        }
        self.generation += 1;
        valid
    }

    /// While the cache file is being read, folder requests wait: a folder the
    /// cache holds must not be fetched. [`Inventory::release_requests`] ends it.
    pub fn hold_requests(&mut self) {
        self.held.get_or_insert_with(Vec::new);
    }

    /// Queue the requests made since [`Inventory::hold_requests`], for the
    /// folders the cache did not restore.
    pub fn release_requests(&mut self) {
        for id in self.held.take().unwrap_or_default() {
            self.request(id);
        }
    }
}

/// LLInventoryModel::updateItem (indra/newview/llinventorymodel.cpp): a
/// calling card made by a viewer (create_inventory_callingcard, a resident
/// dragged into the inventory) is created by its owner and names its resident
/// by key in its description. That key becomes the card's creator, which
/// every calling card action reads: without it, opening the card showed our
/// own profile. The friendship cards made by the server have no key there.
/// The card is also renamed to the resident's user name, here and only
/// here (never sent): at once with the name last given to a card of theirs
/// (`names`), and by `Inventory::name_calling_cards` from the name cache
/// (`pending`), as LLViewerInventoryItem::onCallingCardNameLookup does. Such a card can
/// arrive with no name at all (#3473).
fn calling_card_target(item: &mut InvItem, names: &HashMap<Uuid, String>, pending: &mut HashSet<Uuid>) {
    let Some(id) = calling_card_key(item) else { return };
    item.creator = id;
    if let Some(name) = names.get(&id) {
        item.name = name.clone();
    }
    // asked again of the name cache, which may know a newer name
    pending.insert(item.id);
}

/// The resident a calling card names by key in its description.
fn calling_card_key(item: &InvItem) -> Option<Uuid> {
    // LLUUID::set accepts the 36-character hyphenated form
    (item.asset_type == 2 && item.desc.len() == 36)
        .then(|| Uuid::try_parse(&item.desc).ok())
        .flatten()
}

/// One folder of the cache file: the version it was saved at and its items,
/// in display order.
struct CachedFolder {
    id: Uuid,
    version: i32,
    favorite: bool,
    thumbnail: Uuid,
    items: Vec<InvItem>,
}

/// An inventory cache file, read and decoded ([`read_cache`]).
pub struct CachedInventory {
    folders: Vec<CachedFolder>,
}

/// The document of the cache file, `{version, folders, items}`, read back by
/// [`read_cache`]. Each map is opened with its count of keys: a key added
/// here raises the count, and `CACHE_VERSION` when [`read_cache`] needs it.
fn write_cache<S: aurora_llsd::binary::Sink>(w: &mut aurora_llsd::binary::Writer<S>, folders: &[&Folder], items: &[&InvItem]) {
    w.begin_map(3);
    w.key("version");
    w.integer(CACHE_VERSION);
    w.key("folders");
    w.begin_array(folders.len());
    for f in folders {
        let f = &f.info;
        w.begin_map(7);
        w.key("id");
        w.uuid(&f.id);
        w.key("parent");
        w.uuid(&f.parent);
        w.key("name");
        w.string(&f.name);
        w.key("type");
        w.integer(f.type_default);
        w.key("version");
        w.integer(f.version);
        w.key("favorite");
        w.boolean(f.favorite);
        w.key("thumbnail");
        w.uuid(&f.thumbnail);
        w.end_map();
    }
    w.end_array();
    w.key("items");
    w.begin_array(items.len());
    for it in items {
        w.begin_map(23);
        w.key("id");
        w.uuid(&it.id);
        w.key("parent");
        w.uuid(&it.parent);
        w.key("name");
        w.string(&it.name);
        w.key("desc");
        w.string(&it.desc);
        w.key("asset_type");
        w.integer(it.asset_type);
        w.key("inv_type");
        w.integer(it.inv_type);
        w.key("asset_id");
        w.uuid(&it.asset_id);
        w.key("flags");
        w.integer(it.flags as i32);
        w.key("favorite");
        w.boolean(it.favorite);
        w.key("thumbnail");
        w.uuid(&it.thumbnail);
        w.key("base_mask");
        w.integer(it.base_mask as i32);
        w.key("owner_mask");
        w.integer(it.owner_mask as i32);
        w.key("last_owner");
        w.uuid(&it.last_owner);
        w.key("group_id");
        w.uuid(&it.group_id);
        w.key("group_owned");
        w.boolean(it.group_owned);
        w.key("sale_type");
        w.integer(i32::from(it.sale_type));
        w.key("sale_price");
        w.integer(it.sale_price);
        w.key("creator");
        w.uuid(&it.creator);
        w.key("created_at");
        w.integer(it.created_at as i32);
        w.key("owner");
        w.uuid(&it.owner);
        w.key("group_mask");
        w.integer(it.group_mask as i32);
        w.key("everyone_mask");
        w.integer(it.everyone_mask as i32);
        w.key("next_owner_mask");
        w.integer(it.next_owner_mask as i32);
        w.end_map();
    }
    w.end_array();
    w.end_map();
}

/// Read a cache file written by [`Inventory::save_cache`]. Everything that
/// costs is here and needs no inventory, so that it runs off the main thread
/// (27 ms for 6 500 items when it was done while the login reply was applied):
/// the file, its LLSD document, the items and their order in each folder,
/// as `sort_children` gives it.
pub fn read_cache(path: &std::path::Path) -> Option<CachedInventory> {
    read_cache_with_timeout(path, std::time::Duration::from_secs(10))
}

fn read_cache_with_timeout(path: &std::path::Path, timeout: std::time::Duration) -> Option<CachedInventory> {
    // A slow logout save may still be replacing a snapshot with different
    // no-copy originals. The login can fetch these folders from the server.
    if !crate::saves::wait_for(path, timeout) {
        return None;
    }
    let bytes = crate::cache::read_touch(path).ok()?;
    let (doc, _) = aurora_llsd::from_binary_local(&bytes).ok()?;
    if doc["version"].as_i32() != CACHE_VERSION {
        return None;
    }
    let mut by_parent: HashMap<Uuid, Vec<InvItem>> = HashMap::new();
    // old caches listed an item once per folder that showed it
    let mut seen = HashSet::new();
    for v in doc["items"].as_array() {
        let parent = v["parent"].as_uuid();
        let it = InvItem {
            id: v["id"].as_uuid(),
            parent,
            name: v["name"].to_string_value(),
            desc: v["desc"].to_string_value(),
            asset_type: v["asset_type"].as_i32(),
            inv_type: v["inv_type"].as_i32(),
            asset_id: v["asset_id"].as_uuid(),
            flags: v["flags"].as_i32() as u32,
            favorite: v["favorite"].as_bool(),
            favorite_known: true,
            creator: v["creator"].as_uuid(),
            created_at: v["created_at"].as_i32() as i64,
            owner: v["owner"].as_uuid(),
            group_mask: v["group_mask"].as_i32() as u32,
            everyone_mask: v["everyone_mask"].as_i32() as u32,
            next_owner_mask: v["next_owner_mask"].as_i32() as u32,
            thumbnail: v["thumbnail"].as_uuid(),
            thumbnail_known: true,
            base_mask: v["base_mask"].as_u32(),
            owner_mask: v["owner_mask"].as_u32(),
            last_owner: v["last_owner"].as_uuid(),
            group_id: v["group_id"].as_uuid(),
            group_owned: v["group_owned"].as_bool(),
            sale_type: v["sale_type"].as_u32() as u8,
            sale_price: v["sale_price"].as_i32(),
        };
        if it.id.is_nil() || !seen.insert(it.id) {
            continue;
        }
        by_parent.entry(parent).or_default().push(it);
    }
    let folders = doc["folders"]
        .as_array()
        .iter()
        .map(|f| {
            let id = f["id"].as_uuid();
            let mut items = by_parent.remove(&id).unwrap_or_default();
            items.sort_by_cached_key(item_order_key);
            CachedFolder {
                id,
                version: f["version"].as_i32(),
                favorite: f["favorite"].as_bool(),
                thumbnail: f["thumbnail"].as_uuid(),
                items,
            }
        })
        .collect();
    Some(CachedInventory { folders })
}

/// [`read_cache`] on its own thread; the receiver gets one answer (`None`:
/// no usable cache), or hangs up if the thread could not start.
pub fn read_cache_in_background(path: std::path::PathBuf) -> crossbeam_channel::Receiver<Option<CachedInventory>> {
    let (tx, rx) = crossbeam_channel::bounded(1);
    let spawned = std::thread::Builder::new().name("aurora-inventory-cache".into()).spawn(move || {
        let _ = tx.send(read_cache(&path));
    });
    if let Err(e) = spawned {
        log::warn!("cannot start the inventory cache reader: {e}");
    }
    rx
}

/// The order of a folder's items: `sort_children`, a new or renamed item
/// (`add_items_inner`) and a renamed calling card (`name_calling_cards`)
/// place them by it, so all agree.
fn item_order_key(item: &InvItem) -> crate::natural_order::Key {
    crate::natural_order::key(&item.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_transient_item_failures_are_not_confirmation_of_a_broken_link() {
        let mut inv = Inventory::default();
        let item = Uuid::from_u128(2);
        for _ in 0..300 {
            inv.items_failed(&[item]);
        }
        assert!(!inv.broken(&item));
        assert!(!inv.missing_items.contains(&item));
        assert!(
            inv.take_item_retries().is_empty(),
            "retry budget is finite without declaring deletion"
        );
    }

    #[test]
    fn recovery_a_late_item_failure_does_not_override_a_successful_read() {
        let mut inv = Inventory::default();
        let id = Uuid::from_u128(2);
        inv.add_items(vec![InvItem {
            id,
            name: "Recovered".into(),
            ..Default::default()
        }]);
        inv.items_failed(&[id]);
        assert!(!inv.item_failures.contains_key(&id));
        assert!(inv.take_item_retries().is_empty());
    }

    #[test]
    fn inventory_total_counts_folders_library_trash_and_links() {
        let id = Uuid::from_u128;
        let mut inv = Inventory {
            root: id(1),
            lib_root: id(2),
            ..Default::default()
        };
        assert_eq!(inv.total_count(), 0);
        for (n, parent, kind, library) in [
            (1, 0, 8, false),
            (2, 0, 8, true),
            (3, 1, 14, false),
            (4, 2, -1, true),
            (5, 1, -1, false),
        ] {
            inv.folders.insert(
                id(n),
                Folder {
                    info: InvFolder {
                        id: id(n),
                        parent: id(parent),
                        type_default: kind,
                        ..Default::default()
                    },
                    children: Vec::new(),
                    items: Vec::new(),
                    state: FetchState::Unknown,
                    library,
                },
            );
        }
        inv.add_items(
            [
                (100, 1, 6, 0),
                (101, 4, 6, 0),
                (102, 1, 24, 100),
                (103, 1, 24, 999),
                (104, 1, 25, 5),
                (105, 3, 6, 0),
            ]
            .into_iter()
            .map(|(n, parent, asset_type, target)| InvItem {
                id: id(n),
                parent: id(parent),
                asset_type,
                asset_id: id(target),
                ..Default::default()
            })
            .collect(),
        );
        inv.items_missing(vec![id(999)]);
        assert_eq!(inv.item_count(), 6, "item-only consumers retain their count");
        assert_eq!(
            inv.total_count(),
            11,
            "five folders plus six records, including aliases and a broken link"
        );
        // Moving a record or receiving it again never counts it twice.
        let mut moved = inv.items[&id(100)].clone();
        moved.parent = id(5);
        inv.add_items(vec![moved.clone(), moved]);
        assert_eq!(inv.total_count(), 11);
        inv.remove(&[id(3)]);
        assert_eq!(inv.total_count(), 9, "removing Trash removes its category and contained item");
        let folder = InvFolder {
            id: id(6),
            parent: inv.root,
            ..Default::default()
        };
        inv.created_folders(vec![folder.clone(), folder]);
        assert_eq!(inv.total_count(), 10, "a new empty folder counts once");
    }

    fn fixture() -> Inventory {
        let mut inv = Inventory {
            root: Uuid::from_u128(800),
            ..Default::default()
        };
        inv.folders.insert(
            inv.root,
            Folder {
                info: InvFolder {
                    id: inv.root,
                    parent: Uuid::nil(),
                    name: aurora_i18n::tr!("common-inventory").into(),
                    type_default: 8,
                    version: 1,
                    ..Default::default()
                },
                children: Vec::new(),
                items: Vec::new(),
                state: FetchState::Fetched,
                library: false,
            },
        );
        super::super::appearance::seed_demo(&mut inv, Uuid::from_u128(1));
        inv
    }

    /// Every folder's lists of subfolders and items, in their order.
    fn lists(inv: &Inventory) -> HashMap<Uuid, (Vec<Uuid>, Vec<Uuid>)> {
        inv.folders
            .iter()
            .map(|(id, f)| (*id, (f.children.clone(), f.items.clone())))
            .collect()
    }

    #[test]
    fn removing_nothing_leaves_every_list_as_it_was() {
        let mut inv = fixture();
        let before = lists(&inv);
        let generation = inv.generation;
        // what the reply of a new outfit link asks
        inv.remove(&[]);
        assert_eq!(inv.generation, generation + 1, "still marked changed");
        assert_eq!(lists(&inv), before);
    }

    #[test]
    fn removing_a_link_takes_it_out_of_its_folder_only() {
        let mut inv = fixture();
        let cof = super::super::appearance::cof(&inv).expect("COF");
        assert!(inv.folders[&cof].items.len() >= 3, "the demo outfit links several items");
        let link = inv.folders[&cof].items[1];
        let mut expected = lists(&inv);
        expected.get_mut(&cof).expect("COF").1.retain(|id| *id != link);
        let generation = inv.generation;
        inv.remove(&[link]);
        assert!(!inv.items.contains_key(&link));
        assert_eq!(lists(&inv), expected, "the other entries keep their order");
        assert_eq!(inv.generation, generation + 1);
    }

    #[test]
    fn removing_a_folder_takes_its_tree_and_keeps_its_parents_order() {
        let mut inv = fixture();
        // a folder with items, among several subfolders of its parent
        let (folder, parent) = inv
            .folders
            .values()
            .filter(|f| !f.items.is_empty() && f.children.is_empty())
            .filter_map(|f| {
                let parent = inv.folders.get(&f.info.parent)?;
                (parent.children.len() >= 2).then_some((f.info.id, parent.info.id))
            })
            .min()
            .expect("a folder with items and siblings");
        let inside = inv.folders[&folder].items.clone();
        let mut expected = lists(&inv);
        expected.remove(&folder);
        expected.get_mut(&parent).expect("parent").0.retain(|id| *id != folder);
        // (with an id the inventory does not know, already taken out here)
        inv.remove(&[folder, Uuid::from_u128(0xdead)]);
        assert!(!inv.folders.contains_key(&folder));
        assert!(inside.iter().all(|id| !inv.items.contains_key(id)), "its items went with it");
        assert_eq!(lists(&inv), expected);
    }

    #[test]
    fn fetched_link_targets_are_stored_under_their_own_parent_once() {
        let mut inv = fixture();
        let folder = Uuid::from_u128(704);
        let original = inv.items.remove(&Uuid::from_u128(723)).expect("original");
        inv.folders.get_mut(&inv.root).expect("root").items.retain(|id| *id != original.id);
        let mut link = inv.items[&inv.folders[&folder].items[0]].clone();
        link.asset_id = original.id;
        for _ in 0..2 {
            inv.apply(vec![FolderContents {
                folder_id: folder,
                owner_id: Uuid::from_u128(1),
                version: 4,
                folders: Vec::new(),
                items: vec![link.clone(), original.clone(), link.clone()],
            }]);
            assert_eq!(
                inv.folders[&folder].items,
                vec![link.id],
                "only direct children belong to the outfit"
            );
            assert_eq!(inv.items[&original.id].parent, original.parent, "linked target is retained");
            assert_eq!(inv.folders[&inv.root].items.iter().filter(|id| **id == original.id).count(), 1);
        }
    }

    #[test]
    fn folder_readback_removes_obsolete_links_only_after_an_accepted_snapshot() {
        let mut inv = fixture();
        let folder = Uuid::from_u128(704);
        let links = inv.folders[&folder].items.clone();
        let original = inv.items[&inv.items[&links[0]].asset_id].clone();
        let others = inv.folders[&Uuid::from_u128(701)].items.clone();
        let snapshot = FolderContents {
            folder_id: folder,
            owner_id: Uuid::from_u128(1),
            version: 10,
            folders: Vec::new(),
            items: links.iter().map(|id| inv.items[id].clone()).chain([original.clone()]).collect(),
        };
        inv.apply(vec![snapshot.clone()]);
        inv.apply(vec![FolderContents {
            version: 9,
            items: Vec::new(),
            ..snapshot.clone()
        }]);
        assert!(links.iter().all(|id| inv.items.contains_key(id)), "ignore older readback");
        inv.apply(vec![FolderContents {
            version: 11,
            items: Vec::new(),
            ..snapshot
        }]);
        assert!(
            links.iter().all(|id| !inv.items.contains_key(id)),
            "remove the obsolete link records"
        );
        assert!(inv.folders[&folder].items.is_empty());
        assert_eq!(
            inv.items[&original.id].parent, original.parent,
            "keep linked originals in their own folder"
        );
        assert!(
            others.iter().all(|id| inv.items.contains_key(id)),
            "keep other outfits' links to the same originals"
        );
    }

    #[test]
    fn changing_an_item_parent_removes_the_old_membership() {
        let mut inv = fixture();
        let mut item = inv.items[&Uuid::from_u128(723)].clone();
        let old = item.parent;
        item.parent = Uuid::from_u128(702);
        inv.add_items(vec![item.clone(), item.clone()]);
        assert!(!inv.folders[&old].items.contains(&item.id));
        assert_eq!(inv.folders[&item.parent].items, vec![item.id]);
    }

    #[test]
    fn new_copy_folders_and_items_appear_without_a_snapshot_and_survive_stale_reads() {
        for early_notification in [false, true] {
            let mut inv = fixture();
            let parent = Uuid::from_u128(9700);
            let child = Uuid::from_u128(9701);
            if early_notification {
                inv.server_updated(
                    vec![
                        InvFolder {
                            id: parent,
                            parent: inv.root,
                            name: "Copied folder".into(),
                            type_default: -1,
                            version: -1,
                            ..Default::default()
                        },
                        InvFolder {
                            id: child,
                            parent,
                            name: "Nested folder".into(),
                            type_default: -1,
                            version: -1,
                            ..Default::default()
                        },
                    ],
                    Vec::new(),
                );
            }
            inv.created_folders(vec![
                InvFolder {
                    id: parent,
                    parent: inv.root,
                    name: "Copied folder".into(),
                    type_default: -1,
                    version: 1,
                    ..Default::default()
                },
                InvFolder {
                    id: child,
                    parent,
                    name: "Nested folder".into(),
                    type_default: -1,
                    version: 1,
                    ..Default::default()
                },
            ]);
            assert_eq!(inv.folders[&parent].children, vec![child]);
            assert_eq!(inv.folders[&parent].state, FetchState::Fetched);
            assert_eq!(inv.folders[&parent].info.version, 2);
            let mut copied = inv.items[&Uuid::from_u128(723)].clone();
            copied.id = Uuid::from_u128(9900);
            copied.parent = child;
            inv.server_updated(Vec::new(), vec![copied.clone()]);
            assert_eq!(inv.folders[&child].items, vec![copied.id]);
            assert_eq!(inv.folders[&child].info.version, 2);
            inv.server_updated(Vec::new(), vec![copied.clone()]);
            assert_eq!(
                inv.folders[&child].info.version, 2,
                "duplicate records do not invent a newer version"
            );
            inv.apply(vec![FolderContents {
                folder_id: child,
                owner_id: Uuid::from_u128(1),
                version: 1,
                folders: Vec::new(),
                items: Vec::new(),
            }]);
            assert_eq!(inv.folders[&child].items, vec![copied.id]);
            assert!(inv.items.contains_key(&Uuid::from_u128(723)), "copy keeps the original");
        }
    }

    /// #3025: a folder delivered by BulkUpdate must be fetched so its date
    /// (newest descendant) sorts it with its contents, without waiting for expand.
    #[test]
    fn bulk_updated_folders_are_queued_for_fetch() {
        let mut inv = fixture();
        let id = Uuid::from_u128(9801);
        inv.bulk_updated(
            vec![InvFolder {
                id,
                parent: inv.root,
                name: "Gift folder".into(),
                type_default: -1,
                version: -1,
                ..Default::default()
            }],
            Vec::new(),
        );
        assert_eq!(inv.folders[&id].state, FetchState::Fetching);
        assert!(
            inv.queue.iter().any(|(queued, _)| *queued == id),
            "descendent fetch queued: {:?}",
            inv.queue
        );
    }

    /// OpenSim's contents buy: InventoryDescendents delivers the new folder
    /// under root, then a complete listing of that folder stamps its version
    /// and items through InventoryContents.
    #[test]
    fn inventory_descendents_buy_folder_and_items_appear() {
        let mut inv = fixture();
        let bought = Uuid::from_u128(9810);
        let item = Uuid::from_u128(9811);
        let shirt = InvItem {
            id: item,
            parent: bought,
            name: "Shirt".into(),
            asset_type: 6,
            inv_type: 6,
            owner: Uuid::from_u128(1),
            ..Default::default()
        };
        inv.descendents_updated(
            inv.root,
            5,
            vec![InvFolder {
                id: bought,
                parent: inv.root,
                name: "Object Contents".into(),
                type_default: -1,
                version: -1,
                ..Default::default()
            }],
            Vec::new(),
        );
        assert!(inv.folders.contains_key(&bought));
        assert_eq!(inv.folders[&bought].info.parent, inv.root);
        // Same order as the session helper: InventoryDescendents then a complete
        // InventoryContents for the bought folder (Descendents matches).
        inv.descendents_updated(bought, 1, Vec::new(), vec![shirt.clone()]);
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: bought,
                owner_id: Uuid::from_u128(1),
                version: 1,
                folders: Vec::new(),
                items: vec![shirt],
            }],
            true,
        );
        assert_eq!(inv.items[&item].parent, bought);
        assert_eq!(inv.folders[&bought].state, FetchState::Fetched);
        assert_eq!(inv.folders[&bought].info.version, 1);
        assert!(inv.folders[&bought].items.contains(&item));
    }

    /// A stub seeded for an InventoryDescendents listing must not match
    /// type_default 0 (Texture) in system-folder lookups.
    #[test]
    fn inventory_descendents_stub_skips_type_default_lookups() {
        let mut inv = fixture();
        let folder = Uuid::from_u128(9815);
        assert!(!inv.folders.contains_key(&folder));
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: Uuid::from_u128(1),
                version: 1,
                folders: Vec::new(),
                items: Vec::new(),
            }],
            true,
        );
        assert_eq!(inv.folders[&folder].info.type_default, -1);
        assert_ne!(inv.system_folder(0), Some(folder), "stub must not win Texture (type 0) lookups");
    }

    /// Several partial InventoryDescendents packets of the same newer version
    /// must all apply; only an older listing version is rejected. Partials
    /// must not certify the confirmed cache version.
    #[test]
    fn inventory_descendents_partial_packets_of_same_version_all_apply() {
        let mut inv = fixture();
        inv.owner = Uuid::from_u128(1);
        let owner = inv.owner;
        let folder = Uuid::from_u128(9825);
        let mk = |n: u128, name: &str| InvItem {
            id: Uuid::from_u128(n),
            parent: folder,
            name: name.into(),
            asset_type: 6,
            inv_type: 6,
            owner,
            ..Default::default()
        };
        inv.descendents_updated(
            inv.root,
            5,
            vec![InvFolder {
                id: folder,
                parent: inv.root,
                name: "Bought".into(),
                type_default: -1,
                version: -1,
                ..Default::default()
            }],
            Vec::new(),
        );
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: inv.owner,
                version: 5,
                folders: Vec::new(),
                items: vec![mk(9826, "First")],
            }],
            true,
        );
        assert_eq!(inv.folders[&folder].info.version, 5);
        assert_eq!(inv.folders[&folder].state, FetchState::Fetched);

        inv.descendents_updated(folder, 6, Vec::new(), vec![mk(9827, "Second")]);
        inv.descendents_updated(folder, 6, Vec::new(), vec![mk(9828, "Third")]);
        inv.descendents_updated(folder, 6, Vec::new(), vec![mk(9829, "Fourth")]);
        assert!(inv.items.contains_key(&Uuid::from_u128(9827)));
        assert!(inv.items.contains_key(&Uuid::from_u128(9828)));
        assert!(inv.items.contains_key(&Uuid::from_u128(9829)));
        assert_eq!(inv.folders[&folder].info.version, 5, "partials do not certify cache version");
        assert_eq!(inv.listing_versions.get(&folder), Some(&6));

        let mut stale = mk(9827, "Stale");
        inv.descendents_updated(folder, 5, Vec::new(), vec![stale.clone()]);
        assert_eq!(inv.items[&Uuid::from_u128(9827)].name, "Second");
        stale.name = "Still stale".into();
        inv.descendents_updated(folder, 5, Vec::new(), vec![stale]);
        assert_eq!(inv.items[&Uuid::from_u128(9827)].name, "Second");
        assert_eq!(inv.folders[&folder].info.version, 5);
        assert_eq!(inv.listing_versions.get(&folder), Some(&6));
    }

    /// A partial higher-version listing must not certify the cache at the new
    /// version, while still accepting later same-version partials and rejecting
    /// strictly older listings.
    #[test]
    fn inventory_descendents_partial_does_not_certify_cache_version() {
        let mut inv = fixture();
        inv.owner = Uuid::from_u128(1);
        let owner = inv.owner;
        let folder = Uuid::from_u128(9850);
        let mk = |n: u128, name: &str| InvItem {
            id: Uuid::from_u128(n),
            parent: folder,
            name: name.into(),
            asset_type: 6,
            inv_type: 6,
            owner,
            ..Default::default()
        };
        inv.descendents_updated(
            inv.root,
            5,
            vec![InvFolder {
                id: folder,
                parent: inv.root,
                name: "Bought".into(),
                type_default: -1,
                version: -1,
                ..Default::default()
            }],
            Vec::new(),
        );
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: inv.owner,
                version: 5,
                folders: Vec::new(),
                items: vec![mk(9851, "One"), mk(9852, "Two")],
            }],
            true,
        );
        assert_eq!(inv.folders[&folder].info.version, 5);
        assert_eq!(inv.folders[&folder].state, FetchState::Fetched);

        // Partial version-6 listing: items arrive, confirmed version stays 5.
        inv.descendents_updated(folder, 6, Vec::new(), vec![mk(9853, "Three")]);
        assert!(inv.items.contains_key(&Uuid::from_u128(9853)));
        assert_eq!(inv.folders[&folder].info.version, 5);
        assert_eq!(inv.listing_versions.get(&folder), Some(&6));

        let bytes = inv.cache_bytes().expect("cache");
        let (doc, _) = aurora_llsd::from_binary_local(&bytes).expect("cache llsd");
        let cached = doc["folders"]
            .as_array()
            .iter()
            .find(|f| f["id"].as_uuid() == folder)
            .expect("cached folder");
        assert_eq!(cached["version"].as_i32(), 5, "incomplete listing must not certify version 6");
        assert_eq!(cached["id"].as_uuid(), folder);

        // Later same-version partial still applies; older listing is rejected.
        inv.descendents_updated(folder, 6, Vec::new(), vec![mk(9854, "Four")]);
        assert!(inv.items.contains_key(&Uuid::from_u128(9854)));
        let mut stale = mk(9853, "Stale");
        inv.descendents_updated(folder, 5, Vec::new(), vec![stale.clone()]);
        assert_eq!(inv.items[&Uuid::from_u128(9853)].name, "Three");
        stale.name = "Still stale".into();
        inv.descendents_updated(folder, 4, Vec::new(), vec![stale]);
        assert_eq!(inv.items[&Uuid::from_u128(9853)].name, "Three");
        assert_eq!(inv.folders[&folder].info.version, 5);

        // A complete listing certifies the new version.
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: inv.owner,
                version: 6,
                folders: Vec::new(),
                items: vec![mk(9851, "One"), mk(9852, "Two"), mk(9853, "Three"), mk(9854, "Four")],
            }],
            true,
        );
        assert_eq!(inv.folders[&folder].info.version, 6);
        assert_eq!(inv.listing_versions.get(&folder), Some(&6));
    }

    /// A stale complete listing starts a refetch; a stale partial that arrives
    /// while Fetching must not overwrite newer records.
    #[test]
    fn inventory_descendents_rejects_stale_partial_during_refetch() {
        let mut inv = fixture();
        inv.owner = Uuid::from_u128(1);
        let folder = Uuid::from_u128(9835);
        let item = Uuid::from_u128(9836);
        let current = InvItem {
            id: item,
            parent: folder,
            name: "Current name".into(),
            asset_type: 6,
            inv_type: 6,
            owner: inv.owner,
            ..Default::default()
        };
        inv.descendents_updated(
            inv.root,
            5,
            vec![InvFolder {
                id: folder,
                parent: inv.root,
                name: "Bought".into(),
                type_default: -1,
                version: -1,
                ..Default::default()
            }],
            Vec::new(),
        );
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: inv.owner,
                version: 5,
                folders: Vec::new(),
                items: vec![current.clone()],
            }],
            true,
        );
        assert_eq!(inv.folders[&folder].info.version, 5);
        assert_eq!(inv.folders[&folder].state, FetchState::Fetched);

        // Stale complete listing: mark unread and refetch.
        let stale_ids = inv.apply_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: inv.owner,
                version: 4,
                folders: Vec::new(),
                items: vec![InvItem {
                    name: "Stale snapshot".into(),
                    ..current.clone()
                }],
            }],
            true,
        );
        assert_eq!(stale_ids, vec![folder]);
        assert_eq!(inv.folders[&folder].state, FetchState::Fetching);
        assert_eq!(inv.folders[&folder].info.version, 5);
        assert_eq!(inv.items[&item].name, "Current name");

        let mut stale_partial = current.clone();
        stale_partial.name = "Stale partial".into();
        inv.descendents_updated(folder, 4, Vec::new(), vec![stale_partial]);
        assert_eq!(inv.items[&item].name, "Current name");
        assert_eq!(inv.folders[&folder].info.version, 5);
        assert_eq!(inv.folders[&folder].state, FetchState::Fetching);
    }

    /// A second stale complete UDP listing during a refetch must not overwrite
    /// newer contents, while an authoritative HTTP refetch still applies.
    #[test]
    fn inventory_udp_snapshot_rejects_stale_complete_during_refetch() {
        let mut inv = fixture();
        inv.owner = Uuid::from_u128(1);
        let folder = Uuid::from_u128(9860);
        let item = Uuid::from_u128(9861);
        let current = InvItem {
            id: item,
            parent: folder,
            name: "Current name".into(),
            asset_type: 6,
            inv_type: 6,
            owner: inv.owner,
            ..Default::default()
        };
        inv.descendents_updated(
            inv.root,
            5,
            vec![InvFolder {
                id: folder,
                parent: inv.root,
                name: "Bought".into(),
                type_default: -1,
                version: -1,
                ..Default::default()
            }],
            Vec::new(),
        );
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: inv.owner,
                version: 5,
                folders: Vec::new(),
                items: vec![current.clone()],
            }],
            true,
        );
        assert_eq!(inv.folders[&folder].info.version, 5);
        assert_eq!(inv.folders[&folder].state, FetchState::Fetched);

        // Start a refetch the same way a stale HTTP snapshot would.
        let stale_ids = inv.apply_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: inv.owner,
                version: 4,
                folders: Vec::new(),
                items: vec![InvItem {
                    name: "Stale HTTP".into(),
                    ..current.clone()
                }],
            }],
            true,
        );
        assert_eq!(stale_ids, vec![folder]);
        assert_eq!(inv.folders[&folder].state, FetchState::Fetching);

        // Stale complete UDP snapshot while Fetching: rejected.
        let udp_stale = inv.apply_udp_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: inv.owner,
                version: 4,
                folders: Vec::new(),
                items: vec![InvItem {
                    name: "Stale UDP".into(),
                    ..current.clone()
                }],
            }],
            true,
        );
        assert_eq!(udp_stale, vec![folder]);
        assert_eq!(inv.items[&item].name, "Current name");
        assert_eq!(inv.folders[&folder].info.version, 5);
        assert_eq!(inv.folders[&folder].state, FetchState::Fetching);

        // Authoritative HTTP refetch still applies while Fetching.
        let fresh = InvItem {
            name: "HTTP refetch".into(),
            ..current
        };
        assert!(
            inv.apply_snapshots(
                vec![FolderContents {
                    folder_id: folder,
                    owner_id: inv.owner,
                    version: 3,
                    folders: Vec::new(),
                    items: vec![fresh.clone()],
                }],
                true,
            )
            .is_empty()
        );
        assert_eq!(inv.items[&item].name, "HTTP refetch");
        assert_eq!(inv.folders[&folder].info.version, 3);
        assert_eq!(inv.folders[&folder].state, FetchState::Fetched);
        assert_eq!(inv.listing_versions.get(&folder), Some(&3));
    }

    /// A failed refresh retains the confirmed version and listing watermark.
    /// A delayed older complete UDP listing must still be rejected in Failed
    /// (and must not lower the confirmed version or mark the folder Fetched).
    #[test]
    fn inventory_udp_snapshot_rejects_stale_complete_after_failed_refresh() {
        let mut inv = fixture();
        inv.owner = Uuid::from_u128(1);
        let folder = Uuid::from_u128(9865);
        let item = Uuid::from_u128(9866);
        let current = InvItem {
            id: item,
            parent: folder,
            name: "Current name".into(),
            asset_type: 6,
            inv_type: 6,
            owner: inv.owner,
            ..Default::default()
        };
        inv.descendents_updated(
            inv.root,
            5,
            vec![InvFolder {
                id: folder,
                parent: inv.root,
                name: "Bought".into(),
                type_default: -1,
                version: -1,
                ..Default::default()
            }],
            Vec::new(),
        );
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: inv.owner,
                version: 6,
                folders: Vec::new(),
                items: vec![current.clone()],
            }],
            true,
        );
        assert_eq!(inv.folders[&folder].info.version, 6);
        assert_eq!(inv.listing_versions.get(&folder), Some(&6));
        assert_eq!(inv.folders[&folder].state, FetchState::Fetched);

        inv.mark_unread([folder]);
        inv.request(folder);
        assert_eq!(inv.folders[&folder].state, FetchState::Fetching);
        assert_eq!(inv.folders[&folder].info.version, 6);
        inv.failed(&[folder]);
        assert_eq!(inv.folders[&folder].state, FetchState::Failed);
        assert_eq!(inv.folders[&folder].info.version, 6);
        assert_eq!(inv.listing_versions.get(&folder), Some(&6));

        let udp_stale = inv.apply_udp_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: inv.owner,
                version: 5,
                folders: Vec::new(),
                items: vec![InvItem {
                    name: "Stale UDP after fail".into(),
                    ..current.clone()
                }],
            }],
            true,
        );
        assert_eq!(udp_stale, vec![folder]);
        assert_eq!(inv.items[&item].name, "Current name");
        assert_eq!(inv.folders[&folder].info.version, 6);
        assert_eq!(inv.listing_versions.get(&folder), Some(&6));
        assert_eq!(
            inv.folders[&folder].state,
            FetchState::Failed,
            "older UDP must not mark the folder Fetched again"
        );
    }

    /// An authoritative HTTP refetch that lowers the confirmed version must
    /// also reset the listing watermark, so a later mid-range UDP listing is
    /// accepted on both the partial and complete UDP paths.
    #[test]
    fn http_version_reset_clears_listing_watermark_for_later_udp() {
        let mut inv = fixture();
        inv.owner = Uuid::from_u128(1);
        let folder = Uuid::from_u128(9870);
        let item = Uuid::from_u128(9871);
        let current = InvItem {
            id: item,
            parent: folder,
            name: "Current name".into(),
            asset_type: 6,
            inv_type: 6,
            owner: inv.owner,
            ..Default::default()
        };
        inv.descendents_updated(
            inv.root,
            5,
            vec![InvFolder {
                id: folder,
                parent: inv.root,
                name: "Bought".into(),
                type_default: -1,
                version: -1,
                ..Default::default()
            }],
            Vec::new(),
        );
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: inv.owner,
                version: 5,
                folders: Vec::new(),
                items: vec![current.clone()],
            }],
            true,
        );
        assert_eq!(inv.folders[&folder].info.version, 5);
        assert_eq!(inv.listing_versions.get(&folder), Some(&5));

        // Stale HTTP snapshot starts a refetch.
        assert_eq!(
            inv.apply_snapshots(
                vec![FolderContents {
                    folder_id: folder,
                    owner_id: inv.owner,
                    version: 4,
                    folders: Vec::new(),
                    items: vec![InvItem {
                        name: "Stale".into(),
                        ..current.clone()
                    }],
                }],
                true,
            ),
            vec![folder]
        );
        assert_eq!(inv.folders[&folder].state, FetchState::Fetching);

        // Authoritative HTTP reply resets confirmed version 5 -> 3.
        assert!(
            inv.apply_snapshots(
                vec![FolderContents {
                    folder_id: folder,
                    owner_id: inv.owner,
                    version: 3,
                    folders: Vec::new(),
                    items: vec![current.clone()],
                }],
                true,
            )
            .is_empty()
        );
        assert_eq!(inv.folders[&folder].info.version, 3);
        assert_eq!(inv.listing_versions.get(&folder), Some(&3));
        assert_eq!(inv.folders[&folder].state, FetchState::Fetched);

        // Version-4 UDP must apply on both paths after the watermark reset.
        let newer = InvItem {
            id: Uuid::from_u128(9872),
            parent: folder,
            name: "Version four".into(),
            asset_type: 6,
            inv_type: 6,
            owner: inv.owner,
            ..Default::default()
        };
        inv.descendents_updated(folder, 4, Vec::new(), vec![newer.clone()]);
        assert!(inv.items.contains_key(&Uuid::from_u128(9872)));
        assert_eq!(inv.listing_versions.get(&folder), Some(&4));
        assert_eq!(inv.folders[&folder].info.version, 3, "partial does not certify");

        inv.mark_unread([folder]);
        inv.request(folder);
        assert_eq!(inv.folders[&folder].state, FetchState::Fetching);
        // A complete UDP listing at version 4 is also accepted.
        assert!(
            inv.apply_udp_snapshots(
                vec![FolderContents {
                    folder_id: folder,
                    owner_id: inv.owner,
                    version: 4,
                    folders: Vec::new(),
                    items: vec![current, newer],
                }],
                true,
            )
            .is_empty()
        );
        assert_eq!(inv.folders[&folder].info.version, 4);
        assert_eq!(inv.listing_versions.get(&folder), Some(&4));
        assert!(inv.items.contains_key(&Uuid::from_u128(9872)));
    }

    /// A delayed HTTP snapshot must not wipe records from a newer partial UDP
    /// listing that raised the watermark without certifying the cache version.
    #[test]
    fn delayed_http_rejects_against_partial_listing_watermark() {
        let mut inv = fixture();
        inv.owner = Uuid::from_u128(1);
        let owner = inv.owner;
        let folder = Uuid::from_u128(9875);
        let mk = |n: u128, name: &str| InvItem {
            id: Uuid::from_u128(n),
            parent: folder,
            name: name.into(),
            asset_type: 6,
            inv_type: 6,
            owner,
            ..Default::default()
        };
        inv.descendents_updated(
            inv.root,
            5,
            vec![InvFolder {
                id: folder,
                parent: inv.root,
                name: "Bought".into(),
                type_default: -1,
                version: -1,
                ..Default::default()
            }],
            Vec::new(),
        );
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: inv.owner,
                version: 5,
                folders: Vec::new(),
                items: vec![mk(9876, "One")],
            }],
            true,
        );
        assert_eq!(inv.folders[&folder].info.version, 5);
        assert_eq!(inv.folders[&folder].state, FetchState::Fetched);

        inv.descendents_updated(folder, 6, Vec::new(), vec![mk(9877, "Two")]);
        assert!(inv.items.contains_key(&Uuid::from_u128(9877)));
        assert_eq!(inv.folders[&folder].info.version, 5);
        assert_eq!(inv.listing_versions.get(&folder), Some(&6));

        let stale = inv.apply_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: inv.owner,
                version: 5,
                folders: Vec::new(),
                items: vec![mk(9876, "One")],
            }],
            true,
        );
        assert_eq!(stale, vec![folder], "delayed HTTP must not replace the partial listing");
        assert!(inv.items.contains_key(&Uuid::from_u128(9877)), "version-6 record retained");
        assert_eq!(inv.folders[&folder].info.version, 5);
        assert_eq!(inv.listing_versions.get(&folder), Some(&6));
    }

    /// A partial listing that advances the watermark while Fetching must mark
    /// the in-flight read so its older HTTP reply is discarded and reread.
    #[test]
    fn partial_during_fetch_marks_changed_while_read() {
        let mut inv = fixture();
        inv.owner = Uuid::from_u128(1);
        let owner = inv.owner;
        let folder = Uuid::from_u128(9880);
        let mk = |n: u128, name: &str| InvItem {
            id: Uuid::from_u128(n),
            parent: folder,
            name: name.into(),
            asset_type: 6,
            inv_type: 6,
            owner,
            ..Default::default()
        };
        inv.descendents_updated(
            inv.root,
            5,
            vec![InvFolder {
                id: folder,
                parent: inv.root,
                name: "Bought".into(),
                type_default: -1,
                version: -1,
                ..Default::default()
            }],
            Vec::new(),
        );
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: inv.owner,
                version: 5,
                folders: Vec::new(),
                items: vec![mk(9881, "One")],
            }],
            true,
        );
        assert_eq!(inv.folders[&folder].info.version, 5);
        assert_eq!(inv.folders[&folder].state, FetchState::Fetched);

        // Start a refetch, then a newer partial arrives while Fetching.
        inv.mark_unread([folder]);
        inv.request(folder);
        assert_eq!(inv.folders[&folder].state, FetchState::Fetching);
        assert!(!inv.changed_while_read.contains(&folder));

        inv.descendents_updated(folder, 6, Vec::new(), vec![mk(9882, "Link")]);
        assert!(inv.items.contains_key(&Uuid::from_u128(9882)));
        assert_eq!(inv.listing_versions.get(&folder), Some(&6));
        assert!(
            inv.changed_while_read.contains(&folder),
            "partial during Fetching must force a reread"
        );
        assert_eq!(inv.folders[&folder].state, FetchState::Fetching);
        assert_eq!(inv.folders[&folder].info.version, 5, "partial does not certify");

        // The older in-flight HTTP reply must not wipe the newly delivered item.
        let stale = inv.apply_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: inv.owner,
                version: 5,
                folders: Vec::new(),
                items: vec![mk(9881, "One")],
            }],
            true,
        );
        assert_eq!(stale, vec![folder]);
        assert!(inv.items.contains_key(&Uuid::from_u128(9882)));
        assert_eq!(inv.folders[&folder].state, FetchState::Fetching, "reread queued");
        assert!(!inv.changed_while_read.contains(&folder));
    }

    /// A complete UDP packet (InventoryDescendents then InventoryUdpContents)
    /// while Fetching must apply without consuming the pending HTTP read's
    /// changed_while_read flag, so the older HTTP reply is still rejected and
    /// cannot wipe the newer membership.
    #[test]
    fn complete_udp_while_fetching_keeps_http_invalidation() {
        let mut inv = fixture();
        inv.owner = Uuid::from_u128(1);
        let owner = inv.owner;
        let folder = Uuid::from_u128(9885);
        let mk = |n: u128, name: &str| InvItem {
            id: Uuid::from_u128(n),
            parent: folder,
            name: name.into(),
            asset_type: 6,
            inv_type: 6,
            owner,
            ..Default::default()
        };
        inv.descendents_updated(
            inv.root,
            5,
            vec![InvFolder {
                id: folder,
                parent: inv.root,
                name: "Bought".into(),
                type_default: -1,
                version: -1,
                ..Default::default()
            }],
            Vec::new(),
        );
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: inv.owner,
                version: 5,
                folders: Vec::new(),
                items: vec![mk(9886, "One")],
            }],
            true,
        );
        assert_eq!(inv.folders[&folder].info.version, 5);
        assert_eq!(inv.folders[&folder].state, FetchState::Fetched);

        inv.mark_unread([folder]);
        inv.request(folder);
        assert_eq!(inv.folders[&folder].state, FetchState::Fetching);

        // Complete UDP: Descendents (partial records) then InventoryUdpContents.
        inv.descendents_updated(folder, 6, Vec::new(), vec![mk(9887, "Two")]);
        assert!(inv.changed_while_read.contains(&folder));
        assert_eq!(inv.listing_versions.get(&folder), Some(&6));
        assert!(
            inv.apply_udp_snapshots(
                vec![FolderContents {
                    folder_id: folder,
                    owner_id: inv.owner,
                    version: 6,
                    folders: Vec::new(),
                    items: vec![mk(9886, "One"), mk(9887, "Two")],
                }],
                true,
            )
            .is_empty(),
            "complete UDP must apply while Fetching"
        );
        assert_eq!(inv.folders[&folder].info.version, 6);
        assert_eq!(inv.folders[&folder].state, FetchState::Fetched);
        assert!(
            inv.changed_while_read.contains(&folder),
            "UDP must leave HTTP invalidation for the pending reply"
        );
        assert!(inv.items.contains_key(&Uuid::from_u128(9887)));

        let stale = inv.apply_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: inv.owner,
                version: 5,
                folders: Vec::new(),
                items: vec![mk(9886, "One")],
            }],
            true,
        );
        assert_eq!(stale, vec![folder], "older HTTP must not wipe the UDP membership");
        assert!(inv.items.contains_key(&Uuid::from_u128(9887)));
        assert_eq!(inv.listing_versions.get(&folder), Some(&6));
    }

    /// A delayed older InventoryDescendents listing must not apply folder or
    /// item records once a newer version of that folder is already known.
    #[test]
    fn inventory_descendents_rejects_stale_listing_before_applying_records() {
        let mut inv = fixture();
        inv.owner = Uuid::from_u128(1);
        let folder = Uuid::from_u128(9820);
        let item = Uuid::from_u128(9821);
        let current = InvItem {
            id: item,
            parent: folder,
            name: "Current name".into(),
            asset_type: 6,
            inv_type: 6,
            owner: inv.owner,
            ..Default::default()
        };
        inv.descendents_updated(
            inv.root,
            5,
            vec![InvFolder {
                id: folder,
                parent: inv.root,
                name: "Bought".into(),
                type_default: -1,
                version: -1,
                ..Default::default()
            }],
            Vec::new(),
        );
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: folder,
                owner_id: inv.owner,
                version: 5,
                folders: Vec::new(),
                items: vec![current.clone()],
            }],
            true,
        );
        assert_eq!(inv.folders[&folder].info.version, 5);
        assert_eq!(inv.items[&item].name, "Current name");

        let mut stale = current;
        stale.name = "Stale name".into();
        inv.descendents_updated(
            folder,
            4,
            vec![InvFolder {
                id: folder,
                parent: inv.root,
                name: "Stale folder".into(),
                type_default: -1,
                version: -1,
                ..Default::default()
            }],
            vec![stale],
        );
        assert_eq!(inv.folders[&folder].info.name, "Bought");
        assert_eq!(inv.items[&item].name, "Current name");
        assert_eq!(inv.folders[&folder].info.version, 5);
    }

    /// An item packet from InventoryDescendents can arrive before the folder
    /// packet that creates its parent. Keep the intended parent and place the
    /// item there once the folder arrives, without a Lost and Found repair.
    #[test]
    fn inventory_descendents_item_before_folder_keeps_bought_parent() {
        let mut inv = fixture();
        inv.owner = Uuid::from_u128(1);
        let lost = Uuid::from_u128(16);
        inv.folders.insert(
            lost,
            Folder {
                info: InvFolder {
                    id: lost,
                    parent: inv.root,
                    name: "Lost and Found".into(),
                    type_default: 16,
                    version: 1,
                    ..Default::default()
                },
                children: Vec::new(),
                items: Vec::new(),
                state: FetchState::Fetched,
                library: false,
            },
        );
        if let Some(root) = inv.folders.get_mut(&inv.root) {
            root.children.push(lost);
        }
        let bought = Uuid::from_u128(9830);
        let item = Uuid::from_u128(9831);
        let shirt = InvItem {
            id: item,
            parent: bought,
            name: "Shirt".into(),
            asset_type: 6,
            inv_type: 6,
            owner: inv.owner,
            ..Default::default()
        };
        inv.descendents_updated(bought, 1, Vec::new(), vec![shirt]);
        assert_eq!(inv.items[&item].parent, bought);
        assert!(inv.take_parent_repairs().is_none(), "no Lost and Found repair queued");

        inv.descendents_updated(
            inv.root,
            5,
            vec![InvFolder {
                id: bought,
                parent: inv.root,
                name: "Object Contents".into(),
                type_default: -1,
                version: -1,
                ..Default::default()
            }],
            Vec::new(),
        );
        assert_eq!(inv.items[&item].parent, bought);
        assert!(inv.folders[&bought].items.contains(&item));
        assert!(inv.take_parent_repairs().is_none(), "still no Lost and Found repair");
    }

    /// A parent HTTP snapshot that supplies a child folder must adopt deferred
    /// Descendents items for that child before the next deferred-parent retry
    /// drops them without listing them under the folder.
    #[test]
    fn parent_snapshot_adopts_deferred_descendents_for_child_folder() {
        let mut inv = fixture();
        inv.owner = Uuid::from_u128(1);
        let lost = Uuid::from_u128(16);
        inv.folders.insert(
            lost,
            Folder {
                info: InvFolder {
                    id: lost,
                    parent: inv.root,
                    name: "Lost and Found".into(),
                    type_default: 16,
                    version: 1,
                    ..Default::default()
                },
                children: Vec::new(),
                items: Vec::new(),
                state: FetchState::Fetched,
                library: false,
            },
        );
        if let Some(root) = inv.folders.get_mut(&inv.root) {
            root.children.push(lost);
        }
        let bought = Uuid::from_u128(9880);
        let item = Uuid::from_u128(9881);
        let shirt = InvItem {
            id: item,
            parent: bought,
            name: "Shirt".into(),
            asset_type: 6,
            inv_type: 6,
            owner: inv.owner,
            ..Default::default()
        };
        inv.descendents_updated(bought, 1, Vec::new(), vec![shirt]);
        assert_eq!(inv.items[&item].parent, bought);
        assert!(inv.deferred_parents.contains_key(&item));
        assert!(inv.descendents_parent_stub(bought));

        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: inv.root,
                owner_id: inv.owner,
                version: 5,
                folders: vec![InvFolder {
                    id: bought,
                    parent: inv.root,
                    name: "Object Contents".into(),
                    type_default: -1,
                    version: -1,
                    ..Default::default()
                }],
                items: Vec::new(),
            }],
            true,
        );
        assert_eq!(inv.items[&item].parent, bought);
        assert!(
            inv.folders[&bought].items.contains(&item),
            "parent snapshot must adopt deferred Descendents items for the child"
        );
        assert!(
            !inv.deferred_parents.contains_key(&item),
            "deferred entry must be cleared once adopted"
        );
        assert!(inv.take_parent_repairs().is_none(), "no Lost and Found repair");
    }

    /// A delivered folder whose first read fails is asked again through
    /// request_shown / retry_failed, and a later successful listing shows its
    /// items.
    #[test]
    fn inventory_descendents_failed_folder_retry_lists_items() {
        let mut inv = fixture();
        inv.owner = Uuid::from_u128(1);
        let bought = Uuid::from_u128(9840);
        let item = Uuid::from_u128(9841);
        let shirt = InvItem {
            id: item,
            parent: bought,
            name: "Shirt".into(),
            asset_type: 6,
            inv_type: 6,
            owner: inv.owner,
            ..Default::default()
        };
        inv.descendents_updated(
            inv.root,
            5,
            vec![InvFolder {
                id: bought,
                parent: inv.root,
                name: "Object Contents".into(),
                type_default: -1,
                version: -1,
                ..Default::default()
            }],
            Vec::new(),
        );
        assert_eq!(inv.folders[&bought].state, FetchState::Fetching);
        let now = std::time::Instant::now();
        inv.failed_at_time(&[bought], now);
        assert_eq!(inv.folders[&bought].state, FetchState::Failed);
        inv.request_shown(bought, now + SHOWN_RETRY);
        assert_eq!(inv.folders[&bought].state, FetchState::Fetching);
        inv.failed_at_time(&[bought], now);
        inv.retry_failed();
        assert_eq!(inv.folders[&bought].state, FetchState::Fetching);
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: bought,
                owner_id: inv.owner,
                version: 1,
                folders: Vec::new(),
                items: vec![shirt],
            }],
            true,
        );
        assert_eq!(inv.folders[&bought].state, FetchState::Fetched);
        assert_eq!(inv.items[&item].parent, bought);
        assert!(inv.folders[&bought].items.contains(&item));
    }

    /// Only a BulkUpdateInventory reads its folders: a folder AIS just
    /// created, one announced during a copy and a folder moved elsewhere
    /// send no FetchInventoryDescendents2, as in the Legacy Viewer.
    #[test]
    fn created_and_moved_folders_are_not_queued_for_fetch() {
        let mut inv = fixture();
        let folder = |id: u128, parent: Uuid| InvFolder {
            id: Uuid::from_u128(id),
            parent,
            name: format!("Folder {id}"),
            type_default: -1,
            version: 1,
            ..Default::default()
        };
        let root = inv.root;
        inv.created_folders(vec![folder(9811, root)]);
        assert!(inv.queue.is_empty(), "created folder: {:?}", inv.queue);
        assert_eq!(inv.folders[&Uuid::from_u128(9811)].state, FetchState::Fetched);

        // copied without AIS (announce_folder) and never opened
        inv.server_updated(vec![folder(9812, root)], Vec::new());
        assert!(inv.queue.is_empty(), "announced folder: {:?}", inv.queue);

        // moved under another folder
        let mut moved = folder(9812, Uuid::from_u128(9811));
        moved.version = -1;
        inv.server_updated(vec![moved], Vec::new());
        assert!(inv.queue.is_empty(), "moved folder: {:?}", inv.queue);
        assert!(inv.folders[&Uuid::from_u128(9811)].children.contains(&Uuid::from_u128(9812)));
    }

    #[test]
    fn stale_folder_snapshots_do_not_erase_confirmed_copy_contents() {
        let mut inv = fixture();
        let folder = Uuid::from_u128(704);
        let mut copied = inv.items[&Uuid::from_u128(723)].clone();
        copied.id = Uuid::from_u128(9999);
        copied.parent = folder;
        inv.apply(vec![FolderContents {
            folder_id: folder,
            owner_id: Uuid::from_u128(1),
            version: 5,
            folders: Vec::new(),
            items: vec![copied.clone()],
        }]);
        let mut metadata = inv.folders[&folder].info.clone();
        metadata.version = 1;
        inv.apply(vec![FolderContents {
            folder_id: metadata.parent,
            owner_id: Uuid::from_u128(1),
            version: 6,
            folders: vec![metadata],
            items: Vec::new(),
        }]);
        inv.apply(vec![FolderContents {
            folder_id: folder,
            owner_id: Uuid::from_u128(1),
            version: 4,
            folders: Vec::new(),
            items: Vec::new(),
        }]);
        assert_eq!(inv.folders[&folder].info.version, 5);
        assert_eq!(inv.folders[&folder].items, vec![copied.id]);
    }

    #[test]
    fn old_caches_do_not_restore_duplicate_or_foreign_memberships() {
        let mut inv = fixture();
        let item = Uuid::from_u128(723);
        let folder = inv.folders.get_mut(&Uuid::from_u128(704)).expect("outfit");
        folder.info.favorite = true;
        folder.info.thumbnail = Uuid::from_u128(999);
        inv.folders
            .get_mut(&Uuid::from_u128(704))
            .expect("outfit")
            .items
            .extend([item, item]);
        let path = std::env::temp_dir().join(format!("aurora-inventory-{}.bin", Uuid::new_v4()));
        inv.save_cache(&path);
        let mut restored = fixture();
        for folder in restored.folders.values_mut() {
            folder.items.clear();
            folder.state = FetchState::Unknown;
        }
        restored.items.clear();
        let cache = read_cache(&path).expect("synthetic cache");
        assert!(restored.apply_cache(cache) > 0);
        assert!(restored.folders[&Uuid::from_u128(704)].info.favorite);
        assert_eq!(restored.folders[&Uuid::from_u128(704)].info.thumbnail, Uuid::from_u128(999));
        std::fs::remove_file(path).expect("synthetic cache cleanup");
        assert!(!restored.folders[&Uuid::from_u128(704)].items.contains(&item));
        assert_eq!(restored.folders[&restored.root].items.iter().filter(|id| **id == item).count(), 1);
    }

    /// The fixture as a login skeleton gives it: folders known, nothing fetched.
    fn skeleton() -> Inventory {
        let mut inv = fixture();
        for folder in inv.folders.values_mut() {
            folder.items.clear();
            folder.state = FetchState::Unknown;
        }
        inv.items.clear();
        inv
    }

    fn saved(inv: &Inventory) -> CachedInventory {
        let path = std::env::temp_dir().join(format!("aurora-inventory-{}.bin", Uuid::new_v4()));
        inv.save_cache(&path);
        let cache = read_cache(&path).expect("synthetic cache");
        std::fs::remove_file(path).expect("synthetic cache cleanup");
        cache
    }

    /// The cache document as `save_cache` built it before it wrote the
    /// binary LLSD itself: the encoding must read back as this tree.
    fn document_built_as_before(inv: &Inventory) -> Llsd {
        use aurora_llsd::llsd_map;
        let excluded = inv.outgoing.uncached_folders(&inv.items);
        let mut folders = Vec::new();
        let mut items = Vec::new();
        for f in inv
            .folders
            .values()
            .filter(|f| f.state == FetchState::Fetched && !excluded.contains(&f.info.id))
        {
            folders.push(llsd_map! {
                "id" => f.info.id, "parent" => f.info.parent, "name" => f.info.name.clone(),
                "type" => f.info.type_default, "version" => f.info.version,
                "favorite" => f.info.favorite, "thumbnail" => f.info.thumbnail,
            });
            for it in f.items.iter().filter_map(|id| inv.items.get(id)) {
                items.push(llsd_map! {
                    "id" => it.id, "parent" => it.parent, "name" => it.name.clone(), "desc" => it.desc.clone(),
                    "asset_type" => it.asset_type, "inv_type" => it.inv_type, "asset_id" => it.asset_id,
                    "flags" => it.flags as i32, "favorite" => it.favorite, "thumbnail" => it.thumbnail,
                    "base_mask" => it.base_mask as i32, "owner_mask" => it.owner_mask as i32,
                    "last_owner" => it.last_owner, "group_id" => it.group_id, "group_owned" => it.group_owned,
                    "sale_type" => i32::from(it.sale_type), "sale_price" => it.sale_price,
                    "creator" => it.creator, "created_at" => it.created_at as i32, "owner" => it.owner,
                    "group_mask" => it.group_mask as i32, "everyone_mask" => it.everyone_mask as i32,
                    "next_owner_mask" => it.next_owner_mask as i32,
                });
            }
        }
        llsd_map! { "version" => CACHE_VERSION, "folders" => Llsd::Array(folders), "items" => Llsd::Array(items) }
    }

    #[test]
    fn the_cache_encoding_reads_back_as_the_document_of_before() {
        let mut inv = fixture();
        // every encoded field of a folder and an item away from its default,
        // and no two numbers, ids or strings of the item equal, so a field
        // written under another's key fails (its two booleans differ on a
        // second item); a listed item twice (an old cache's duplicate
        // membership), and a name that is not ASCII
        let folder = inv.folders.get_mut(&Uuid::from_u128(704)).expect("outfit");
        folder.info.favorite = true;
        folder.info.thumbnail = Uuid::from_u128(999);
        let listed = *folder.items.first().expect("an item in the outfit");
        let second = folder
            .items
            .iter()
            .copied()
            .find(|id| *id != listed)
            .expect("a second item in the outfit");
        folder.items.push(listed);
        inv.items.get_mut(&second).expect("second item").group_owned = true;
        let item = inv.items.get_mut(&listed).expect("listed item");
        item.name = "Robe \u{e9}t\u{e9} \u{2728}".to_owned();
        item.desc = "a description".to_owned();
        item.asset_type = 24;
        item.inv_type = 18;
        item.asset_id = Uuid::from_u128(1006);
        item.flags = u32::MAX;
        item.favorite = true;
        item.thumbnail = Uuid::from_u128(1001);
        item.last_owner = Uuid::from_u128(1002);
        item.group_id = Uuid::from_u128(1003);
        item.creator = Uuid::from_u128(1004);
        item.owner = Uuid::from_u128(1005);
        item.base_mask = 0x7fff_ffff;
        item.owner_mask = 0x000f_e000;
        item.group_mask = 0x0000_2000;
        item.everyone_mask = 0x8000_0000;
        item.next_owner_mask = 0x0008_a000;
        item.group_owned = true;
        item.sale_type = 3;
        item.sale_price = 250;
        item.created_at = 1_700_000_000;
        let bytes = inv.cache_bytes().expect("fetched folders to save");
        let (read, used) = aurora_llsd::from_binary_local(&bytes).expect("the encoding parses");
        assert_eq!(used, bytes.len());
        assert_eq!(read, document_built_as_before(&inv));
        assert!(skeleton().cache_bytes().is_none(), "nothing fetched, nothing to save");
    }

    #[test]
    fn a_cache_restores_each_folder_in_display_order() {
        let mut inv = fixture();
        inv.sort_all();
        let fetched: Vec<Uuid> = inv
            .folders
            .values()
            .filter(|f| f.state == FetchState::Fetched)
            .map(|f| f.info.id)
            .collect();
        assert!(
            fetched.iter().any(|id| inv.folders[id].items.len() > 1),
            "fixture without a list to order"
        );
        let mut restored = skeleton();
        assert_eq!(restored.apply_cache(saved(&inv)), fetched.len());
        for id in fetched {
            assert_eq!(restored.folders[&id].state, FetchState::Fetched);
            assert_eq!(restored.folders[&id].items, inv.folders[&id].items);
        }
    }

    #[test]
    fn requests_wait_for_the_cache_and_skip_what_it_restored() {
        let cache = saved(&fixture());
        let mut restored = skeleton();
        // changed on the server since the cache was written
        let stale = Uuid::from_u128(704);
        restored.folders.get_mut(&stale).expect("outfit").info.version += 1;
        restored.hold_requests();
        let root = restored.root;
        for id in [root, stale, stale] {
            restored.request(id);
        }
        assert!(restored.queue.is_empty());
        assert_eq!(restored.folders[&stale].state, FetchState::Unknown);
        restored.apply_cache(cache);
        restored.release_requests();
        assert_eq!(restored.queue, vec![(stale, false)]);
        assert_eq!(restored.folders[&root].state, FetchState::Fetched);

        // no usable cache: the requests go out as they were made
        let mut bare = skeleton();
        bare.hold_requests();
        bare.request(root);
        bare.release_requests();
        assert_eq!(bare.queue, vec![(root, false)]);
    }

    #[test]
    fn what_arrived_during_the_read_is_newer_than_the_cache() {
        let inv = fixture();
        let cache = saved(&inv);
        let mut restored = skeleton();
        // an item of the root was moved to an outfit, and a folder fetched
        let (item, outfit, fetched) = (Uuid::from_u128(723), Uuid::from_u128(704), Uuid::from_u128(701));
        let mut moved = inv.items[&item].clone();
        assert_eq!(moved.parent, inv.root);
        moved.parent = outfit;
        moved.name = "moved".into();
        restored.add_items(vec![moved]);
        restored.folders.get_mut(&fetched).expect("current outfit").state = FetchState::Fetched;
        restored.apply_cache(cache);
        assert_eq!(restored.items[&item].name, "moved");
        assert!(!restored.folders[&restored.root].items.contains(&item));
        // the folder that received it is fetched, not restored without it
        assert_eq!(restored.folders[&outfit].state, FetchState::Unknown);
        assert!(restored.folders[&fetched].items.is_empty());
    }

    #[test]
    fn what_the_simulator_removed_during_the_read_is_not_restored() {
        let cache = saved(&fixture());
        let mut restored = skeleton();
        let item = Uuid::from_u128(723);
        restored.server_removed(&[], &[item]);
        restored.apply_cache(cache);
        assert!(!restored.items.contains_key(&item));
        let root = &restored.folders[&restored.root];
        assert_eq!(root.state, FetchState::Fetched);
        assert!(!root.items.contains(&item) && !root.items.is_empty());
    }

    #[test]
    fn an_unreadable_cache_is_no_cache() {
        let path = std::env::temp_dir().join(format!("aurora-inventory-{}.bin", Uuid::new_v4()));
        assert!(read_cache(&path).is_none());
        let old = aurora_llsd::llsd_map! { "version" => 2, "folders" => Llsd::Array(Vec::new()), "items" => Llsd::Array(Vec::new()) };
        std::fs::write(&path, aurora_llsd::to_binary(&old)).expect("old inventory cache");
        assert!(
            read_cache(&path).is_none(),
            "reload legacy favorite metadata instead of restoring it"
        );
        std::fs::write(&path, b"not a cache").expect("synthetic cache");
        assert!(read_cache(&path).is_none());
        std::fs::remove_file(&path).expect("synthetic cache cleanup");
        assert!(read_cache_in_background(path).recv().expect("one answer").is_none());
    }

    fn outfit(id: u128, thumbnail: u128, known: bool) -> InvFolder {
        InvFolder {
            id: Uuid::from_u128(id),
            parent: Uuid::from_u128(48),
            name: "Outfit".into(),
            type_default: 47,
            version: 3,
            thumbnail: Uuid::from_u128(thumbnail),
            thumbnail_known: known,
            ..Default::default()
        }
    }

    /// A legacy listing of My Outfits, as saving or renaming an outfit reads
    /// it, says nothing of thumbnails: its children keep theirs (#2716).
    #[test]
    fn a_record_without_a_thumbnail_keeps_the_one_known() {
        let mut inv = Inventory::default();
        inv.add_folders(vec![outfit(1, 9, true)], false);
        let picture = Uuid::from_u128(9);
        inv.add_folders(vec![outfit(1, 0, false)], false);
        assert_eq!(inv.folders[&Uuid::from_u128(1)].info.thumbnail, picture);
        // and a new one replaces it, known or not
        inv.add_folders(vec![outfit(1, 8, false)], false);
        assert_eq!(inv.folders[&Uuid::from_u128(1)].info.thumbnail, Uuid::from_u128(8));
    }

    /// A complete AIS record, or the removal of the picture, does clear it.
    #[test]
    fn a_complete_record_without_a_thumbnail_clears_it() {
        let mut inv = Inventory::default();
        inv.add_folders(vec![outfit(1, 9, true)], false);
        inv.add_folders(vec![outfit(1, 0, true)], false);
        assert!(inv.folders[&Uuid::from_u128(1)].info.thumbnail.is_nil());
    }
}
