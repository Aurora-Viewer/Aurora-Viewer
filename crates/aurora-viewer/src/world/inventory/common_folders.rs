// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llinventorymodel.cpp
//     Copyright (C) 2014, Linden Research, Inc.
//     originally LGPL 2.1 only
//   newview/llstartup.cpp, newview/llviewerfoldertype.cpp,
//   llinventory/llfoldertype.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The system folders every inventory must have, created at login when the
//! grid has not made them. Port of LLInventoryModel::createCommonSystemCategories
//! and ensureCategoryForTypeExists (indra/newview/llinventorymodel.cpp), which
//! llstartup.cpp calls once the login skeleton is read.
//!
//! A new Second Life account comes without a Trash, Landmarks, Favorites,
//! Settings, Materials or Received Items folder (#5057): with no Trash,
//! nothing can be deleted ("Trash folder not found"), and a new landmark falls
//! in the root. The Legacy Viewer makes each one missing from the root, under
//! the name LLViewerFolderType::lookupNewCategoryName gives its type (English,
//! as the server stores it), with no name of our own.
//!
//! - Only a folder listed directly under the root counts, the smallest id of a
//!   type first, as ensureCategoryForTypeExists reads mParentChildCategoryTree:
//!   a folder of that type deeper in the tree does not.
//! - Once per login: the Legacy Viewer asks once and logs a creation that
//!   fails.
//! - One change per folder, as the Legacy Viewer sends one request per type:
//!   a creation that fails loses only its own folder. Each change only creates
//!   (`defer_folder_contents`), so the reply carries the new folder without
//!   reading the root again, and the application files it in the model.
//! - Aurora waits for the root's own listing too (the Aurora bridge does the
//!   same before it makes `#Aurora`), and for the cache file to be read, so
//!   that a folder the skeleton missed is never made twice. The application
//!   also waits for the region's capabilities, which the cache can beat:
//!   asked before them, the session refuses the change at once. The Legacy
//!   Viewer waits for its creations before going on with the login
//!   (STATE_INVENTORY_CALLBACKS); Aurora goes on, and what needs one of those
//!   folders finds it once the server answers.

use super::{FetchState, Inventory};
use aurora_net::inventory::operations::{Mutation, Operation};
use std::collections::HashSet;
use uuid::Uuid;

/// createCommonSystemCategories' folder types, in its order, with their
/// LLViewerFolderType names (llviewerfoldertype.cpp; the types of
/// llfoldertype.h).
pub(crate) const COMMON: [(i32, &str); 9] = [
    (14, "Trash"),
    (23, "Favorites"),
    (2, "Calling Cards"),
    (48, "My Outfits"),
    (46, "Current Outfit"),
    (3, "Landmarks"),
    (56, "Settings"),
    (57, "Materials"),
    (50, "Received Items"),
];

