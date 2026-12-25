// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer, Firestorm and Alchemy sources (indra/):
//   [Second Life viewer] newview/llfavoritesbar.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Firestorm] newview/llfavoritesbar.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Alchemy] newview/llfavoritesbar.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Alchemy's changes to these sources: Copyright (C) Alchemy
// Viewer Project. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! A landmark dropped on the favourites: what it becomes, and where its copy
//! lands. Port of LLFavoritesBarCtrl::handleDragAndDrop and
//! handleNewFavoriteDragAndDrop (indra/newview/llfavoritesbar.cpp, originally
//! LGPL 2.1), the same in the Second Life viewer, Firestorm and Alchemy: the
//! landmark is copied into the Favorites folder, the original stays where it
//! is, and the copy takes the place it was dropped at.
//!
//! Two differences, both stricter. The reference viewers ask for the copy of
//! a no-copy landmark all the same and the server refuses it: here the drop
//! is refused. They copy a landmark that is already a favourite once more:
//! here its favourite moves to the place of the drop.

use super::{FOLDER_FAVORITES, Favorites};
use crate::world::inventory::{FetchState, Inventory, actions as rules};
use crate::world::landmarks::inventory_item;
use aurora_net::inventory::InvItem;
use aurora_net::inventory::operations::CopyItem;
use uuid::Uuid;

/// What a drop does with one landmark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// It is a favourite already: this favourite moves.
    Move(Uuid),
    /// This landmark (never a link) is copied into Favorites.
    Copy(Uuid),
}

/// What is carried over the favourites, as far as they are concerned.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Incoming {
    /// Nothing that comes from the inventory.
    #[default]
    Nothing,
    /// Something the favourites do not take.
    Refused,
    Landmarks(Vec<Step>),
}

/// What dropping `cargo` (inventory entries) on the favourites would do;
/// `favorites` is their list. All or nothing, as LLToolDragAndDrop does with
/// a selection: one entry that cannot be taken refuses the drop.
pub fn incoming(inv: &Inventory, favorites: &[Uuid], cargo: &[Uuid]) -> Incoming {
    if cargo.is_empty() {
        return Incoming::Nothing;
    }
    // what Favorites holds must be known, to tell what is in it already
    let ready = rules::system(inv, FOLDER_FAVORITES)
        .is_some_and(|f| rules::destination(inv, f) && inv.folders.get(&f).is_some_and(|f| f.state == FetchState::Fetched));
    let mut steps = Vec::new();
    let mut taken = Vec::new();
    for id in cargo {
        let Some((step, asset)) = ready.then(|| step(inv, favorites, *id)).flatten() else {
            return Incoming::Refused;
        };
        // a landmark picked with its link, or twice the same place
        if steps.contains(&step) || !asset.is_nil() && taken.contains(&asset) {
            continue;
        }
        steps.push(step);
        taken.push(asset);
    }
    Incoming::Landmarks(steps)
}

/// The step of one entry and its landmark's asset, if it can be taken.
fn step(inv: &Inventory, favorites: &[Uuid], id: Uuid) -> Option<(Step, Uuid)> {
    let mark = inventory_item(inv, id)?;
    let same = |other: Uuid| {
        inventory_item(inv, other).is_some_and(|it| it.id == mark.id || !mark.asset_id.is_nil() && it.asset_id == mark.asset_id)
    };
    let known = favorites
        .iter()
        .copied()
        .find(|f| *f == id)
        .or_else(|| favorites.iter().copied().find(|f| same(*f)));
    let step = match known {
        Some(favorite) => Step::Move(favorite),
        // the right `rules::copy_tree` asks for
        None if rules::library(inv, mark.id) || rules::held(inv, mark) & rules::COPY != 0 => Step::Copy(mark.id),
        None => return None,
    };
    Some((step, mark.asset_id))
}

impl Favorites {
    /// `steps` are dropped before the favourite at `rank` (the end when past
    /// it). Those already there move at once; the copies to ask for are
    /// returned, each with the request [`Favorites::arrived`] knows it by.
    pub fn drop_in(&mut self, inv: &Inventory, steps: &[Step], rank: usize) -> Vec<(Uuid, CopyItem)> {
        let Some(folder) = rules::system(inv, FOLDER_FAVORITES) else {
            return Vec::new();
        };
        // what follows the drop, whatever happens to the ranks meanwhile
        let before = self
            .list(inv)
            .iter()
            .skip(rank)
            .copied()
            .find(|id| !steps.contains(&Step::Move(*id)));
        let mut copies = Vec::new();
        for step in steps {
            match *step {
                Step::Move(favorite) => self.place(inv, favorite, before),
                Step::Copy(item) => {
                    let Some(it) = inv.items.get(&item) else { continue };
                    let request = Uuid::new_v4();
                    self.landing.insert(request, before);
                    copies.push((
                        request,
                        CopyItem {
                            item,
                            owner: if rules::library(inv, item) { inv.lib_owner } else { it.owner },
                            parent: folder,
                            name: String::new(),
                        },
                    ));
                }
            }
        }
        copies
    }

