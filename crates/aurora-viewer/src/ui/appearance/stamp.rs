// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer sources (indra/):
//   [Second Life viewer] newview/lloutfitslist.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/lloutfitgallery.cpp
//     Copyright (C) 2015, Linden Research, Inc.
//     originally LGPL 2.1 only
//   [Second Life viewer] newview/llinventoryobserver.cpp
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Translated to Rust and modified by the Aurora Viewer contributors from
// October 2026 on (dates in the Git history). LGPL 2.1 code is distributed
// here under GPL-3.0-or-later.
// See NOTICE.md.

//! When what Appearance shows has changed.
//!
//! The window's lists (the outfit tree, the gallery's pictures and counts,
//! the links still to fetch) were built again whenever the inventory
//! changed (`Inventory::generation`), that is at every reply of the
//! inventory server, every folder read and every item fetched, wherever in
//! the inventory. On an account of 17,000 folders and 300,000 items, with
//! Appearance open, that cost 30 to 100 ms a frame on the grid while
//! nothing in the outfits had changed. This follows the refresh scope of
//! the Second Life viewer's outfit lists: LLOutfitsList and LLOutfitGallery
//! (indra/newview/lloutfitslist.cpp, lloutfitgallery.cpp) are refreshed by
//! an LLInventoryCategoriesObserver (indra/newview/llinventoryobserver.cpp)
//! on My Outfits and on each outfit folder (LLOutfitListBase::refreshList,
//! onOutfitsRemoval), not by every change of the inventory.
//!
//! Two stamps move only when what they cover changes:
//! - `outfits`: My Outfits, its groups, its outfits and their subfolders,
//!   the items they hold and the originals their links point to;
//! - `current`: the Current Outfit and the outfit it was worn from, with
//!   the same items and originals.
//!
//! Each is checked once per change of the inventory: the folders it covers
//! are hashed (their record, state, children and items, without copying
//! anything), and the items written since the last check
//! (`Items::changed_since`) are looked up among those it covers. A journal
//! that cannot say what was written (too many writes, or everything at
//! once) moves both.

use crate::world::appearance as model;
use crate::world::inventory::Inventory;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use uuid::Uuid;

#[derive(Default)]
pub(super) struct Stamps {
    /// The inventory's generation at the last check.
    generation: Option<u64>,
    /// The items' journal at the last check.
    revision: u64,
    outfits: Part,
    current: Part,
}

#[derive(Default)]
struct Part {
    /// Each folder covered: its key (`folder_key`) and the items it was
    /// found holding, with their links' originals.
    folders: HashMap<Uuid, (u64, Vec<Uuid>)>,
    /// The covered folders that name each of those items.
    items: HashMap<Uuid, Vec<Uuid>>,
    /// The stamp at which each covered folder last moved.
    moved_at: HashMap<Uuid, u64>,
    /// What marks an original broken or still loading
    /// (`Inventory::broken`, `can_skip_wear_original`).
    loading: Option<u64>,
    stamp: u64,
}

impl Stamps {
    /// Brings the stamps up to `inv`.
    pub(super) fn update(&mut self, inv: &Inventory) {
        if self.generation == Some(inv.generation) {
            return;
        }
        self.generation = Some(inv.generation);
        let written: Option<Vec<Uuid>> = inv.items.changed_since(self.revision).map(Iterator::collect);
        self.revision = inv.items.revision();
        let written = written.as_deref();
        let cof = model::cof(inv);
        let base = model::base(inv);
        let current: Vec<Uuid> = [cof, base].into_iter().flatten().collect();
        self.current.update(inv, &current, written);
        let mut outfits: Vec<Uuid> = model::system_folder(inv, model::FT_MY_OUTFITS).into_iter().collect();
        for id in crate::world::outfit_folders::folders(inv) {
            // an outfit's subfolders are searched, and give it a picture
            if inv
                .folders
                .get(&id)
                .is_some_and(|f| f.info.type_default == model::FT_OUTFIT && !f.children.is_empty())
            {
                outfits.extend(crate::world::outfit_folders::contents_folders(inv, id).map(|f| f.info.id));
            } else {
                outfits.push(id);
            }
        }
        self.outfits.update(inv, &outfits, written);
    }

