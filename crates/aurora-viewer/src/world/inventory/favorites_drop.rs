// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llinventorybridge.cpp
//     Copyright (C) 2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llinventoryfunctions.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/lltooldraganddrop.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! A plain drop on the Favorites folder in the inventory window. Port of
//! LLFolderBridge::dragItemIntoFolder and dropToFavorites
//! (indra/newview/llinventorybridge.cpp) and can_move_to_landmarks
//! (indra/newview/llinventoryfunctions.cpp, both originally LGPL 2.1), the
//! same in the Second Life viewer, Firestorm and Alchemy: a landmark, or a
//! link to one, is copied into Favorites and the original stays where it is;
//! anything else is refused, a folder too
//! (LLFolderBridge::dragCategoryIntoFolder). Only the folder itself does
//! this: its sub-folders take a drop as any folder does.
//!
//! Differences. The reference viewers ask for the copy of a no-copy landmark
//! all the same and the server refuses it: here the drop is refused. They
//! copy a landmark once more when its copy is a favorite already: here it is
//! left out, so Favorites must be loaded. One kept in a sub-folder of
//! Favorites is a favorite already too: it moves up, where they copy it. For
//! a link they ask for the copy of the link itself: here for the copy of its
//! landmark, whose rights and folder locks then decide.

use super::{FetchState, Inventory, actions as rules};
use crate::world::favorites::FOLDER_FAVORITES;
use crate::world::landmarks::inventory_item;
use aurora_net::inventory::operations::Mutation;
use std::collections::HashSet;
use uuid::Uuid;

/// Whether `folder` is the Favorites folder itself.
pub fn is_favorites(inv: &Inventory, folder: Uuid) -> bool {
    rules::system(inv, FOLDER_FAVORITES) == Some(folder)
}

/// The change a plain drop of `ids` on `favorites`, the Favorites folder,
/// makes: copies, or moves, never both, so that one undo takes it back
/// (`undo::draft`). All or nothing, as LLToolDragAndDrop::dragOrDrop
/// (indra/newview/lltooldraganddrop.cpp) does with a selection: one entry
/// that cannot be taken refuses the drop.
pub fn drop_on(
    inv: &Inventory,
    ids: &[Uuid],
    favorites: Uuid,
    protected: &HashSet<Uuid>,
    worn: &HashSet<Uuid>,
) -> Result<Mutation, String> {
    // refuses a destination that takes nothing
    rules::move_selection(inv, &[], favorites, protected, worn)?;
    if inv.folders.get(&favorites).is_none_or(|f| f.state != FetchState::Fetched) {
        return Err(aurora_i18n::tr!("ui-inventory-loading-folder").into());
    }
    let (mut below, mut marks) = (Vec::new(), Vec::new());
    for id in rules::roots(inv, ids) {
        let mark = inventory_item(inv, id)
            .ok_or_else(|| aurora_i18n::tr!("world-inventory-actions-this-folder-cannot-receive-the-selection").to_string())?;
        if rules::under(inv, id, favorites) {
            below.push(id);
        } else {
            marks.push(mark);
        }
    }
    let mut change = Mutation::default();
    let mut known = landmarks_under(inv, favorites);
    for mark in &marks {
        // a landmark picked with its link, or twice the same place, too
        let new = known.insert(mark.id) && (mark.asset_id.is_nil() || known.insert(mark.asset_id));
        if new {
            rules::copy_one(inv, mark.id, favorites, &mut change, &mut HashSet::new())?;
        }
    }
    if !change.copies.is_empty() {
        return Ok(change);
    }
    let change = rules::move_selection(inv, &below, favorites, protected, worn)?;
    if !marks.is_empty() && change.operations.is_empty() {
        return Err(aurora_i18n::tr!("inventory-favorites-already").into());
    }
    Ok(change)
}

