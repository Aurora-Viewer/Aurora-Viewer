// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llinventorymodel.cpp, newview/llinventorymodel.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Startup repair of the authoritative skeleton and cached inventory, following
//! LLInventoryModel::buildParentChildMap (llinventorymodel.cpp, LGPL 2.1).
use super::{Inventory, parents::ItemSource};
use std::collections::HashSet;

impl Inventory {
    pub fn repair_lost_hierarchy(&mut self) {
        if self.hierarchy_repaired || self.owner.is_nil() || self.root.is_nil() {
            return;
        }
        self.hierarchy_repaired = true;
        // sorted once, below: the item lists sorted here would be rebuilt
        // right after, and a stable sort of the rebuilt lists gives the same
        // order with or without this pass
        self.rebuild_lost_folders();
        let mut items: Vec<_> = self
            .items
            .values()
            .filter(|it| it.owner == self.owner && (it.parent.is_nil() || !self.folders.contains_key(&it.parent)))
            .cloned()
            .collect();
        self.repair_item_parents(&mut items, ItemSource::Cache);
        self.add_items_inner(items, None);
        for folder in self.folders.values_mut().filter(|f| !f.library) {
            folder.items.clear();
        }
        for item in self.items.values() {
            if let Some(folder) = self.folders.get_mut(&item.parent).filter(|f| !f.library) {
                folder.items.push(item.id);
            }
        }
        self.sort_all();
    }

    pub fn repair_lost_folders(&mut self) {
        if self.rebuild_lost_folders() {
            self.sort_all();
        }
    }