    /// The copy `request` is one [`Favorites::drop_in`] asked for.
    pub fn awaits(&self, request: Uuid) -> bool {
        self.landing.contains_key(&request)
    }

    /// The answer to a copy (LLItemCopiedCallback of
    /// handleNewFavoriteDragAndDrop): it takes its place, once in `inv`.
    pub fn arrived(&mut self, inv: &Inventory, request: Uuid, copy: Option<&InvItem>) {
        let Some(before) = self.landing.remove(&request) else { return };
        if let Some(copy) = copy {
            self.place(inv, copy.id, before);
            self.added = Some((copy.id, std::time::Instant::now()));
        }
    }

    /// Put `favorite` just before another one, or last without it.
    fn place(&mut self, inv: &Inventory, favorite: Uuid, before: Option<Uuid>) {
        let list = self.list(inv);
        let rank = before.and_then(|b| list.iter().position(|id| *id == b)).unwrap_or(list.len());
        self.rearrange(inv, favorite, rank);
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{id, inventory};
    use super::*;

    const AGENT: Uuid = Uuid::from_u128(500);
    const LIBRARY: Uuid = Uuid::from_u128(600);

    /// Three favourites (10, 11, 12) and, elsewhere, what can be dropped: a
    /// full-permission landmark (20), a no-copy one (21), a Library one (22),
    /// the original of the favourite 11 (23), a link to 20 (24), and a
    /// notecard (25).
    fn world() -> Inventory {
        let mut inv = inventory(&[(10, "A", 3), (11, "B", 2), (12, "C", 1)]);
        inv.owner = AGENT;
        inv.lib_owner = LIBRARY;
        for n in [10, 11, 12] {
            let it = inv.items.get_mut(&id(n)).expect("favourite");
            it.owner = AGENT;
            it.asset_id = id(n + 1000);
        }
        let folder = |n: u128, library: bool, items: Vec<Uuid>| {
            let mut f = inv.folders[&id(2)].clone();
            f.info.id = id(n);
            f.info.parent = Uuid::nil();
            f.library = library;
            f.items = items;
            f
        };
        let (landmarks, shared) = (
            folder(3, false, [20, 21, 23, 24, 25].map(id).to_vec()),
            folder(4, true, vec![id(22)]),
        );
        inv.folders.insert(id(3), landmarks);
        inv.folders.insert(id(4), shared);
        for (n, kind, asset, owner, own, everyone) in [
            (20, 3, 1020, AGENT, rules::FULL, 0),
            (21, 3, 1021, AGENT, rules::MODIFY | rules::TRANSFER, 0),
            (22, 3, 1022, LIBRARY, rules::FULL, rules::COPY),
            (23, 3, 1011, AGENT, rules::FULL, 0),
            (24, 24, 20, AGENT, rules::FULL, 0),
            (25, 7, 1025, AGENT, rules::FULL, 0),
        ] {
            inv.items.insert(
                id(n),
                InvItem {
                    id: id(n),
                    parent: id(if n == 22 { 4 } else { 3 }),
                    asset_type: kind,
                    asset_id: id(asset),
                    owner,
                    owner_mask: own,
                    everyone_mask: everyone,
                    ..Default::default()
                },
            );
        }
        inv.generation += 1;
        inv
    }

    fn take(inv: &Inventory, cargo: &[u128]) -> Incoming {
        let cargo: Vec<Uuid> = cargo.iter().map(|n| id(*n)).collect();
        incoming(inv, &[id(10), id(11), id(12)], &cargo)
    }

    /// The server's copy of `item` reaches the inventory as `new`.
    fn copied(inv: &mut Inventory, item: Uuid, new: u128) -> InvItem {
        let mut it = inv.items[&item].clone();
        it.id = id(new);
        it.parent = id(1);
        it.owner = AGENT;
        inv.items.insert(it.id, it.clone());
        inv.folders.get_mut(&id(1)).expect("favorites").items.push(it.id);
        inv.generation += 1;
        it
    }

    #[test]
    fn a_landmark_is_copied_by_its_rights() {
        let mut inv = world();
        assert_eq!(take(&inv, &[]), Incoming::Nothing);
        assert_eq!(take(&inv, &[20]), Incoming::Landmarks(vec![Step::Copy(id(20))]), "full permissions");
        assert_eq!(take(&inv, &[22]), Incoming::Landmarks(vec![Step::Copy(id(22))]), "the Library");
        assert_eq!(
            take(&inv, &[24]),
            Incoming::Landmarks(vec![Step::Copy(id(20))]),
            "a link: its original"
        );
        assert_eq!(take(&inv, &[21]), Incoming::Refused, "no copy");
        assert_eq!(take(&inv, &[25]), Incoming::Refused, "a notecard");
        assert_eq!(take(&inv, &[3]), Incoming::Refused, "a folder");
        assert_eq!(take(&inv, &[999]), Incoming::Refused, "unknown");
        // someone else's item, and a group's: only what everyone may do
        for (owner, group_owned) in [(id(700), false), (AGENT, true)] {
            let it = inv.items.get_mut(&id(20)).expect("landmark");
            (it.owner, it.group_owned) = (owner, group_owned);
            assert_eq!(take(&inv, &[20]), Incoming::Refused);
        }
    }

    #[test]
    fn a_landmark_already_there_moves_its_favourite() {
        let inv = world();
        assert_eq!(
            take(&inv, &[11]),
            Incoming::Landmarks(vec![Step::Move(id(11))]),
            "the favourite itself"
        );
        assert_eq!(take(&inv, &[23]), Incoming::Landmarks(vec![Step::Move(id(11))]), "its original");
    }

    #[test]
    fn a_selection_is_taken_whole_or_not_at_all() {
        let inv = world();
        assert_eq!(
            take(&inv, &[20, 24, 23, 22]),
            Incoming::Landmarks(vec![Step::Copy(id(20)), Step::Move(id(11)), Step::Copy(id(22))])
        );
        assert_eq!(take(&inv, &[20, 21]), Incoming::Refused);
    }

    #[test]
    fn nothing_is_taken_before_favorites_is_known() {
        let mut inv = world();
        inv.folders.get_mut(&id(1)).expect("favorites").state = FetchState::Unknown;
        assert_eq!(take(&inv, &[20]), Incoming::Refused);
    }

    #[test]
    fn a_copy_lands_where_it_was_dropped_and_the_original_stays() {
        let mut inv = world();
        let mut fav = Favorites::default();
        let copies = fav.drop_in(&inv, &[Step::Copy(id(20))], 1);
        let [(request, copy)] = copies.as_slice() else { panic!("one copy") };
        assert_eq!((copy.item, copy.owner, copy.parent), (id(20), AGENT, id(1)));
        assert!(fav.awaits(*request));
        // the bar changes while the copy is on its way: it still lands
        // before the favourite it was dropped at
        fav.rearrange(&inv, id(12), 0);
        let it = copied(&mut inv, id(20), 30);
        fav.arrived(&inv, *request, Some(&it));
        assert_eq!(fav.list(&inv), [id(12), id(10), id(30), id(11)]);
        assert_eq!(fav.added.map(|a| a.0), Some(id(30)));
        assert!(!fav.awaits(*request));
        assert_eq!(inv.items[&id(20)].parent, id(3), "the original did not move");
    }

    #[test]
    fn a_library_landmark_is_asked_from_the_library() {
        let mut inv = world();
        let mut fav = Favorites::default();
        let (request, copy) = fav.drop_in(&inv, &[Step::Copy(id(22))], 99).remove(0);
        assert_eq!(copy.owner, LIBRARY);
        let it = copied(&mut inv, id(22), 30);
        fav.arrived(&inv, request, Some(&it));
        assert_eq!(fav.list(&inv), [id(10), id(11), id(12), id(30)], "past the end: the last place");
    }

    #[test]
    fn several_landmarks_land_together_in_their_order() {
        let mut inv = world();
        let mut fav = Favorites::default();
        // the favourite the drop points at moves with the rest
        let steps = [Step::Move(id(11)), Step::Copy(id(20)), Step::Copy(id(22))];
        let copies = fav.drop_in(&inv, &steps, 1);
        for ((request, copy), new) in copies.iter().zip([30, 31]) {
            let it = copied(&mut inv, copy.item, new);
            fav.arrived(&inv, *request, Some(&it));
        }
        assert_eq!(fav.list(&inv), [id(10), id(11), id(30), id(31), id(12)]);
    }

    #[test]
    fn a_favourite_dropped_from_its_folder_only_moves() {
        let inv = world();
        let mut fav = Favorites::default();
        assert!(fav.drop_in(&inv, &[Step::Move(id(12))], 0).is_empty(), "nothing to copy");
        assert_eq!(fav.list(&inv), [id(12), id(10), id(11)]);
        // on its own place: the order stays
        fav.drop_in(&inv, &[Step::Move(id(10))], 1);
        assert_eq!(fav.list(&inv), [id(12), id(10), id(11)]);
    }

    #[test]
    fn a_refused_copy_leaves_the_order_alone() {
        let inv = world();
        let mut fav = Favorites::default();
        let (request, _) = fav.drop_in(&inv, &[Step::Copy(id(20))], 0).remove(0);
        fav.arrived(&inv, request, None);
        assert!(!fav.awaits(request));
        assert_eq!(fav.list(&inv), [id(10), id(11), id(12)]);
        assert!(fav.added.is_none());
    }
}
