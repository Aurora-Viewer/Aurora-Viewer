// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llaisapi.cpp, llmessage/llassetstorage.cpp,
//   newview/llinventorymodel.cpp, newview/llinventorymodel.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Parent repair following AISUpdate::doUpdate and LLInventoryModel::updateItem
//! (indra/newview/llaisapi.cpp, llinventorymodel.cpp, LGPL 2.1).

use super::{FetchState, Inventory};
use aurora_llsd::llsd_map;
use aurora_net::inventory::{
    InvFolder, InvItem,
    operations::{Mutation, Operation},
};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ItemSource {
    Fetch,
    Simulator,
    /// InventoryDescendents delivery: keep the intended parent when that
    /// folder has not arrived yet, and place the item there once it does.
    Descendents,
    Attachment,
    Orphans,
    Cache,
    Snapshot,
}

// CATEGORIZE_LOST_AND_FOUND_ID (indra/llmessage/llassetstorage.cpp).
pub(super) const LOST_MARKER: uuid::Uuid = uuid::Uuid::from_u128(0x10);

impl Inventory {
    pub(super) fn repair_item_parents(&mut self, items: &mut [InvItem], source: ItemSource) {
        if self.owner.is_nil()
            || !items.iter().any(|it| {
                !it.id.is_nil()
                    && it.owner == self.owner
                    && (it.parent.is_nil()
                        || it.parent == LOST_MARKER
                        || !self.folders.contains_key(&it.parent)
                        // A Descendents stub is not a real parent yet.
                        || self.descendents_parent_stub(it.parent))
            })
        {
            return;
        }
        let mut system = HashMap::new();
        for f in self
            .folders
            .values()
            .filter(|f| !f.library && !f.info.id.is_nil() && f.info.type_default >= 0 && f.info.parent == self.root)
        {
            // findCategoryUUIDForTypeInRoot picks the smallest UUID when a
            // corrupt skeleton contains duplicate system folders.
            system
                .entry(f.info.type_default)
                .and_modify(|id: &mut uuid::Uuid| *id = (*id).min(f.info.id))
                .or_insert(f.info.id);
        }
        for item in items {
            if item.id.is_nil() || item.owner != self.owner {
                continue;
            }
            let marker = item.parent == LOST_MARKER;
            // A Descendents stub counts as unknown so packet reordering can
            // still keep the intended parent until the real folder arrives.
            let unknown = !item.parent.is_nil() && (!self.folders.contains_key(&item.parent) || self.descendents_parent_stub(item.parent));
            if !marker && !item.parent.is_nil() && (!unknown || source == ItemSource::Simulator && self.items.contains_key(&item.id)) {
                continue;
            }
            // A Descendents item whose parent folder is still missing keeps
            // that parent while a stub is fetched. Repairing it into Lost and
            // Found immediately would leave it there after the folder packet
            // arrives. If the stub's fetch fails, recover into Lost and Found.
            if unknown && source == ItemSource::Descendents {
                if !self.folders.contains_key(&item.parent) {
                    self.upsert_folder(
                        InvFolder {
                            id: item.parent,
                            version: -1,
                            type_default: -1,
                            ..Default::default()
                        },
                        false,
                    );
                    self.request(item.parent);
                }
                if !self.folders.get(&item.parent).is_some_and(|f| f.state == FetchState::Failed) {
                    self.deferred_parents.insert(item.id, source);
                    continue;
                }
            }
            self.deferred_parents.remove(&item.id);
            let previous = self
                .items
                .get(&item.id)
                .map(|it| it.parent)
                .filter(|id| !id.is_nil() && self.folders.get(id).is_some_and(|f| !f.library));
            // processUpdateCreateInventoryItem -> updateItem: preserve the
            // known parent or file a new object in FT_OBJECT. The attachment
            // recovery read keeps that context even after a detach/teleport.
            // AIS orphan repair is a separate path; a delayed metadata read
            // cannot undo an already pending normal parent assignment.
            let pending = previous.filter(|parent| self.repaired_parents.get(&item.id) == Some(parent));
            let lost = marker
                || unknown
                || matches!(
                    source,
                    ItemSource::Fetch | ItemSource::Snapshot | ItemSource::Orphans | ItemSource::Cache
                )
                || source == ItemSource::Simulator && self.items.get(&item.id).is_some_and(|it| it.parent.is_nil());
            let parent = pending
                .filter(|_| !marker)
                .or_else(|| if lost { system.get(&16).copied() } else { previous })
                .or_else(|| (!lost).then(|| system.get(&item.asset_type).copied()).flatten());
            let Some(parent) = parent else {
                self.deferred_parents.insert(item.id, source);
                continue;
            };
            item.parent = parent;
            if marker && source != ItemSource::Cache {
                // The simulator has already categorized this return. Legacy
                // translates the sentinel locally, without sending a move.
                self.repaired_parents.insert(item.id, parent);
                self.pending_parent_repairs.remove(&item.id);
                if !matches!(source, ItemSource::Simulator | ItemSource::Snapshot)
                    && previous != Some(parent)
                    && let Some(folder) = self.folders.get_mut(&parent)
                    && folder.state == FetchState::Fetched
                    && folder.info.version >= 0
                {
                    folder.info.version = folder.info.version.saturating_add(1);
                }
                self.request(parent);
                continue;
            }
            if self.repaired_parents.insert(item.id, parent) != Some(parent) {
                self.pending_parent_repairs.insert(item.id);
                if source != ItemSource::Simulator
                    && previous != Some(parent)
                    && let Some(folder) = self.folders.get_mut(&parent)
                    && folder.state == FetchState::Fetched
                    && folder.info.version >= 0
                {
                    folder.info.version = folder.info.version.saturating_add(1);
                }
            }
            self.request(parent);
        }
    }