    /// The work of [`Self::repair_lost_folders`] without its final sort;
    /// false when there was nothing to rebuild (no owner or root yet).
    fn rebuild_lost_folders(&mut self) -> bool {
        if self.owner.is_nil() || self.root.is_nil() {
            return false;
        }
        let lost = self
            .folders
            .values()
            .filter(|f| !f.library && f.info.type_default == 16)
            .map(|f| f.info.id)
            .min();
        self.deferred_lost_folders = lost.is_none()
            && self.folders.values().any(|f| {
                !f.library
                    && f.info.id != self.root
                    && f.info.type_default < 0
                    && (f.info.parent.is_nil() || !self.folders.contains_key(&f.info.parent))
            });
        let repairs: Vec<_> = self
            .folders
            .values()
            .filter(|f| !f.library && f.info.id != self.root && (f.info.parent.is_nil() || !self.folders.contains_key(&f.info.parent)))
            .filter_map(|f| {
                let parent = if f.info.type_default >= 0 { Some(self.root) } else { lost }?;
                (parent != f.info.id).then_some((f.info.id, parent))
            })
            .collect();
        let changed = !repairs.is_empty();
        for (id, parent) in repairs {
            if let Some(folder) = self.folders.get_mut(&id) {
                folder.info.parent = parent;
            }
            if let Some(folder) = self.folders.get_mut(&parent) {
                folder.children.push(id);
            }
            self.repaired_folder_parents.insert(id, parent);
            self.pending_folder_repairs.insert(id);
            self.clear_unresolved_folder_metadata(id);
        }
        // buildParentChildMap reconstructs the complete tree, including a
        // valid child whose newly received parent was inserted later.
        let children: Vec<_> = self
            .folders
            .values()
            .filter(|f| !f.library)
            .map(|f| (f.info.id, f.info.parent))
            .collect();
        // a child found again changes the tree, its own parent unchanged: what
        // is kept of the tree by `generation` (the RLVa locks) is renewed
        let mut before = HashSet::new();
        for folder in self.folders.values_mut().filter(|f| !f.library) {
            let parent = folder.info.id;
            before.extend(folder.children.drain(..).map(|child| (child, parent)));
        }
        let mut found = false;
        for (id, parent) in children {
            if let Some(folder) = self.folders.get_mut(&parent).filter(|f| !f.library) {
                folder.children.push(id);
                found |= !before.remove(&(id, parent));
            }
        }
        if changed || found || !before.is_empty() {
            self.generation += 1;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::inventory::{FetchState, Folder};
    use aurora_net::inventory::{FolderContents, InvFolder, InvItem};
    use uuid::Uuid;
    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }
    fn folder(n: u128, parent: u128, kind: i32, library: bool) -> Folder {
        Folder {
            info: InvFolder {
                id: id(n),
                parent: id(parent),
                type_default: kind,
                version: 5,
                ..Default::default()
            },
            children: Vec::new(),
            items: Vec::new(),
            state: FetchState::Fetched,
            library,
        }
    }

    #[test]
    fn startup_recovers_items_and_folders_but_keeps_system_roots_and_library_intact() {
        let mut inv = Inventory {
            owner: id(99),
            root: id(1),
            lib_root: id(90),
            ..Default::default()
        };
        for f in [
            folder(1, 0, 8, false),
            folder(2, 999, 16, false),
            folder(3, 0, 6, false),
            folder(4, 999, -1, false),
            folder(5, 4, -1, false),
            folder(90, 0, 8, true),
            folder(91, 999, -1, true),
        ] {
            inv.folders.insert(f.info.id, f);
        }
        for (n, parent, owner) in [(20, 999, 99), (21, 0, 99), (22, 4, 99), (23, 999, 100)] {
            inv.items.insert(
                id(n),
                InvItem {
                    id: id(n),
                    parent: id(parent),
                    owner: id(owner),
                    asset_type: 6,
                    ..Default::default()
                },
            );
        }
        inv.repair_lost_hierarchy();
        assert_eq!(inv.folders[&id(2)].info.parent, inv.root);
        assert_eq!(inv.folders[&id(3)].info.parent, inv.root);
        assert_eq!(inv.folders[&id(4)].info.parent, id(2));
        assert_eq!(inv.folders[&id(5)].info.parent, id(4));
        assert!(inv.folders[&id(4)].children.contains(&id(5)));
        assert!(inv.folders[&id(90)].info.parent.is_nil());
        assert_eq!(inv.folders[&id(91)].info.parent, id(999));
        assert_eq!(inv.items[&id(20)].parent, id(2));
        assert_eq!(inv.items[&id(21)].parent, id(2));
        assert_eq!(inv.items[&id(22)].parent, id(4));
        assert!(inv.folders[&id(4)].items.contains(&id(22)));
        assert_eq!(inv.items[&id(23)].parent, id(999));
        let moves = inv.take_parent_repairs().expect("repairs");
        assert_eq!(moves.operations.len(), 5);
        inv.repair_lost_hierarchy();
        assert!(inv.take_parent_repairs().is_none(), "once per authoritative skeleton/cache load");
        // Older root listings cannot remove a repaired system folder or
        // restore the old parent of a recovered user folder.
        inv.apply(vec![FolderContents {
            folder_id: id(1),
            owner_id: id(99),
            version: 99,
            folders: Vec::new(),
            items: Vec::new(),
        }]);
        assert!(inv.folders[&id(1)].children.contains(&id(2)));
        assert!(inv.folders[&id(1)].children.contains(&id(3)));
    }

    /// A folder that came before its parent is under it once repaired, and
    /// what is kept of the tree is renewed; a second repair changes nothing.
    #[test]
    fn a_child_found_under_a_later_parent_changes_the_generation() {
        let mut inv = Inventory {
            owner: id(99),
            root: id(1),
            ..Default::default()
        };
        for f in [folder(1, 0, 8, false), folder(5, 4, -1, false), folder(4, 1, -1, false)] {
            inv.folders.insert(f.info.id, f);
        }
        inv.folders.get_mut(&id(1)).expect("root").children.push(id(4));
        let before = inv.generation;
        inv.repair_lost_folders();
        assert_eq!(inv.folders[&id(4)].children, [id(5)]);
        assert_eq!(inv.generation, before + 1);
        inv.repair_lost_folders();
        assert_eq!(inv.generation, before + 1);
    }

    /// The repair sorts every list once: the result is the one of the two
    /// sorts it used to do, ties between equal names included (both keep
    /// the order of the rebuilt lists).
    #[test]
    fn repairing_the_hierarchy_sorts_once_with_the_same_order() {
        let mut inv = Inventory {
            owner: id(99),
            root: id(1),
            ..Default::default()
        };
        inv.folders.insert(id(1), folder(1, 0, 8, false));
        for n in 2..40u128 {
            let parent = if n % 7 == 0 { 999 } else { 1 + n % 5 };
            let mut f = folder(n, parent, -1, false);
            // repeated names, so that ties have to keep their order
            f.info.name = format!("Folder {}", n % 4);
            inv.folders.insert(f.info.id, f);
        }
        for n in 100..400u128 {
            let parent = if n % 11 == 0 { 999 } else { 1 + n % 39 };
            inv.items.insert(
                id(n),
                InvItem {
                    id: id(n),
                    parent: id(parent),
                    owner: id(99),
                    name: format!("Pose {}", n % 13),
                    ..Default::default()
                },
            );
        }
        // the same maps, in the same iteration order, repaired the old way:
        // a sorted pass of the folder repair, then the rebuilt items sorted
        let mut old = Inventory {
            owner: id(99),
            root: id(1),
            folders: inv.folders.clone(),
            items: inv.items.clone(),
            ..Default::default()
        };
        inv.repair_lost_hierarchy();
        old.hierarchy_repaired = true;
        old.repair_lost_folders();
        let mut items: Vec<_> = old
            .items
            .values()
            .filter(|it| it.owner == old.owner && (it.parent.is_nil() || !old.folders.contains_key(&it.parent)))
            .cloned()
            .collect();
        old.repair_item_parents(&mut items, ItemSource::Cache);
        old.add_items_inner(items, None);
        for folder in old.folders.values_mut().filter(|f| !f.library) {
            folder.items.clear();
        }
        for item in old.items.values() {
            if let Some(folder) = old.folders.get_mut(&item.parent).filter(|f| !f.library) {
                folder.items.push(item.id);
            }
        }
        old.sort_all();
        assert_eq!(inv.folders.len(), old.folders.len());
        for (id, folder) in &inv.folders {
            assert_eq!(folder.children, old.folders[id].children, "children of {id}");
            assert_eq!(folder.items, old.folders[id].items, "items of {id}");
        }
        assert!(inv.folders.values().any(|f| f.items.len() > 3), "some folders hold several items");
    }
}