/// The landmarks below `folder` and their assets.
fn landmarks_under(inv: &Inventory, folder: Uuid) -> HashSet<Uuid> {
    let mut found = HashSet::new();
    let mut seen = HashSet::new();
    let mut folders = vec![folder];
    while let Some(id) = folders.pop() {
        let Some(f) = inv.folders.get(&id).filter(|_| seen.insert(id)) else {
            continue;
        };
        folders.extend(&f.children);
        for mark in f.items.iter().filter_map(|id| inventory_item(inv, *id)) {
            found.insert(mark.id);
            if !mark.asset_id.is_nil() {
                found.insert(mark.asset_id);
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::super::{FetchState, Folder};
    use super::*;
    use aurora_net::inventory::operations::Operation;
    use aurora_net::inventory::{InvFolder, InvItem};

    const AGENT: Uuid = Uuid::from_u128(900);
    const LIBRARY: Uuid = Uuid::from_u128(901);

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    /// Favorites (2) holds a landmark (10) and a sub-folder (6) with another
    /// (11) and an empty folder (7). Landmarks (3) holds: a full-permission
    /// one (20), a no-copy one (21), the original of the favorite 10 (23), a
    /// link to 20 (24), a notecard (25), a no-transfer one (26), a no-modify
    /// one (27), the original of 11 (28) and a sub-folder (5). A Library
    /// folder (4) holds one more (22).
    fn world() -> Inventory {
        let mut inv = Inventory {
            root: id(1),
            owner: AGENT,
            lib_owner: LIBRARY,
            ..Default::default()
        };
        for (n, parent, kind) in [(1, 0, 8), (2, 1, 23), (3, 1, 3), (4, 0, -1), (5, 3, -1), (6, 2, -1), (7, 6, -1)] {
            let info = InvFolder {
                id: id(n),
                parent: id(parent),
                name: format!("Folder {n}"),
                type_default: kind,
                ..Default::default()
            };
            inv.folders.insert(
                id(n),
                Folder {
                    info,
                    children: Vec::new(),
                    items: Vec::new(),
                    state: FetchState::Fetched,
                    library: n == 4,
                },
            );
            if let Some(f) = inv.folders.get_mut(&id(parent)) {
                f.children.push(id(n));
            }
        }
        inv.add_items(
            [
                (10, 2, 3, 1010, AGENT, rules::FULL, 0),
                (11, 6, 3, 1011, AGENT, rules::FULL, 0),
                (20, 3, 3, 1020, AGENT, rules::FULL, 0),
                (21, 3, 3, 1021, AGENT, rules::MODIFY | rules::TRANSFER, 0),
                (22, 4, 3, 1022, LIBRARY, rules::FULL, rules::COPY),
                (23, 3, 3, 1010, AGENT, rules::FULL, 0),
                (24, 3, 24, 20, AGENT, rules::FULL, 0),
                (25, 3, 7, 1025, AGENT, rules::FULL, 0),
                (26, 3, 3, 1026, AGENT, rules::COPY | rules::MODIFY, 0),
                (27, 3, 3, 1027, AGENT, rules::COPY | rules::TRANSFER, 0),
                (28, 3, 3, 1011, AGENT, rules::FULL, 0),
            ]
            .map(|(n, parent, kind, asset, owner, own, everyone)| InvItem {
                id: id(n),
                parent: id(parent),
                asset_type: kind,
                asset_id: id(asset),
                owner,
                owner_mask: own,
                everyone_mask: everyone,
                ..Default::default()
            })
            .to_vec(),
        );
        inv
    }

    /// What a drop of `cargo` copies and what it moves.
    fn take(inv: &Inventory, cargo: &[u128]) -> Result<(Vec<Uuid>, Vec<Uuid>), String> {
        let cargo: Vec<_> = cargo.iter().map(|n| id(*n)).collect();
        let change = drop_on(inv, &cargo, id(2), &HashSet::new(), &HashSet::new())?;
        assert!(change.copies.iter().all(|c| c.parent == id(2)));
        let moved = change.operations.iter().map(|op| match op {
            Operation::Patch { id: entry, body, .. } => {
                assert_eq!(body["parent_id"].as_uuid(), id(2));
                *entry
            }
            other => panic!("neither a copy nor a move: {other:?}"),
        });
        Ok((change.copies.iter().map(|c| c.item).collect(), moved.collect()))
    }

    fn refusal(key: &str) -> Result<(Vec<Uuid>, Vec<Uuid>), String> {
        Err(match key {
            "no copy" => aurora_i18n::tr!("world-inventory-actions-the-selection-contains-a-no-copy-item"),
            "loading" => aurora_i18n::tr!("ui-inventory-loading-folder"),
            "known" => aurora_i18n::tr!("inventory-favorites-already"),
            _ => aurora_i18n::tr!("world-inventory-actions-this-folder-cannot-receive-the-selection"),
        }
        .into())
    }

    #[test]
    fn only_the_favorites_folder_itself_copies() {
        let inv = world();
        assert!(is_favorites(&inv, id(2)));
        for other in [1, 3, 4, 5, 6, 10, 999] {
            assert!(!is_favorites(&inv, id(other)), "{other}");
        }
    }

    #[test]
    fn a_landmark_is_copied_by_its_rights() {
        let mut inv = world();
        assert_eq!(take(&inv, &[20]), Ok((vec![id(20)], vec![])), "full permissions");
        assert_eq!(take(&inv, &[22]), Ok((vec![id(22)], vec![])), "the Library");
        assert_eq!(take(&inv, &[24]), Ok((vec![id(20)], vec![])), "a link: its original");
        assert_eq!(take(&inv, &[26]), Ok((vec![id(26)], vec![])), "no transfer");
        assert_eq!(take(&inv, &[27]), Ok((vec![id(27)], vec![])), "no modify");
        assert_eq!(take(&inv, &[21]), refusal("no copy"));
        // someone else's item, and a group's: only what everyone may do
        for (owner, group_owned) in [(id(700), false), (AGENT, true)] {
            let it = inv.items.get_mut(&id(20)).expect("landmark");
            (it.owner, it.group_owned) = (owner, group_owned);
            assert_eq!(take(&inv, &[20]), refusal("no copy"));
        }
    }

    #[test]
    fn a_library_landmark_is_asked_from_the_library() {
        let change = drop_on(&world(), &[id(22)], id(2), &HashSet::new(), &HashSet::new()).expect("copied");
        assert_eq!(change.copies[0].owner, LIBRARY);
    }

    #[test]
    fn a_landmark_already_a_favorite_is_not_copied_again() {
        let inv = world();
        assert_eq!(take(&inv, &[10]), Ok((vec![], vec![])), "in the folder: nothing to do");
        assert_eq!(take(&inv, &[23]), refusal("known"), "its original");
        assert_eq!(take(&inv, &[28]), refusal("known"), "one kept in a sub-folder");
        assert_eq!(take(&inv, &[23, 20]), Ok((vec![id(20)], vec![])), "the others are copied");
    }

    #[test]
    fn a_landmark_below_favorites_moves_up_and_nothing_else_does() {
        let mut inv = world();
        assert_eq!(take(&inv, &[11]), Ok((vec![], vec![id(11)])));
        assert_eq!(take(&inv, &[11, 23]), Ok((vec![], vec![id(11)])), "with one known already");
        assert_eq!(take(&inv, &[6]), refusal("a folder"));
        assert_eq!(take(&inv, &[7]), refusal("a folder below"));
        inv.items.get_mut(&id(11)).expect("landmark").asset_type = 7;
        assert_eq!(take(&inv, &[11]), refusal("a notecard"));
    }

    /// Copies or moves, never both: the undo history keeps no such mix.
    #[test]
    fn a_drop_is_one_step_of_the_undo_history() {
        let inv = world();
        assert_eq!(take(&inv, &[11, 20]), Ok((vec![id(20)], vec![])), "the favorite stays below");
        for cargo in [&[id(11)][..], &[id(20)], &[id(11), id(20)]] {
            let change = drop_on(&inv, cargo, id(2), &HashSet::new(), &HashSet::new()).expect("taken");
            assert!(super::super::undo::draft(&inv, &change).is_some(), "{cargo:?}");
        }
    }

    /// What it holds is not known yet: a copy could be a second one.
    #[test]
    fn favorites_take_nothing_until_they_are_loaded() {
        let mut inv = world();
        inv.folders.get_mut(&id(2)).expect("Favorites").state = FetchState::Unknown;
        for n in [20, 23] {
            assert_eq!(take(&inv, &[n]), refusal("loading"), "{n}");
        }
    }

    #[test]
    fn a_selection_is_taken_whole_or_not_at_all() {
        let inv = world();
        assert_eq!(
            take(&inv, &[20, 24, 22]),
            Ok((vec![id(20), id(22)], vec![])),
            "a landmark and its link"
        );
        assert_eq!(take(&inv, &[20, 25]), refusal("a notecard"));
        assert_eq!(take(&inv, &[20, 5]), refusal("a folder"));
        assert_eq!(take(&inv, &[20, 21]), refusal("no copy"));
        assert_eq!(take(&inv, &[999]), refusal("unknown"));
    }

    #[test]
    fn a_locked_folder_does_not_hold_back_a_copy() {
        // the original stays in it
        let locked = HashSet::from([id(3), id(20)]);
        let change = drop_on(&world(), &[id(20)], id(2), &locked, &HashSet::new()).expect("copied");
        assert_eq!(change.copies.len(), 1);
    }
}