    /// Keep a burst of orphaned records from flooding the simulator.
    pub fn take_parent_repairs(&mut self) -> Option<Mutation> {
        if self.deferred_lost_folders && self.lost_folder_retry_generation != self.generation {
            self.repair_lost_folders();
            self.lost_folder_retry_generation = self.generation;
        }
        self.recover_unresolved_folder_metadata();
        self.retry_deferred_parents();
        let ids: Vec<_> = self.pending_parent_repairs.iter().take(32).copied().collect();
        let mut operations = Vec::new();
        let mut refresh = HashSet::new();
        for id in ids {
            self.pending_parent_repairs.remove(&id);
            let Some(parent) = self.repaired_parents.get(&id).copied() else {
                continue;
            };
            if !self.items.get(&id).is_some_and(|it| it.owner == self.owner && it.parent == parent) {
                continue;
            }
            operations.push(Operation::Patch {
                id,
                folder: false,
                body: llsd_map! { "parent_id" => parent },
            });
            refresh.insert(parent);
        }
        let folders: Vec<_> = self.pending_folder_repairs.iter().take(32 - operations.len()).copied().collect();
        for id in folders {
            self.pending_folder_repairs.remove(&id);
            let Some(parent) = self.repaired_folder_parents.get(&id).copied() else {
                continue;
            };
            if !self.folders.get(&id).is_some_and(|f| !f.library && f.info.parent == parent) {
                continue;
            }
            operations.push(Operation::Patch {
                id,
                folder: true,
                body: llsd_map! { "parent_id" => parent },
            });
            refresh.insert(parent);
        }
        (!operations.is_empty()).then_some(Mutation {
            operations,
            refresh: refresh.into_iter().collect(),
            ..Default::default()
        })
    }

    fn retry_deferred_parents(&mut self) {
        if self.parent_retry_generation == self.generation || self.deferred_parents.is_empty() {
            return;
        }
        self.parent_retry_generation = self.generation;
        let before = self.generation;
        let mut progressed = false;
        let pending: Vec<_> = self.deferred_parents.iter().take(32).map(|(id, source)| (*id, *source)).collect();
        for (id, source) in pending {
            self.deferred_parents.remove(&id);
            if let Some(mut item) = self.items.get(&id).cloned() {
                let old_parent = item.parent;
                self.repair_item_parents(std::slice::from_mut(&mut item), source);
                progressed |= item.parent != old_parent;
                self.add_items_inner(vec![item], None);
            }
        }
        self.parent_retry_generation = if progressed { before } else { self.generation };
    }

