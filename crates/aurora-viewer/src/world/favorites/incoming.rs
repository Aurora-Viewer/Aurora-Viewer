// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/llfavoritesbar.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/lltooldraganddrop.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! A landmark dropped on the favourites: what it becomes, and where its copy
//! lands. Port of LLFavoritesBarCtrl::handleDragAndDrop and
//! handleNewFavoriteDragAndDrop (indra/newview/llfavoritesbar.cpp, originally
//! LGPL 2.1), the same in the Second Life viewer, Firestorm and Alchemy: the
//! landmark is copied into the Favorites folder, the original stays where it
//! is, and the copy takes the place it was dropped at.
//!
//! Three differences. The reference viewers ask for the copy of a no-copy
//! landmark all the same and the server refuses it: here the drop is refused.
//! They copy a landmark once more when its copy is a favourite already, and
//! refuse one dragged out of the Favorites folder itself: here its favourite
//! moves to the place of the drop. They ask nothing of RLVa's folder locks:
//! here those refuse the copy (`Incoming::unless`), as they do in the
//! inventory.

use super::{FOLDER_FAVORITES, Favorites};
use crate::world::inventory::{FetchState, Inventory, actions as rules};
use crate::world::landmarks::inventory_item;
use aurora_net::inventory::InvItem;
use aurora_net::inventory::operations::CopyItem;
use std::collections::HashSet;
use std::time::{Duration, Instant};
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

impl Incoming {
    /// Refused as a whole when one of the copies is `locked` (RLVa's folder
    /// locks); a favourite that only moves stays in its folder.
    pub fn unless(self, locked: impl Fn(Uuid) -> bool) -> Self {
        match &self {
            Self::Landmarks(steps) if steps.iter().any(|s| matches!(s, Step::Copy(item) if locked(*item))) => Self::Refused,
            _ => self,
        }
    }
}

/// A copy on its way: the landmark, its asset, and the favourite the copy
/// goes before (None: the end).
pub(super) struct Landing {
    item: Uuid,
    asset: Uuid,
    before: Option<Uuid>,
}

/// The answer for the cargo of a drag, good while the inventory stays the
/// same, and `FRESH` at most: RLVa's locks may change.
pub(super) struct Weighed {
    cargo: Vec<Uuid>,
    generation: u64,
    at: Instant,
    answer: Incoming,
}

const FRESH: Duration = Duration::from_millis(250);

/// What dropping `cargo` (inventory entries) on the favourites would do;
/// `favorites` is their list. All or nothing, as LLToolDragAndDrop does with
/// a selection (indra/newview/lltooldraganddrop.cpp): one entry that cannot
/// be taken refuses the drop.
pub fn incoming(inv: &Inventory, favorites: &[Uuid], cargo: &[Uuid]) -> Incoming {
    if cargo.is_empty() {
        return Incoming::Nothing;
    }
    // what Favorites holds must be known, to tell what is in it already
    let ready = rules::system(inv, FOLDER_FAVORITES)
        .is_some_and(|f| rules::destination(inv, f) && inv.folders.get(&f).is_some_and(|f| f.state == FetchState::Fetched));
    if !ready {
        return Incoming::Refused;
    }
    let known: Vec<_> = favorites
        .iter()
        .filter_map(|f| inventory_item(inv, *f).map(|it| (*f, it.id, it.asset_id)))
        .collect();
    let mut steps = Vec::new();
    let mut taken = HashSet::new();
    for id in cargo {
        let Some((step, asset)) = step(inv, &known, *id) else {
            return Incoming::Refused;
        };
        // a landmark picked with its link, or twice the same place
        let (Step::Move(item) | Step::Copy(item)) = step;
        if taken.insert(item) && (asset.is_nil() || taken.insert(asset)) {
            steps.push(step);
        }
    }
    Incoming::Landmarks(steps)
}

/// The step of one entry and its landmark's asset, if it can be taken;
/// `known`: each favourite, its landmark and the asset of that.
fn step(inv: &Inventory, known: &[(Uuid, Uuid, Uuid)], id: Uuid) -> Option<(Step, Uuid)> {
    let mark = inventory_item(inv, id)?;
    let same = |(_, item, asset): &&(Uuid, Uuid, Uuid)| *item == mark.id || !asset.is_nil() && *asset == mark.asset_id;
    let known = known.iter().find(|k| k.0 == id).or_else(|| known.iter().find(same));
    let step = match known {
        Some((favorite, ..)) => Step::Move(*favorite),
        // the right `rules::copy_tree` asks for
        None if rules::library(inv, mark.id) || rules::held(inv, mark) & rules::COPY != 0 => Step::Copy(mark.id),
        None => return None,
    };
    Some((step, mark.asset_id))
}