    /// Moves when My Outfits, its groups or outfits, or what they hold changed.
    pub(super) fn outfits(&self) -> u64 {
        self.outfits.stamp
    }

    /// Moves with `outfits` and with the Current Outfit.
    pub(super) fn all(&self) -> (u64, u64) {
        (self.outfits.stamp, self.current.stamp)
    }

    /// When a covered folder, or what it holds or links to, last changed:
    /// equal values mean nothing in it changed between two checks. A folder
    /// neither part covers gives `(None, None)`.
    pub(super) fn folder(&self, id: Uuid) -> (Option<u64>, Option<u64>) {
        (self.outfits.moved_at.get(&id).copied(), self.current.moved_at.get(&id).copied())
    }
}

impl Part {
    fn update(&mut self, inv: &Inventory, folders: &[Uuid], written: Option<&[Uuid]>) {
        let loading = loading_key(inv);
        // everything moves: an original may now be broken or loaded, or the
        // journal cannot say what was written (then everything is listed
        // again too)
        let mut all = self.loading != Some(loading) || written.is_none();
        self.loading = Some(loading);
        // the folders to list again: one that now holds a written item
        let mut rescan: HashSet<Uuid> = HashSet::new();
        // the folders that moved without being listed again: one that held
        // a written item or links to it (moved away, removed, renamed, an
        // original arrived or changed)
        let mut touched: HashSet<Uuid> = HashSet::new();
        for id in written.unwrap_or_default() {
            if let Some(parent) = inv
                .items
                .get(id)
                .map(|it| it.parent)
                .filter(|parent| self.folders.contains_key(parent))
            {
                rescan.insert(parent);
            }
            if let Some(holders) = self.items.get(id) {
                touched.extend(holders.iter().copied());
            }
        }
        if written.is_none() {
            rescan.extend(folders.iter().copied());
        }
        let mut kept = HashMap::with_capacity(folders.len());
        for id in folders {
            let key = folder_key(inv, *id);
            let entry = match self.folders.remove(id) {
                Some((was, ids)) if was == key && !rescan.contains(id) => (was, ids),
                old => {
                    touched.insert(*id);
                    if let Some((_, ids)) = old {
                        self.forget(*id, &ids);
                    }
                    let ids = held(inv, *id);
                    for item in &ids {
                        self.items.entry(*item).or_default().push(*id);
                    }
                    (key, ids)
                }
            };
            kept.insert(*id, entry);
        }
        // folders no longer covered (an outfit deleted, moved out)
        for (id, (_, ids)) in std::mem::replace(&mut self.folders, kept) {
            all = true;
            self.forget(id, &ids);
            self.moved_at.remove(&id);
        }
        if all {
            touched.extend(self.folders.keys().copied());
        }
        if all || !touched.is_empty() {
            self.stamp = self.stamp.wrapping_add(1);
            for id in &touched {
                if self.folders.contains_key(id) {
                    self.moved_at.insert(*id, self.stamp);
                }
            }
        }
    }

    fn forget(&mut self, folder: Uuid, ids: &[Uuid]) {
        for id in ids {
            if let Some(holders) = self.items.get_mut(id) {
                if let Some(at) = holders.iter().position(|f| *f == folder) {
                    holders.swap_remove(at);
                }
                if holders.is_empty() {
                    self.items.remove(id);
                }
            }
        }
    }
}

/// The items a folder holds and its links' originals.
fn held(inv: &Inventory, folder: Uuid) -> Vec<Uuid> {
    let mut ids = Vec::new();
    for item in inv.folders.get(&folder).into_iter().flat_map(|f| &f.items) {
        ids.push(*item);
        if let Some(it) = inv.items.get(item).filter(|it| matches!(it.asset_type, 24 | 25)) {
            ids.push(it.asset_id);
        }
    }
    ids
}