    /// Contents of a Descendents stub can complete without the folder's own
    /// name/parent packet. Wait briefly for that packet (and ask the root to
    /// re-list once), then file the folder under Lost and Found so its items
    /// remain reachable in the inventory tree.
    fn recover_unresolved_folder_metadata(&mut self) {
        if self.unresolved_folder_metadata.is_empty() || self.owner.is_nil() {
            return;
        }
        let lost = self
            .folders
            .values()
            .filter(|f| !f.library && f.info.type_default == 16)
            .map(|f| f.info.id)
            .min();
        let Some(lost) = lost else {
            self.deferred_lost_folders = true;
            return;
        };
        let now = std::time::Instant::now();
        let ids: Vec<_> = self.unresolved_folder_metadata.iter().take(32).copied().collect();
        let mut ask_root = false;
        let mut ask_for = Vec::new();
        for id in ids {
            let Some((state, name_empty, parent)) = self.folders.get(&id).map(|f| (f.state, f.info.name.is_empty(), f.info.parent)) else {
                self.clear_unresolved_folder_metadata(id);
                continue;
            };
            if state != FetchState::Fetched {
                continue;
            }
            let parent_ok = !parent.is_nil() && parent != id && self.folders.contains_key(&parent);
            if !name_empty && parent_ok {
                self.clear_unresolved_folder_metadata(id);
                continue;
            }
            if parent == lost {
                self.clear_unresolved_folder_metadata(id);
                continue;
            }
            // While a root read is in flight, wait for it before comparing the
            // deadline: a slow metadata reply must not trigger a premature
            // server-side Lost and Found move once the wait window expires.
            if self.folders.get(&self.root).is_some_and(|f| f.state == FetchState::Fetching) {
                continue;
            }
            let since = *self.unresolved_folder_since.entry(id).or_insert(now);
            let waited = now.duration_since(since) >= crate::world::inventory::FOLDER_METADATA_WAIT;
            if !waited {
                // Give BulkUpdateInventory / a parent re-list a chance before
                // moving the folder on the server. Record the attempt only
                // once a recovery read is actually queued (below).
                if !self.unresolved_folder_recovery_asked.contains(&id) {
                    ask_root = true;
                    ask_for.push(id);
                }
                continue;
            }
            // Wait expired. Do not treat a skipped root request (retrying or
            // too_big) as a completed recovery opportunity: keep waiting until
            // a read can be queued, then allow Lost and Found after that.
            if !self.unresolved_folder_recovery_asked.contains(&id) {
                ask_root = true;
                ask_for.push(id);
                continue;
            }
            if let Some(folder) = self.folders.get_mut(&id) {
                folder.info.parent = lost;
            }
            if !parent.is_nil()
                && let Some(old_parent) = self.folders.get_mut(&parent)
            {
                old_parent.children.retain(|child| *child != id);
            }
            if let Some(lost_folder) = self.folders.get_mut(&lost)
                && !lost_folder.children.contains(&id)
            {
                lost_folder.children.push(id);
            }
            self.repaired_folder_parents.insert(id, lost);
            self.pending_folder_repairs.insert(id);
            self.clear_unresolved_folder_metadata(id);
            self.generation += 1;
            self.sort_children(lost);
        }
        if ask_root && !self.root.is_nil() {
            // One recovery read of the account root: its listing carries the
            // folder's name and parent when the CreateInventoryFolder packet
            // was reordered behind the contents fetch. Skip when the root
            // cannot be requested, and do not mark it unread in that case.
            let can_request = !self.retrying_folders.contains(&self.root) && !self.too_big.contains(&self.root);
            if can_request {
                self.mark_unread([self.root]);
                self.request(self.root);
                let queued = self.folders.get(&self.root).is_some_and(|f| f.state == FetchState::Fetching)
                    || self.held.as_ref().is_some_and(|held| held.contains(&self.root));
                if queued {
                    for id in ask_for {
                        self.unresolved_folder_recovery_asked.insert(id);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::inventory::Folder;
    use aurora_net::inventory::{FolderContents, InvFolder};
    use uuid::Uuid;

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn fixture(state: FetchState) -> Inventory {
        let mut inv = Inventory {
            root: id(1),
            owner: id(10),
            ..Default::default()
        };
        for (n, kind) in [(1, 8), (2, 16), (3, 6)] {
            inv.folders.insert(
                id(n),
                Folder {
                    info: InvFolder {
                        id: id(n),
                        parent: if n == 1 { Uuid::nil() } else { id(1) },
                        type_default: kind,
                        version: 5,
                        name: format!("Folder {n}"),
                        ..Default::default()
                    },
                    children: Vec::new(),
                    items: Vec::new(),
                    state,
                    library: false,
                },
            );
        }
        inv
    }

    fn object(n: u128, parent: Uuid) -> InvItem {
        InvItem {
            id: id(n),
            owner: id(10),
            parent,
            name: "Script-attached object".to_owned(),
            asset_type: 6,
            inv_type: 6,
            ..Default::default()
        }
    }

    fn snapshot(parent: Uuid, items: Vec<InvItem>) -> FolderContents {
        FolderContents {
            folder_id: parent,
            owner_id: id(10),
            version: 9,
            folders: Vec::new(),
            items,
        }
    }

    #[test]
    fn fetched_parentless_items_are_visible_in_lost_and_found_and_queue_the_original_id() {
        let mut inv = fixture(FetchState::Fetched);
        inv.add_items(vec![object(20, Uuid::nil())]);
        assert_eq!(inv.items[&id(20)].parent, id(2));
        assert_eq!(inv.folders[&id(2)].items, vec![id(20)]);
        let change = inv.take_parent_repairs().expect("parent repair");
        assert!(change.move_only());
        assert!(
            matches!(&change.operations[..], [Operation::Patch { id: item, folder: false, body }] if *item == id(20) && body["parent_id"].as_uuid() == id(2))
        );
        assert!(inv.take_parent_repairs().is_none());
        inv.add_items(vec![object(20, Uuid::nil())]);
        assert!(inv.take_parent_repairs().is_none(), "no repeated moves while readback is pending");
    }

    #[test]
    fn simulator_return_marker_is_translated_without_sending_a_redundant_move() {
        let mut inv = fixture(FetchState::Fetched);
        inv.server_updated(Vec::new(), vec![object(20, LOST_MARKER)]);
        assert_eq!(inv.items[&id(20)].parent, id(2));
        assert_eq!(inv.folders[&id(2)].items, vec![id(20)]);
        assert_eq!(inv.folders[&id(2)].info.version, 6);
        assert!(inv.take_parent_repairs().is_none());
        let mut returned = object(21, LOST_MARKER);
        inv.add_attachment_items(vec![object(21, Uuid::nil())]);
        assert_eq!(inv.items[&id(21)].parent, id(3));
        returned.owner_mask = 0x1234;
        inv.apply(vec![snapshot(id(2), vec![inv.items[&id(20)].clone(), returned])]);
        assert_eq!(inv.items[&id(21)].parent, id(2));
        assert_eq!(inv.items[&id(21)].owner_mask, 0x1234);
        assert_eq!(
            inv.folders[&id(2)].info.version,
            9,
            "the snapshot already accounts for its returned item"
        );
        assert!(inv.take_parent_repairs().is_none());
    }

    #[test]
    fn invalid_new_parents_and_existing_null_parents_follow_legacy_recovery() {
        let mut inv = fixture(FetchState::Fetched);
        inv.server_updated(Vec::new(), vec![object(20, id(999))]);
        assert_eq!(inv.items[&id(20)].parent, id(2));
        assert!(inv.take_parent_repairs().is_some());
        // A cached, already known null-parent record is lost; a genuinely
        // new simulator-created record still goes to its type folder.
        inv.items.insert(id(21), object(21, Uuid::nil()));
        inv.server_updated(Vec::new(), vec![object(21, Uuid::nil()), object(22, Uuid::nil())]);
        assert_eq!(inv.items[&id(21)].parent, id(2));
        assert_eq!(inv.items[&id(22)].parent, id(3));
        assert_eq!(inv.take_parent_repairs().expect("two repairs").operations.len(), 2);
    }

    #[test]
    fn missing_lost_folder_defers_recovery_until_the_real_folder_arrives() {
        let mut inv = fixture(FetchState::Fetched);
        inv.folders.remove(&id(2));
        inv.add_orphan_items((20..55).map(|n| object(n, Uuid::nil())).collect());
        assert!(inv.take_parent_repairs().is_none());
        assert!(inv.items[&id(20)].parent.is_nil());
        inv.server_updated(
            vec![InvFolder {
                id: id(2),
                parent: inv.root,
                type_default: 16,
                ..Default::default()
            }],
            Vec::new(),
        );
        let mut moved = 0;
        for _ in 0..3 {
            moved += inv.take_parent_repairs().map_or(0, |change| change.operations.len());
        }
        assert_eq!(moved, 35);
        assert!(inv.items.values().all(|it| it.parent == id(2)));
    }

    #[test]
    fn attachment_reads_preserve_known_folders_and_use_objects_for_new_originals() {
        let mut inv = fixture(FetchState::Fetched);
        let custom = id(4);
        let mut folder = inv.folders[&id(3)].clone();
        folder.info.id = custom;
        folder.info.type_default = -1;
        inv.folders.insert(custom, folder);
        inv.add_items(vec![object(20, custom)]);
        inv.add_attachment_items(vec![object(20, Uuid::nil()), object(21, Uuid::nil()), object(22, custom)]);
        assert_eq!(inv.items[&id(20)].parent, custom);
        assert_eq!(inv.items[&id(21)].parent, id(3));
        assert_eq!(inv.items[&id(22)].parent, custom);
        assert!(
            inv.folders[&id(2)].items.is_empty(),
            "ordinary attachments never use Lost And Found"
        );
        let change = inv.take_parent_repairs().expect("only parentless originals need repair");
        assert_eq!(change.operations.len(), 2);
        assert!(!inv.repaired_parents.contains_key(&id(22)), "a supplied valid parent needs no move");
    }

    #[test]
    fn attachment_parent_assignment_never_targets_lost_and_found_when_objects_is_unavailable() {
        let mut inv = fixture(FetchState::Fetched);
        inv.folders.remove(&id(3));
        inv.add_attachment_items(vec![object(20, Uuid::nil())]);
        assert!(inv.items[&id(20)].parent.is_nil());
        assert!(
            inv.take_parent_repairs().is_none(),
            "wait for the actual system folder instead of filing at root"
        );
        inv.server_updated(
            vec![InvFolder {
                id: id(3),
                parent: inv.root,
                type_default: 6,
                ..Default::default()
            }],
            Vec::new(),
        );
        assert!(inv.take_parent_repairs().is_some());
        assert_eq!(inv.items[&id(20)].parent, id(3));
        assert!(inv.folders[&id(2)].items.is_empty());
        let mut foreign = object(21, Uuid::nil());
        foreign.owner = id(99);
        inv.add_attachment_items(vec![foreign]);
        assert!(inv.items[&id(21)].parent.is_nil());
    }

    #[test]
    fn server_parentless_updates_keep_the_known_folder_or_use_the_asset_system_folder() {
        let mut inv = fixture(FetchState::Fetched);
        inv.add_items(vec![object(20, id(3))]);
        inv.server_updated(Vec::new(), vec![object(20, Uuid::nil()), object(21, Uuid::nil())]);
        assert_eq!(inv.items[&id(20)].parent, id(3));
        assert_eq!(inv.items[&id(21)].parent, id(3));
        assert!(inv.folders[&id(3)].items.contains(&id(20)) && inv.folders[&id(3)].items.contains(&id(21)));
        assert_eq!(inv.folders[&id(3)].info.version, 6, "account for the server update once");
        let change = inv.take_parent_repairs().expect("repair both records");
        assert_eq!(change.operations.len(), 2);
        assert!(change.move_only());
    }

    #[test]
    fn parent_repair_survives_an_older_folder_listing_and_finishes_on_confirmed_readback() {
        let mut inv = fixture(FetchState::Unknown);
        inv.add_items(vec![object(20, Uuid::nil())]);
        assert_eq!(inv.folders[&id(2)].state, FetchState::Fetching);
        assert!(inv.folders[&id(2)].items.contains(&id(20)));
        inv.take_parent_repairs().expect("move queued");
        inv.apply(vec![snapshot(id(2), Vec::new())]);
        assert!(inv.folders[&id(2)].items.contains(&id(20)));
        assert!(inv.repaired_parents.contains_key(&id(20)));
        inv.apply(vec![snapshot(id(2), vec![object(20, id(2))])]);
        assert_eq!(inv.folders[&id(2)].items, vec![id(20)]);
        assert!(!inv.repaired_parents.contains_key(&id(20)));
    }

    #[test]
    fn an_old_source_folder_cannot_undo_a_pending_parent_repair() {
        let mut inv = fixture(FetchState::Fetched);
        inv.add_items(vec![object(20, id(3))]);
        inv.add_items(vec![object(20, Uuid::nil())]);
        inv.apply(vec![snapshot(id(3), vec![object(20, id(3))])]);
        assert_eq!(inv.items[&id(20)].parent, id(2));
        assert!(!inv.folders[&id(3)].items.contains(&id(20)));
        assert!(inv.take_parent_repairs().is_some());
        // An explicit server move, unlike an older HTTP listing, wins.
        inv.server_updated(Vec::new(), vec![object(20, id(3))]);
        assert_eq!(inv.items[&id(20)].parent, id(3));
        assert!(!inv.repaired_parents.contains_key(&id(20)));
    }

    #[test]
    fn early_readback_does_not_cancel_a_repair_before_it_is_dispatched() {
        let mut inv = fixture(FetchState::Fetched);
        inv.add_items(vec![object(20, Uuid::nil())]);
        inv.apply(vec![snapshot(id(2), vec![object(20, id(2))])]);
        assert!(inv.take_parent_repairs().is_some());
    }

    #[test]
    fn foreign_library_and_unidentified_owners_never_authorize_parent_repair() {
        let mut inv = fixture(FetchState::Fetched);
        let mut foreign = object(20, Uuid::nil());
        foreign.owner = id(99);
        inv.add_items(vec![foreign]);
        assert!(inv.items[&id(20)].parent.is_nil());
        assert!(inv.take_parent_repairs().is_none());
        inv.owner = Uuid::nil();
        inv.add_items(vec![object(21, Uuid::nil())]);
        assert!(inv.items[&id(21)].parent.is_nil());
        assert!(inv.take_parent_repairs().is_none());
        inv.owner = id(10);
        for folder in inv.folders.values_mut() {
            folder.library = true;
        }
        inv.add_items(vec![object(22, Uuid::nil())]);
        assert!(inv.items[&id(22)].parent.is_nil());
        assert!(
            inv.take_parent_repairs().is_none(),
            "never file an owned record into library folders"
        );
    }

    #[test]
    fn consumed_parentless_records_never_send_a_late_parent_move() {
        let mut inv = fixture(FetchState::Fetched);
        inv.add_items(vec![object(20, Uuid::nil())]);
        inv.consume_item(id(20));
        assert!(!inv.items.contains_key(&id(20)));
        assert!(!inv.repaired_parents.contains_key(&id(20)));
        assert!(inv.take_parent_repairs().is_none());
    }

    #[test]
    fn recovered_parents_keep_sorted_rows_through_snapshot_replay_and_rename() {
        for state in [FetchState::Unknown, FetchState::Fetched] {
            let mut inv = fixture(state);
            let recovered: Vec<_> = [(20, "Zulu"), (21, "alpha"), (22, "Middle")]
                .into_iter()
                .map(|(n, name)| InvItem {
                    name: name.to_owned(),
                    ..object(n, Uuid::nil())
                })
                .collect();
            inv.add_items(recovered);
            assert_eq!(inv.folders[&id(2)].items, [id(21), id(22), id(20)], "recovered rows: {state:?}");
            assert_eq!(inv.take_parent_repairs().expect("parent moves").operations.len(), 3);
            inv.apply(vec![snapshot(id(2), Vec::new())]);
            assert_eq!(inv.folders[&id(2)].items, [id(21), id(22), id(20)], "delayed empty snapshot");
            let mut renamed = inv.items[&id(20)].clone();
            renamed.name = "Beta".to_owned();
            inv.server_updated(Vec::new(), vec![renamed.clone()]);
            inv.server_updated(Vec::new(), vec![renamed]);
            assert_eq!(inv.folders[&id(2)].items, [id(21), id(20), id(22)], "rename without duplicate rows");
        }
    }

    #[test]
    fn orphan_repair_dispatch_is_bounded_and_deleted_records_are_not_sent() {
        let mut inv = fixture(FetchState::Fetched);
        inv.add_items((20..53).map(|n| object(n, Uuid::nil())).collect());
        let first = inv.take_parent_repairs().expect("first batch");
        assert_eq!(first.operations.len(), 32);
        let second = inv.take_parent_repairs().expect("last record");
        assert_eq!(second.operations.len(), 1);
        assert!(inv.take_parent_repairs().is_none());
        inv.add_items(vec![object(100, Uuid::nil())]);
        inv.remove(&[id(100)]);
        assert!(inv.take_parent_repairs().is_none());
    }

    #[test]
    fn descendents_out_of_order_keeps_intended_parent_then_adopts() {
        let mut inv = fixture(FetchState::Fetched);
        let bought = id(40);
        let item = object(20, bought);
        inv.descendents_updated(bought, 1, Vec::new(), vec![item]);
        assert_eq!(inv.items[&id(20)].parent, bought);
        assert!(inv.descendents_parent_stub(bought));
        assert_eq!(inv.folders[&bought].info.type_default, -1);
        assert!(inv.take_parent_repairs().is_none(), "still waiting for the folder");

        inv.descendents_updated(
            inv.root,
            6,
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
        assert_eq!(inv.items[&id(20)].parent, bought);
        assert!(inv.folders[&bought].items.contains(&id(20)));
        assert!(!inv.descendents_parent_stub(bought));
        assert!(inv.take_parent_repairs().is_none(), "no Lost and Found repair");
    }

    #[test]
    fn descendents_missing_parent_recovers_to_lost_and_found_when_fetch_fails() {
        let mut inv = fixture(FetchState::Fetched);
        let missing = id(40);
        inv.descendents_updated(missing, 1, Vec::new(), vec![object(20, missing)]);
        assert_eq!(inv.items[&id(20)].parent, missing);
        assert!(inv.descendents_parent_stub(missing));
        assert_eq!(inv.folders[&missing].state, FetchState::Fetching);
        assert!(inv.take_parent_repairs().is_none());

        inv.failed(&[missing]);
        assert_eq!(inv.folders[&missing].state, FetchState::Failed);
        let change = inv.take_parent_repairs().expect("recover into Lost and Found");
        assert_eq!(inv.items[&id(20)].parent, id(2));
        assert!(
            matches!(&change.operations[..], [Operation::Patch { id: item, folder: false, body }] if *item == id(20) && body["parent_id"].as_uuid() == id(2))
        );
        assert!(inv.folders[&id(2)].items.contains(&id(20)));
    }

    /// A stub folder whose contents fetch succeeds without its parent folder
    /// packet must keep unresolved metadata tracked so bounded recovery still
    /// files it under Lost and Found; purchased items must not stay outside
    /// the inventory tree.
    #[test]
    fn descendents_contents_without_folder_packet_recovers_metadata() {
        let mut inv = fixture(FetchState::Fetched);
        inv.hierarchy_repaired = true;
        let bought = id(40);
        let item = object(20, bought);
        inv.descendents_updated(bought, 1, Vec::new(), vec![item.clone()]);
        assert!(inv.descendents_parent_stub(bought));
        assert_eq!(inv.folders[&bought].state, FetchState::Fetching);
        assert!(inv.folders[&bought].info.parent.is_nil());

        // Contents succeed (FetchInventoryDescendents2) without name/parent.
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: bought,
                owner_id: inv.owner,
                version: 1,
                folders: Vec::new(),
                items: vec![item],
            }],
            true,
        );
        assert_eq!(inv.folders[&bought].state, FetchState::Fetched);
        assert_eq!(inv.folders[&bought].info.version, 1);
        assert!(inv.folders[&bought].info.parent.is_nil());
        assert!(inv.folders[&bought].info.name.is_empty());
        assert!(
            !inv.descendents_parent_stub(bought),
            "nonnegative version leaves the stub predicate"
        );
        assert!(
            inv.unresolved_folder_metadata.contains(&bought),
            "contents success without folder packet keeps metadata unresolved"
        );
        assert_eq!(inv.items[&id(20)].parent, bought);
        assert!(inv.folders[&bought].items.contains(&id(20)));

        assert!(
            inv.take_parent_repairs().is_none(),
            "wait for the folder packet before Lost and Found"
        );
        assert!(inv.unresolved_folder_metadata.contains(&bought));
        assert_eq!(
            inv.folders[&inv.root].state,
            FetchState::Fetching,
            "root re-list for metadata recovery"
        );
        assert!(inv.unresolved_folder_recovery_asked.contains(&bought));

        inv.unresolved_folder_since.insert(
            bought,
            std::time::Instant::now() - crate::world::inventory::FOLDER_METADATA_WAIT - std::time::Duration::from_secs(1),
        );
        assert!(
            inv.take_parent_repairs().is_none(),
            "expired wait still defers while the recovery root read is Fetching"
        );
        assert_eq!(inv.folders[&bought].info.parent, Uuid::nil());

        // Recovery root listing completes without naming or parenting the folder.
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: inv.root,
                owner_id: inv.owner,
                version: 6,
                folders: vec![
                    InvFolder {
                        id: id(2),
                        parent: inv.root,
                        name: "Lost And Found".into(),
                        type_default: 16,
                        version: 5,
                        ..Default::default()
                    },
                    InvFolder {
                        id: id(3),
                        parent: inv.root,
                        name: "Trash".into(),
                        type_default: 6,
                        version: 5,
                        ..Default::default()
                    },
                ],
                items: Vec::new(),
            }],
            true,
        );
        assert_eq!(inv.folders[&inv.root].state, FetchState::Fetched);
        assert!(inv.unresolved_folder_metadata.contains(&bought));

        let change = inv.take_parent_repairs().expect("folder recovery under Lost and Found");
        assert_eq!(inv.folders[&bought].info.parent, id(2));
        assert!(inv.folders[&id(2)].children.contains(&bought));
        assert_eq!(inv.items[&id(20)].parent, bought);
        assert!(inv.folders[&bought].items.contains(&id(20)));
        assert!(!inv.unresolved_folder_metadata.contains(&bought));
        assert!(
            matches!(&change.operations[..], [Operation::Patch { id: folder, folder: true, body }] if *folder == bought && body["parent_id"].as_uuid() == id(2))
        );
    }