impl Inventory {
    /// The common system folders the root lacks, one change each, once per
    /// login (`common_folders_checked`); empty until the root is listed, or
    /// when nothing is missing.
    pub fn take_common_folders(&mut self) -> Vec<Mutation> {
        if self.common_folders_checked || self.root.is_nil() || self.held.is_some() {
            return Vec::new();
        }
        let Some(root) = self.folders.get(&self.root).filter(|f| f.state == FetchState::Fetched) else {
            return Vec::new();
        };
        self.common_folders_checked = true;
        let present: HashSet<i32> = root
            .children
            .iter()
            .filter_map(|id| self.folders.get(id))
            .filter(|f| !f.library && f.info.parent == self.root)
            .map(|f| f.info.type_default)
            .collect();
        let missing: Vec<(i32, &str)> = COMMON.into_iter().filter(|(kind, _)| !present.contains(kind)).collect();
        if !missing.is_empty() {
            // createNewCategory: "Creating new system folder, type …"
            let names: Vec<&str> = missing.iter().map(|(_, name)| *name).collect();
            log::warn!("inventory: creating the missing system folders {}", names.join(", "));
        }
        missing
            .into_iter()
            .map(|(kind, name)| Mutation {
                operations: vec![Operation::Folder {
                    id: Uuid::new_v4(),
                    parent: self.root,
                    name: name.into(),
                    type_default: kind,
                }],
                refresh: vec![self.root],
                defer_folder_contents: true,
                ..Default::default()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::inventory::Folder;
    use aurora_net::inventory::InvFolder;

    const ROOT: u128 = 1;

    fn folder(id: u128, parent: u128, kind: i32, library: bool) -> Folder {
        Folder {
            info: InvFolder {
                id: Uuid::from_u128(id),
                parent: Uuid::from_u128(parent),
                type_default: kind,
                ..Default::default()
            },
            children: Vec::new(),
            items: Vec::new(),
            state: FetchState::Fetched,
            library,
        }
    }

    /// A root listed with `kinds` under it, as the login and its fetch leave it.
    fn inventory(kinds: &[i32]) -> Inventory {
        let mut inv = Inventory {
            root: Uuid::from_u128(ROOT),
            ..Default::default()
        };
        inv.folders.insert(inv.root, folder(ROOT, 0, 8, false));
        for (i, kind) in kinds.iter().enumerate() {
            let id = 10 + i as u128;
            inv.folders.insert(Uuid::from_u128(id), folder(id, ROOT, *kind, false));
            inv.folders.get_mut(&inv.root).expect("root").children.push(Uuid::from_u128(id));
        }
        inv
    }

    fn created(changes: &[Mutation]) -> Vec<(i32, String)> {
        changes
            .iter()
            .map(|change| {
                assert_eq!(change.refresh, [Uuid::from_u128(ROOT)]);
                assert!(change.defer_folder_contents, "the reply carries the folder, no root readback");
                match &change.operations[..] {
                    [
                        Operation::Folder {
                            parent,
                            name,
                            type_default,
                            ..
                        },
                    ] => {
                        assert_eq!(*parent, Uuid::from_u128(ROOT), "made in the root");
                        (*type_default, name.clone())
                    }
                    other => panic!("one folder per change: {other:?}"),
                }
            })
            .collect()
    }

    #[test]
    fn a_new_account_gets_the_folders_its_root_lacks() {
        // the root of #5057's new account: Calling Cards, Current Outfit and
        // My Outfits among the folders the grid made, no Trash
        let mut inv = inventory(&[20, 13, 2, 5, 46, 21, 16, 48, 7, 6, 15, 10, 1, 0]);
        let changes = inv.take_common_folders();
        assert_eq!(
            created(&changes),
            [
                (14, "Trash".into()),
                (23, "Favorites".into()),
                (3, "Landmarks".into()),
                (56, "Settings".into()),
                (57, "Materials".into()),
                (50, "Received Items".into()),
            ]
        );
        assert!(inv.take_common_folders().is_empty(), "asked once per login");
    }

    #[test]
    fn a_complete_root_creates_nothing() {
        let mut inv = inventory(&COMMON.map(|(kind, _)| kind));
        assert!(inv.take_common_folders().is_empty());
        assert!(inv.common_folders_checked);
    }

    #[test]
    fn waits_for_the_root_and_the_cache() {
        let mut inv = inventory(&[]);
        inv.folders.get_mut(&inv.root).expect("root").state = FetchState::Unknown;
        assert!(inv.take_common_folders().is_empty(), "root not listed yet");
        assert!(!inv.common_folders_checked, "asked again once it is");
        inv.folders.get_mut(&inv.root).expect("root").state = FetchState::Fetched;
        inv.held = Some(Vec::new());
        assert!(inv.take_common_folders().is_empty(), "cache file still being read");
        inv.held = None;
        assert_eq!(inv.take_common_folders().len(), COMMON.len());
        let mut nothing = Inventory::default();
        assert!(nothing.take_common_folders().is_empty(), "no root before login");
    }

    #[test]
    fn only_the_roots_own_folders_count() {
        let mut inv = inventory(&[]);
        // a Trash deeper in the tree, a Library Trash and one listed under the
        // root but moved elsewhere since
        inv.folders.insert(Uuid::from_u128(20), folder(20, ROOT, -1, false));
        inv.folders.insert(Uuid::from_u128(21), folder(21, 20, 14, false));
        inv.folders.insert(Uuid::from_u128(22), folder(22, ROOT, 14, true));
        inv.folders.insert(Uuid::from_u128(23), folder(23, 20, 14, false));
        let root = inv.folders.get_mut(&inv.root).expect("root");
        root.children.extend([20, 22, 23].map(Uuid::from_u128));
        inv.folders
            .get_mut(&Uuid::from_u128(20))
            .expect("folder")
            .children
            .push(Uuid::from_u128(21));
        assert!(created(&inv.take_common_folders()).contains(&(14, "Trash".into())));
    }
}