impl Favorites {
    /// The answer [`Favorites::weigh`] kept for `cargo`: a drag asks for it
    /// every frame.
    pub fn weighed(&self, inv: &Inventory, cargo: &[Uuid]) -> Option<Incoming> {
        self.weighed
            .as_ref()
            .filter(|w| w.generation == inv.generation && w.cargo == cargo && w.at.elapsed() < FRESH)
            .map(|w| w.answer.clone())
    }

    pub fn weigh(&mut self, inv: &Inventory, cargo: Vec<Uuid>, answer: Incoming) -> Incoming {
        self.weighed = Some(Weighed {
            cargo,
            generation: inv.generation,
            at: Instant::now(),
            answer: answer.clone(),
        });
        answer
    }

    /// `steps` are dropped before the favourite at `rank` (the end when past
    /// it), in their order. Those already there move at once; the copies to
    /// ask for are returned, each with the request [`Favorites::arrived`]
    /// knows it by. A landmark whose copy is on its way is not asked for
    /// again: that copy goes to the new place.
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
        for (n, step) in steps.iter().enumerate() {
            match *step {
                Step::Move(favorite) => self.place(inv, favorite, before),
                Step::Copy(item) => {
                    let Some(it) = inv.items.get(&item) else { continue };
                    let asset = it.asset_id;
                    // before the favourite that moves next, there by then
                    let next = steps[n..].iter().find_map(|s| match s {
                        Step::Move(favorite) => Some(*favorite),
                        Step::Copy(_) => None,
                    });
                    let before = next.or(before);
                    let same = |l: &&mut Landing| l.item == item || !asset.is_nil() && l.asset == asset;
                    if let Some(on_its_way) = self.landing.values_mut().find(same) {
                        on_its_way.before = before;
                        continue;
                    }
                    let request = Uuid::new_v4();
                    self.landing.insert(request, Landing { item, asset, before });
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
        let Some(Landing { before, .. }) = self.landing.remove(&request) else {
            return;
        };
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
    /// the original of the favourite 11 (23), a link to 20 (24), a
    /// notecard (25), a no-transfer landmark (26), and a no-modify one (27).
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
            folder(3, false, [20, 21, 23, 24, 25, 26, 27].map(id).to_vec()),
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
            (26, 3, 1026, AGENT, rules::COPY | rules::MODIFY, 0),
            (27, 3, 1027, AGENT, rules::COPY | rules::TRANSFER, 0),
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
        assert_eq!(take(&inv, &[26]), Incoming::Landmarks(vec![Step::Copy(id(26))]), "no transfer");
        assert_eq!(take(&inv, &[27]), Incoming::Landmarks(vec![Step::Copy(id(27))]), "no modify");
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
    fn a_locked_folder_refuses_the_copies_not_the_moves() {
        let inv = world();
        let locked = |item: Uuid| item == id(20);
        assert_eq!(take(&inv, &[22, 20]).unless(locked), Incoming::Refused);
        for free in [vec![22], vec![11], vec![]] {
            assert_eq!(take(&inv, &free).unless(locked), take(&inv, &free), "{free:?}");
        }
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
    fn favourites_and_new_landmarks_keep_the_order_of_the_selection() {
        let mut inv = world();
        let mut fav = Favorites::default();
        let steps = [Step::Move(id(12)), Step::Copy(id(20)), Step::Move(id(10)), Step::Copy(id(22))];
        let copies = fav.drop_in(&inv, &steps, 1);
        for ((request, copy), new) in copies.iter().zip([30, 31]) {
            let it = copied(&mut inv, copy.item, new);
            fav.arrived(&inv, *request, Some(&it));
        }
        assert_eq!(fav.list(&inv), [id(12), id(30), id(10), id(31), id(11)]);
    }

    #[test]
    fn a_landmark_dropped_again_before_its_copy_came_makes_one_favourite() {
        let mut inv = world();
        let mut fav = Favorites::default();
        let (request, _) = fav.drop_in(&inv, &[Step::Copy(id(20))], 0).remove(0);
        assert!(fav.drop_in(&inv, &[Step::Copy(id(20))], 2).is_empty(), "one copy");
        let it = copied(&mut inv, id(20), 30);
        fav.arrived(&inv, request, Some(&it));
        assert_eq!(fav.list(&inv), [id(10), id(11), id(30), id(12)], "at the last place");
    }

    #[test]
    fn a_drag_is_weighed_again_only_when_something_changed() {
        let mut inv = world();
        let mut fav = Favorites::default();
        assert_eq!(fav.weighed(&inv, &[id(20)]), None);
        let answer = fav.weigh(&inv, vec![id(20)], take(&inv, &[20]));
        assert_eq!(fav.weighed(&inv, &[id(20)]), Some(answer));
        assert_eq!(fav.weighed(&inv, &[id(21)]), None, "another cargo");
        inv.generation += 1;
        assert_eq!(fav.weighed(&inv, &[id(20)]), None, "another inventory");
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