    /// While a root listing is already Fetching, metadata recovery must not
    /// reset it and queue a duplicate read, and must leave recovery_asked
    /// clear so a later poll can still queue once that in-flight read finishes
    /// without resolving the folder.
    #[test]
    fn unresolved_folder_recovery_defers_while_root_is_fetching() {
        let mut inv = fixture(FetchState::Fetched);
        inv.hierarchy_repaired = true;
        let bought = id(40);
        let item = object(20, bought);
        inv.descendents_updated(bought, 1, Vec::new(), vec![item.clone()]);
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: bought,
                owner_id: inv.owner,
                version: 1,
                folders: Vec::new(),
                items: vec![item],
            }],
            true,
        );
        assert!(inv.unresolved_folder_metadata.contains(&bought));

        // An unrelated root read is already in flight.
        inv.mark_unread([inv.root]);
        inv.request(inv.root);
        assert_eq!(inv.folders[&inv.root].state, FetchState::Fetching);
        inv.queue.clear();

        assert!(inv.take_parent_repairs().is_none(), "still within the wait window");
        assert!(inv.queue.is_empty(), "must not queue a duplicate root listing: {:?}", inv.queue);
        assert!(
            !inv.unresolved_folder_recovery_asked.contains(&bought),
            "recovery_asked only when a recovery read is queued"
        );
        assert_eq!(inv.folders[&inv.root].state, FetchState::Fetching);

        // Root completes without naming or parenting the unresolved folder.
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: inv.root,
                owner_id: inv.owner,
                version: 6,
                folders: vec![
                    InvFolder {
                        id: id(2),
                        parent: inv.root,
                        name: "Lost And Found".into(),
                        type_default: 16,
                        version: 5,
                        ..Default::default()
                    },
                    InvFolder {
                        id: id(3),
                        parent: inv.root,
                        name: "Trash".into(),
                        type_default: 6,
                        version: 5,
                        ..Default::default()
                    },
                ],
                items: Vec::new(),
            }],
            true,
        );
        assert_eq!(inv.folders[&inv.root].state, FetchState::Fetched);
        assert!(inv.unresolved_folder_metadata.contains(&bought));
        inv.queue.clear();

        assert!(inv.take_parent_repairs().is_none(), "still within the wait window");
        assert!(
            inv.unresolved_folder_recovery_asked.contains(&bought),
            "eligible again once the in-flight root read finished"
        );
        assert_eq!(inv.folders[&inv.root].state, FetchState::Fetching, "recovery read queued");
        assert!(
            inv.queue.iter().any(|(id, _)| *id == inv.root),
            "recovery queues the root listing: {:?}",
            inv.queue
        );
    }

    /// Folder metadata that arrives within the wait window must restore the
    /// intended parent without a server-side Lost and Found move.
    #[test]
    fn unresolved_folder_metadata_arriving_within_wait_avoids_lost_and_found() {
        let mut inv = fixture(FetchState::Fetched);
        inv.hierarchy_repaired = true;
        let bought = id(40);
        let item = object(20, bought);
        inv.descendents_updated(bought, 1, Vec::new(), vec![item.clone()]);
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: bought,
                owner_id: inv.owner,
                version: 1,
                folders: Vec::new(),
                items: vec![item],
            }],
            true,
        );
        assert!(inv.unresolved_folder_metadata.contains(&bought));
        assert!(inv.take_parent_repairs().is_none(), "still within the wait window");

        inv.descendents_updated(
            inv.root,
            6,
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
        assert_eq!(inv.folders[&bought].info.parent, inv.root);
        assert_eq!(inv.folders[&bought].info.name, "Object Contents");
        assert!(!inv.unresolved_folder_metadata.contains(&bought));
        assert!(inv.take_parent_repairs().is_none(), "no Lost and Found move after metadata arrives");
        assert!(!inv.folders[&id(2)].children.contains(&bought));
    }

    /// Late folder metadata after a dispatched Lost and Found repair must
    /// reconcile the server parent back to the intended folder.
    #[test]
    fn late_folder_metadata_after_repair_reconciles_server_parent() {
        let mut inv = fixture(FetchState::Fetched);
        inv.hierarchy_repaired = true;
        let bought = id(40);
        let item = object(20, bought);
        inv.descendents_updated(bought, 1, Vec::new(), vec![item.clone()]);
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: bought,
                owner_id: inv.owner,
                version: 1,
                folders: Vec::new(),
                items: vec![item],
            }],
            true,
        );
        // First poll queues the recovery root read.
        assert!(inv.take_parent_repairs().is_none());
        assert_eq!(inv.folders[&inv.root].state, FetchState::Fetching);
        inv.unresolved_folder_since.insert(
            bought,
            std::time::Instant::now() - crate::world::inventory::FOLDER_METADATA_WAIT - std::time::Duration::from_secs(1),
        );
        // Root listing completes without resolving the folder, then Lost and Found.
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: inv.root,
                owner_id: inv.owner,
                version: 6,
                folders: vec![
                    InvFolder {
                        id: id(2),
                        parent: inv.root,
                        name: "Lost And Found".into(),
                        type_default: 16,
                        version: 5,
                        ..Default::default()
                    },
                    InvFolder {
                        id: id(3),
                        parent: inv.root,
                        name: "Trash".into(),
                        type_default: 6,
                        version: 5,
                        ..Default::default()
                    },
                ],
                items: Vec::new(),
            }],
            true,
        );
        let lost_move = inv.take_parent_repairs().expect("Lost and Found after the wait");
        assert!(
            matches!(&lost_move.operations[..], [Operation::Patch { id: folder, folder: true, body }] if *folder == bought && body["parent_id"].as_uuid() == id(2))
        );
        assert_eq!(inv.folders[&bought].info.parent, id(2));
        assert!(inv.repaired_folder_parents.get(&bought) == Some(&id(2)));
        assert!(!inv.pending_folder_repairs.contains(&bought));

        inv.server_updated(
            vec![InvFolder {
                id: bought,
                parent: inv.root,
                name: "Object Contents".into(),
                type_default: -1,
                version: 1,
                ..Default::default()
            }],
            Vec::new(),
        );
        assert_eq!(inv.folders[&bought].info.parent, inv.root);
        assert_eq!(inv.repaired_folder_parents.get(&bought), Some(&inv.root));
        assert!(inv.pending_folder_repairs.contains(&bought));
        let reconcile = inv.take_parent_repairs().expect("reconcile server parent");
        assert!(
            matches!(&reconcile.operations[..], [Operation::Patch { id: folder, folder: true, body }] if *folder == bought && body["parent_id"].as_uuid() == inv.root)
        );
    }

    /// An expired wait window must not move a folder to Lost and Found while
    /// the root recovery read is still Fetching.
    #[test]
    fn unresolved_folder_recovery_waits_out_inflight_root_after_deadline() {
        let mut inv = fixture(FetchState::Fetched);
        inv.hierarchy_repaired = true;
        let bought = id(40);
        let item = object(20, bought);
        inv.descendents_updated(bought, 1, Vec::new(), vec![item.clone()]);
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: bought,
                owner_id: inv.owner,
                version: 1,
                folders: Vec::new(),
                items: vec![item],
            }],
            true,
        );
        assert!(inv.take_parent_repairs().is_none());
        assert_eq!(inv.folders[&inv.root].state, FetchState::Fetching);
        inv.queue.clear();

        inv.unresolved_folder_since.insert(
            bought,
            std::time::Instant::now() - crate::world::inventory::FOLDER_METADATA_WAIT - std::time::Duration::from_secs(1),
        );
        assert!(
            inv.take_parent_repairs().is_none(),
            "must not patch Lost and Found while the root read is still in flight"
        );
        assert_eq!(inv.folders[&bought].info.parent, Uuid::nil());
        assert!(inv.unresolved_folder_metadata.contains(&bought));
        assert!(inv.queue.is_empty(), "must not queue another root listing: {:?}", inv.queue);
    }

    /// A root that cannot be requested (retrying or too_big) must not count as
    /// a recovery attempt, must not be marked unread, and must not trigger a
    /// premature Lost and Found move after the wait window expires.
    #[test]
    fn unresolved_folder_recovery_skips_blocked_root_without_lost_and_found() {
        for blocked in ["retrying", "too_big"] {
            let mut inv = fixture(FetchState::Fetched);
            inv.hierarchy_repaired = true;
            let bought = id(40);
            let item = object(20, bought);
            inv.descendents_updated(bought, 1, Vec::new(), vec![item.clone()]);
            inv.apply_snapshots(
                vec![FolderContents {
                    folder_id: bought,
                    owner_id: inv.owner,
                    version: 1,
                    folders: Vec::new(),
                    items: vec![item],
                }],
                true,
            );
            match blocked {
                "retrying" => {
                    inv.retrying_folders.insert(inv.root);
                }
                "too_big" => {
                    inv.too_big.insert(inv.root);
                }
                _ => unreachable!(),
            }
            let root_state = inv.folders[&inv.root].state;
            // The Descendents stub may already have queued the bought folder
            // itself; only the root recovery request must stay skipped.
            assert!(inv.take_parent_repairs().is_none(), "{blocked}: still within the wait");
            assert!(
                !inv.unresolved_folder_recovery_asked.contains(&bought),
                "{blocked}: skipped request is not a recovery attempt"
            );
            assert_eq!(
                inv.folders[&inv.root].state, root_state,
                "{blocked}: must not mark a blocked root unread"
            );
            assert!(
                !inv.queue.iter().any(|(id, _)| *id == inv.root),
                "{blocked}: no root queued: {:?}",
                inv.queue
            );

            inv.unresolved_folder_since.insert(
                bought,
                std::time::Instant::now() - crate::world::inventory::FOLDER_METADATA_WAIT - std::time::Duration::from_secs(1),
            );
            assert!(
                inv.take_parent_repairs().is_none(),
                "{blocked}: expired wait must not move to Lost and Found without a recovery read"
            );
            assert_eq!(inv.folders[&bought].info.parent, Uuid::nil(), "{blocked}");
            assert!(inv.unresolved_folder_metadata.contains(&bought), "{blocked}");
            assert!(inv.folders[&id(2)].children.is_empty(), "{blocked}");
        }
    }

    /// A delayed root listing that still shows a child under root must not
    /// undo a Lost and Found repair that already queued its server patch.
    #[test]
    fn delayed_root_listing_keeps_pending_lost_and_found_folder_repair() {
        let mut inv = fixture(FetchState::Fetched);
        inv.hierarchy_repaired = true;
        let bought = id(40);
        let item = object(20, bought);
        inv.descendents_updated(bought, 1, Vec::new(), vec![item.clone()]);
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: bought,
                owner_id: inv.owner,
                version: 1,
                folders: Vec::new(),
                items: vec![item],
            }],
            true,
        );
        assert!(inv.take_parent_repairs().is_none());
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: inv.root,
                owner_id: inv.owner,
                version: 6,
                folders: vec![
                    InvFolder {
                        id: id(2),
                        parent: inv.root,
                        name: "Lost And Found".into(),
                        type_default: 16,
                        version: 5,
                        ..Default::default()
                    },
                    InvFolder {
                        id: id(3),
                        parent: inv.root,
                        name: "Trash".into(),
                        type_default: 6,
                        version: 5,
                        ..Default::default()
                    },
                ],
                items: Vec::new(),
            }],
            true,
        );
        inv.unresolved_folder_since.insert(
            bought,
            std::time::Instant::now() - crate::world::inventory::FOLDER_METADATA_WAIT - std::time::Duration::from_secs(1),
        );
        // Leave the patch pending: move locally without dispatching take_parent_repairs.
        inv.folders.get_mut(&bought).expect("bought").info.parent = id(2);
        inv.folders.get_mut(&id(2)).expect("lost").children.push(bought);
        inv.repaired_folder_parents.insert(bought, id(2));
        inv.pending_folder_repairs.insert(bought);
        inv.clear_unresolved_folder_metadata(bought);

        // Delayed root listing still names the folder under root.
        inv.apply_snapshots(
            vec![FolderContents {
                folder_id: inv.root,
                owner_id: inv.owner,
                version: 7,
                folders: vec![
                    InvFolder {
                        id: id(2),
                        parent: inv.root,
                        name: "Lost And Found".into(),
                        type_default: 16,
                        version: 5,
                        ..Default::default()
                    },
                    InvFolder {
                        id: id(3),
                        parent: inv.root,
                        name: "Trash".into(),
                        type_default: 6,
                        version: 5,
                        ..Default::default()
                    },
                    InvFolder {
                        id: bought,
                        parent: inv.root,
                        name: "Object Contents".into(),
                        type_default: -1,
                        version: 1,
                        ..Default::default()
                    },
                ],
                items: Vec::new(),
            }],
            true,
        );
        assert_eq!(
            inv.folders[&bought].info.parent,
            id(2),
            "pending Lost and Found repair must keep the local parent"
        );
        assert_eq!(inv.folders[&bought].info.name, "Object Contents");
        assert!(inv.pending_folder_repairs.contains(&bought));
        assert_eq!(inv.repaired_folder_parents.get(&bought), Some(&id(2)));
        assert!(
            !inv.folders[&inv.root].children.contains(&bought),
            "root children must not regain the repaired folder"
        );
        assert!(inv.folders[&id(2)].children.contains(&bought));
        let change = inv.take_parent_repairs().expect("dispatch the pending Lost and Found patch");
        assert!(
            matches!(&change.operations[..], [Operation::Patch { id: folder, folder: true, body }] if *folder == bought && body["parent_id"].as_uuid() == id(2))
        );
    }
}