/// A folder's record and state, and the size of its lists: a server change
/// moves its version, a read its state, and a local change of its lists
/// writes an item (followed through the journal) or changes their size.
/// Nothing is looked up: this runs for every covered folder at every
/// change of the inventory.
fn folder_key(inv: &Inventory, id: Uuid) -> u64 {
    let mut h = DefaultHasher::new();
    if let Some(f) = inv.folders.get(&id) {
        let i = &f.info;
        (i.parent, &i.name, i.type_default, i.version, i.favorite, i.thumbnail).hash(&mut h);
        (std::mem::discriminant(&f.state), f.library, f.children.len(), f.items.len()).hash(&mut h);
        f.children.last().hash(&mut h);
    }
    h.finish()
}

/// A hash of `entries` whatever their order (a map's).
fn unordered(entries: impl Iterator<Item = impl Hash>) -> u64 {
    entries.fold(0_u64, |sum, entry| {
        let mut h = DefaultHasher::new();
        entry.hash(&mut h);
        sum.wrapping_add(h.finish())
    })
}

/// What marks an original broken or still loading. A read that fails again
/// changes no record and no length, only its count of attempts
/// (`Inventory::items_failed`): the count is part of the key, so that the
/// open window takes the retry each failure leaves and sees the last one
/// mark the original unreadable.
fn loading_key(inv: &Inventory) -> u64 {
    let mut h = DefaultHasher::new();
    (
        inv.root,
        inv.background_idle,
        inv.missing_items.len(),
        unordered(inv.item_failures.iter()),
        unordered(inv.give_up_rounds.iter()),
    )
        .hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::inventory::{FetchState, Folder};
    use aurora_net::inventory::{InvFolder, InvItem};

    const ROOT: u128 = 1;
    const COF: u128 = 2;
    const MY: u128 = 3;
    const OUTFIT: u128 = 4;
    const ELSEWHERE: u128 = 5;
    const SHIRT: u128 = 10;
    const LINK: u128 = 11;
    const OTHER: u128 = 12;
    const COF_LINK: u128 = 13;

    fn folder(inv: &mut Inventory, id: u128, parent: u128, kind: i32, items: &[u128]) {
        let id = Uuid::from_u128(id);
        inv.folders.insert(
            id,
            Folder {
                info: InvFolder {
                    id,
                    parent: Uuid::from_u128(parent),
                    name: format!("folder {id}"),
                    type_default: kind,
                    version: 1,
                    ..Default::default()
                },
                children: Vec::new(),
                items: items.iter().map(|n| Uuid::from_u128(*n)).collect(),
                state: FetchState::Fetched,
                library: false,
            },
        );
        if let Some(p) = inv.folders.get_mut(&Uuid::from_u128(parent)).filter(|_| parent != 0) {
            p.children.push(id);
        }
    }

    fn item(inv: &mut Inventory, id: u128, parent: u128, asset_type: i32, asset: u128) {
        inv.items.insert(
            Uuid::from_u128(id),
            InvItem {
                id: Uuid::from_u128(id),
                parent: Uuid::from_u128(parent),
                name: format!("item {id}"),
                asset_type,
                inv_type: 18,
                asset_id: Uuid::from_u128(asset),
                ..Default::default()
            },
        );
    }

    /// An outfit linking a shirt kept in another folder, a Current Outfit
    /// linking it too, and an unrelated item.
    fn wardrobe() -> Inventory {
        let mut inv = Inventory {
            root: Uuid::from_u128(ROOT),
            ..Default::default()
        };
        folder(&mut inv, ROOT, 0, 8, &[]);
        folder(&mut inv, COF, ROOT, crate::world::outfit::FT_CURRENT_OUTFIT, &[COF_LINK]);
        folder(&mut inv, MY, ROOT, model::FT_MY_OUTFITS, &[]);
        folder(&mut inv, OUTFIT, MY, model::FT_OUTFIT, &[LINK]);
        folder(&mut inv, ELSEWHERE, ROOT, -1, &[SHIRT, OTHER]);
        item(&mut inv, SHIRT, ELSEWHERE, 5, 900);
        item(&mut inv, OTHER, ELSEWHERE, 6, 901);
        item(&mut inv, LINK, OUTFIT, 24, SHIRT);
        item(&mut inv, COF_LINK, COF, 24, SHIRT);
        inv.generation += 1;
        inv
    }

    fn checked(stamps: &mut Stamps, inv: &mut Inventory) -> (u64, u64) {
        inv.generation += 1;
        stamps.update(inv);
        stamps.all()
    }

    #[test]
    fn an_unrelated_change_moves_nothing() {
        let mut inv = wardrobe();
        let mut stamps = Stamps::default();
        let before = checked(&mut stamps, &mut inv);
        // another item renamed, a folder elsewhere read again
        inv.items.get_mut(&Uuid::from_u128(OTHER)).expect("other").name = "renamed".into();
        inv.folders.get_mut(&Uuid::from_u128(ELSEWHERE)).expect("elsewhere").info.version += 1;
        assert_eq!(checked(&mut stamps, &mut inv), before);
        // and nothing changed at all
        assert_eq!(checked(&mut stamps, &mut inv), before);
    }

    #[test]
    fn a_read_failing_again_moves_both() {
        let mut inv = wardrobe();
        let mut stamps = Stamps::default();
        let mut last = checked(&mut stamps, &mut inv);
        // an original asked for and not read: each failure leaves a retry
        // to take, and the last one marks it unreadable
        let ghost = Uuid::from_u128(950);
        for attempt in 1..=crate::world::inventory::ITEM_FETCH_ATTEMPTS {
            inv.items_failed(&[ghost]);
            let now = checked(&mut stamps, &mut inv);
            assert!(now.0 != last.0 && now.1 != last.1, "failure {attempt}");
            last = now;
        }
        // the next round of reads starts
        inv.expire_given_up(std::time::Instant::now() + crate::world::inventory::ITEM_GIVE_UP);
        let now = checked(&mut stamps, &mut inv);
        assert!(now.0 != last.0 && now.1 != last.1, "a new round");
    }

    #[test]
    fn an_original_of_both_moves_both() {
        let mut inv = wardrobe();
        let mut stamps = Stamps::default();
        let (outfits, current) = checked(&mut stamps, &mut inv);
        inv.items.get_mut(&Uuid::from_u128(SHIRT)).expect("shirt").name = "renamed".into();
        let after = checked(&mut stamps, &mut inv);
        assert_ne!(after.0, outfits);
        assert_ne!(after.1, current);
    }

    #[test]
    fn the_current_outfit_moves_only_its_own() {
        let mut inv = wardrobe();
        let mut stamps = Stamps::default();
        let (outfits, current) = checked(&mut stamps, &mut inv);
        // a wear: a new link in the Current Outfit
        item(&mut inv, 14, COF, 24, OTHER);
        inv.folders
            .get_mut(&Uuid::from_u128(COF))
            .expect("cof")
            .items
            .push(Uuid::from_u128(14));
        let after = checked(&mut stamps, &mut inv);
        assert_eq!(after.0, outfits);
        assert_ne!(after.1, current);
        // from then on its original is followed too
        inv.items.get_mut(&Uuid::from_u128(OTHER)).expect("other").name = "renamed".into();
        assert_ne!(checked(&mut stamps, &mut inv).1, after.1);
    }

    #[test]
    fn an_outfit_folder_change_moves_the_outfits() {
        let mut inv = wardrobe();
        let mut stamps = Stamps::default();
        let before = checked(&mut stamps, &mut inv);
        inv.folders.get_mut(&Uuid::from_u128(OUTFIT)).expect("outfit").info.thumbnail = Uuid::from_u128(77);
        let after = checked(&mut stamps, &mut inv);
        assert_ne!(after.0, before.0);
        // a new outfit in My Outfits
        folder(&mut inv, 20, MY, model::FT_OUTFIT, &[]);
        assert_ne!(checked(&mut stamps, &mut inv).0, after.0);
    }

    #[test]
    fn a_missing_original_arriving_moves_the_outfits() {
        let mut inv = wardrobe();
        item(&mut inv, 15, OUTFIT, 24, 30);
        inv.folders
            .get_mut(&Uuid::from_u128(OUTFIT))
            .expect("outfit")
            .items
            .push(Uuid::from_u128(15));
        let mut stamps = Stamps::default();
        let before = checked(&mut stamps, &mut inv);
        item(&mut inv, 30, ELSEWHERE, 6, 902);
        assert_ne!(checked(&mut stamps, &mut inv).0, before.0);
    }

    #[test]
    fn a_journal_that_lost_track_moves_both() {
        let mut inv = wardrobe();
        let mut stamps = Stamps::default();
        let (outfits, current) = checked(&mut stamps, &mut inv);
        let _ = inv.items.values_mut();
        let after = checked(&mut stamps, &mut inv);
        assert_ne!(after.0, outfits);
        assert_ne!(after.1, current);
    }

    #[test]
    fn a_folder_still_loading_moves_its_part() {
        let mut inv = wardrobe();
        let mut stamps = Stamps::default();
        let before = checked(&mut stamps, &mut inv);
        inv.folders.get_mut(&Uuid::from_u128(OUTFIT)).expect("outfit").state = FetchState::Fetching;
        assert_ne!(checked(&mut stamps, &mut inv).0, before.0);
    }

    #[test]
    fn an_item_swapped_in_place_moves_the_outfits() {
        let mut inv = wardrobe();
        let mut stamps = Stamps::default();
        let before = checked(&mut stamps, &mut inv);
        // the folder keeps its version and its size: only the journal sees it
        item(&mut inv, 16, OUTFIT, 24, OTHER);
        inv.folders.get_mut(&Uuid::from_u128(OUTFIT)).expect("outfit").items = vec![Uuid::from_u128(16)];
        inv.items.get_mut(&Uuid::from_u128(LINK)).expect("link").parent = Uuid::from_u128(ELSEWHERE);
        let after = checked(&mut stamps, &mut inv);
        assert_ne!(after.0, before.0);
        // the new link's original is followed, the old one's no longer is
        inv.items.get_mut(&Uuid::from_u128(OTHER)).expect("other").name = "renamed".into();
        let renamed = checked(&mut stamps, &mut inv);
        assert_ne!(renamed.0, after.0);
        inv.items.get_mut(&Uuid::from_u128(LINK)).expect("link").name = "renamed".into();
        assert_eq!(checked(&mut stamps, &mut inv).0, renamed.0);
    }

    #[test]
    fn a_folder_moves_only_with_what_it_holds_or_links_to() {
        let mut inv = wardrobe();
        let mut stamps = Stamps::default();
        checked(&mut stamps, &mut inv);
        let outfit = stamps.folder(Uuid::from_u128(OUTFIT));
        let my = stamps.folder(Uuid::from_u128(MY));
        assert!(outfit.0.is_some(), "the outfit is covered");
        assert_eq!(stamps.folder(Uuid::from_u128(ELSEWHERE)), (None, None));
        // a wear moves the Current Outfit alone
        item(&mut inv, 14, COF, 24, OTHER);
        inv.folders
            .get_mut(&Uuid::from_u128(COF))
            .expect("cof")
            .items
            .push(Uuid::from_u128(14));
        checked(&mut stamps, &mut inv);
        assert_eq!(stamps.folder(Uuid::from_u128(OUTFIT)), outfit);
        // the shirt going away moves the outfit linking it, not My Outfits
        inv.items.remove(&Uuid::from_u128(SHIRT));
        checked(&mut stamps, &mut inv);
        assert_ne!(stamps.folder(Uuid::from_u128(OUTFIT)), outfit);
        assert_eq!(stamps.folder(Uuid::from_u128(MY)), my);
    }
}
