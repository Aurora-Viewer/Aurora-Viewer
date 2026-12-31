// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llinventory/llfoldertype.cpp, llinventory/llfoldertype.h,
//   newview/llinventorybridge.cpp, newview/llinventoryfunctions.cpp,
//   newview/lloutfitslist.cpp, newview/lloutfitslist.h,
//   newview/llviewerinventory.cpp, newview/llwearableitemslist.cpp,
//   newview/llwearableitemslist.h
//     Copyright (C) 2010-2026, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Tinker (FS:TP, outfit list sort order)
//   newview/app_settings/settings.xml
//     Copyright (C) Linden Research, Inc. and The Phoenix Firestorm Project, Inc.
//     originally the sources' LICENSE (LGPL 2.1)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Folders of My Outfits that group outfits. The Legacy Viewer accepts
//! plain folders there (can_move_to_my_outfits_as_subfolder and
//! myoutfit_object_subfolder_type, indra/newview/llinventoryfunctions.cpp)
//! and lists the outfits they hold flat (LLOutfitListBase::refreshList and
//! isOutfitFolder, lloutfitslist.cpp; originally LGPL 2.1), leaving the
//! folders to the inventory. Aurora shows them as groups in Appearance and
//! creates, renames, moves and deletes them there (#1002); the inventory
//! keeps the same layout, so the Legacy Viewer still lists every outfit.

use super::appearance::{FT_MY_OUTFITS, FT_OUTFIT, base, system_folder};
use super::inventory::actions;
use super::inventory::{FetchState, Folder, Inventory};
use aurora_llsd::llsd_map;
use aurora_net::inventory::operations::{Mutation, Operation};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// The levels of plain folders a group may bring into My Outfits, itself
/// included: can_move_to_my_outfits_as_subfolder refuses a folder whose
/// plain subfolders go more than three levels below it. It limits what is
/// moved, not where it goes: an outfit or a group may sit at any depth, as
/// LLFolderBridge::dragCategoryIntoFolder accepts any plain folder that
/// myoutfit_object_subfolder_type finds under My Outfits, and
/// LLOutfitListBase::refreshList lists the outfits at every depth (#5488).
pub const GROUP_LEVELS: usize = 4;

/// The levels of groups Appearance walks below My Outfits, as many as the
/// Inventory window lists (`ui::inventory::rows::MAX_DEPTH`): far past any
/// wardrobe, it bounds the recursion of `tree` on the frame's thread. A
/// group deeper still is neither listed nor a place to move to, where
/// Firestorm walks without a bound.
pub const MAX_LEVELS: usize = 24;

/// LLFolderType::FT_NONE, the type of a plain folder.
const FT_NONE: i32 = -1;
/// LLFolderType::FT_TRASH.
const FT_TRASH: i32 = 14;

/// A row of the outfit tree: a group or an outfit, `depth` groups below My
/// Outfits (0 for what My Outfits holds itself).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub id: Uuid,
    pub depth: usize,
    pub group: bool,
    /// The outfits shown in a group, its subgroups' included.
    pub outfits: usize,
}

pub fn my_outfits(inv: &Inventory) -> Option<Uuid> {
    system_folder(inv, FT_MY_OUTFITS)
}

/// An outfit of our own for a container of My Outfits that holds it: an
/// outfit folder, or an old-style outfit (`old_style`). The callers check
/// that the parent is My Outfits or one of its groups.
fn outfit(inv: &Inventory, id: Uuid) -> bool {
    inv.folders.get(&id).is_some_and(|f| f.info.type_default == FT_OUTFIT && !f.library) || old_style(inv, id)
}

/// A plain folder of our own with more than three items and no subfolder:
/// LLOutfitListBase::isOutfitFolder (indra/newview/lloutfitslist.cpp, the
/// same in the Second Life viewer, Firestorm and Alchemy) takes it, inside My
/// Outfits, for an outfit made before outfit folders had their own type,
/// and lists it with the others. Aurora left it out of the outfits and the
/// groups alike, so such an outfit vanished once its items loaded (#6367).
fn old_style(inv: &Inventory, id: Uuid) -> bool {
    inv.folders
        .get(&id)
        .is_some_and(|f| f.info.type_default == FT_NONE && !f.library && f.children.is_empty() && f.items.len() > 3)
}

/// An old-style outfit (`old_style`) that My Outfits lists, at its top or
/// in a group. It is worn, renamed, pictured, favorited and deleted like
/// an outfit folder; only overwriting it with the current look stays with
/// outfit folders, whose links it replaces (its items are the originals).
pub fn old_style_outfit(inv: &Inventory, id: Uuid) -> bool {
    old_style(inv, id) && in_my_outfits(inv, id)
}

/// Our own outfit, which its picture, favorite and name may change
/// (LLOutfitContextMenu's "folder" rules, `gallery::MenuRules::folder`): an
/// outfit folder, or an old-style outfit My Outfits lists.
pub fn own_outfit(inv: &Inventory, id: Uuid) -> bool {
    inv.folders.get(&id).is_some_and(|f| f.info.type_default == FT_OUTFIT && !f.library) || old_style_outfit(inv, id)
}

/// Our own outfit still, out of the Trash: a photo taken for it, encoded or
/// waiting for its turn meanwhile, is saved there (or paid for, the HD
/// picture) only then. An old-style outfit left with three items or moved
/// out of My Outfits is a plain folder like any other.
pub fn takes_picture(inv: &Inventory, id: Uuid) -> bool {
    let trash = system_folder(inv, FT_TRASH);
    own_outfit(inv, id) && !actions::ancestors(inv, id).any(|a| Some(a) == trash)
}

/// A plain folder of our own that is not an old-style outfit (`old_style`).
fn plain_group(inv: &Inventory, id: Uuid) -> bool {
    inv.folders.get(&id).is_some_and(|f| f.info.type_default == FT_NONE && !f.library) && !old_style(inv, id)
}

/// How many groups lead from My Outfits to `id`, `id` included: 0 for My
/// Outfits itself, `None` when `id` is neither My Outfits nor a group in it.
/// Any depth counts up to `MAX_LEVELS`, which also ends the walk of a cycle
/// of parents (a malformed inventory).
pub fn depth(inv: &Inventory, id: Uuid) -> Option<usize> {
    let my = my_outfits(inv)?;
    let mut depth = 0;
    let mut at = id;
    while at != my {
        if !plain_group(inv, at) || depth >= MAX_LEVELS {
            return None;
        }
        depth += 1;
        at = inv.folders.get(&at)?.info.parent;
    }
    Some(depth)
}

/// A group of My Outfits.
pub fn is_group(inv: &Inventory, id: Uuid) -> bool {
    depth(inv, id).is_some_and(|d| d > 0)
}

/// My Outfits or one of its groups: where an outfit or a group can sit.
pub fn container(inv: &Inventory, id: Uuid) -> bool {
    depth(inv, id).is_some()
}

/// An outfit of My Outfits, at its top or in a group, as `tree` finds it.
pub fn in_my_outfits(inv: &Inventory, id: Uuid) -> bool {
    outfit(inv, id)
        && inv
            .folders
            .get(&id)
            .and_then(|f| inv.folders.get(&f.info.parent))
            .is_some_and(|parent| parent.children.contains(&id) && container(inv, parent.info.id))
}

/// The main order of the outfit list and gallery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SortBy {
    #[default]
    NameAscending,
    NameDescending,
    /// The Legacy Viewer's "Sort newest first".
    Newest,
    /// An Aurora addition: the same date, the other way (#2347).
    Oldest,
}

/// How outfits are sorted: `by`, under the two groupings that can be added
/// to it. The Legacy Viewer has separate settings for its list
/// (FSOutfitListSortOrder: newest first, favorites to top) and its gallery
/// (OutfitGallerySortOrder: favorites or images to top, one at a time).
/// Aurora has one choice for both views, and the two can be combined.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Sort {
    pub by: SortBy,
    pub favorites_first: bool,
    pub images_first: bool,
}

/// What an outfit's date is: the newest creation date of the items directly
/// in it. Folders have no date of their own, and saving an outfit makes new
/// links, so this is when it was last saved (get_outfit_tab_creation_date,
/// indra/newview/lloutfitslist.cpp). 0 for an outfit with no dated item.
fn outfit_date(inv: &Inventory, id: Uuid) -> i64 {
    let items = inv.folders.get(&id).into_iter().flat_map(|f| &f.items);
    items
        .filter_map(|item| inv.items.get(item))
        .map(|it| it.created_at)
        .max()
        .unwrap_or(0)
}

/// The date part of an outfit's sort key. An outfit with no date (not loaded yet) stays at the end in
/// both directions; its place then comes with its links.
fn date_rank(inv: &Inventory, id: Uuid, by: SortBy) -> i64 {
    let newest_first = match by {
        SortBy::NameAscending | SortBy::NameDescending => return 0,
        SortBy::Newest => true,
        SortBy::Oldest => false,
    };
    match outfit_date(inv, id) {
        ..=0 => i64::MAX,
        date if newest_first => -date,
        date => date,
    }
}

/// The groups and outfits a container holds, each in order: groups by name
/// (only Name: Z to A reverses them), outfits by `sort`.
fn children(inv: &Inventory, id: Uuid, sort: Sort) -> (Vec<(String, Uuid)>, Vec<(String, Uuid)>) {
    let mut groups = Vec::new();
    let mut outfits = Vec::new();
    for child in inv.folders.get(&id).into_iter().flat_map(|f| &f.children) {
        let Some(f) = inv.folders.get(child) else {
            continue;
        };
        if f.info.parent != id {
            continue;
        }
        let named = (f.info.name.to_lowercase(), *child);
        if outfit(inv, *child) {
            let rank = (
                sort.favorites_first && !f.info.favorite,
                sort.images_first && f.info.thumbnail.is_nil(),
                date_rank(inv, *child, sort.by),
            );
            outfits.push((rank, named));
        } else if plain_group(inv, *child) {
            groups.push(named);
        }
    }
    let descending = sort.by == SortBy::NameDescending;
    // names, and the ties of a date order, in dictionary order, as the Legacy
    // Viewer's LLOutfitTabNameComparator and LLOutfitTabDateComparator
    // (indra/newview/lloutfitslist.cpp, LLStringUtil::compareDict)
    let by_name = |a: &(String, Uuid), b: &(String, Uuid)| crate::natural_order::cmp_folded(&a.0, &b.0).then(a.1.cmp(&b.1));
    outfits.sort_by(|(a_rank, a), (b_rank, b)| {
        a_rank
            .cmp(b_rank)
            .then_with(|| if descending { by_name(b, a) } else { by_name(a, b) })
    });
    groups.sort();
    if descending {
        groups.reverse();
    }
    (groups, outfits.into_iter().map(|(_, named)| named).collect())
}

/// How `tree` orders a folder's groups and outfits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Order {
    /// The list: groups first, like the inventory's folders.
    List,
    /// The gallery: a group's own outfits before its subgroups, so that
    /// its section comes before theirs; My Outfits keeps its groups first.
    Gallery,
}

/// The outfit tree of My Outfits in display order (`Order`), its groups by
/// name and its outfits by `sort`. A filter (`needle`, lower case) keeps the
/// outfits whose name, one of whose groups' names or one of whose items'
/// names holds it, and the groups that keep one; without a filter every
/// group shows, empty ones too, so that a new one can be used.
pub fn tree(inv: &Inventory, needle: &str, sort: Sort, order: Order) -> Vec<Entry> {
    let mut entries = Vec::new();
    if let Some(my) = my_outfits(inv) {
        let walk = Walk { inv, needle, sort, order };
        walk.folder(my, 0, needle.is_empty(), &mut entries);
    }
    entries
}

struct Walk<'a> {
    inv: &'a Inventory,
    needle: &'a str,
    sort: Sort,
    order: Order,
}

impl Walk<'_> {
    /// Adds what the container `id` shows; how many outfits that is.
    fn folder(&self, id: Uuid, depth: usize, matched: bool, out: &mut Vec<Entry>) -> usize {
        let (groups, outfits) = children(self.inv, id, self.sort);
        let outfits_first = self.order == Order::Gallery && depth > 0;
        let mut count = 0;
        if outfits_first {
            count += self.outfits(&outfits, depth, matched, out);
        }
        count += self.groups(&groups, depth, matched, out);
        if !outfits_first {
            count += self.outfits(&outfits, depth, matched, out);
        }
        count
    }

    fn outfits(&self, outfits: &[(String, Uuid)], depth: usize, matched: bool, out: &mut Vec<Entry>) -> usize {
        let mut count = 0;
        for (name, outfit) in outfits {
            if matched || name.contains(self.needle) || self.contents(*outfit) {
                out.push(Entry {
                    id: *outfit,
                    depth,
                    group: false,
                    outfits: 0,
                });
                count += 1;
            }
        }
        count
    }

    /// Whether an item of the outfit `id` has `needle` in its name, so that
    /// the outfit is kept for what the Legacy Viewer shows inside it. Its
    /// subfolders are walked, folder links and items that do not go on the
    /// avatar left out, as LLWearableItemsList::updateList collects the
    /// outfit's items with collectDescendentsIf and LLFindOutfitItems
    /// (indra/newview/llwearableitemslist.cpp); the tab stays when the
    /// outfit's title or one of those items matches
    /// (LLOutfitsList::applyFilterToTab, lloutfitslist.cpp).
    fn contents(&self, id: Uuid) -> bool {
        contents_folders(self.inv, id).any(|folder| {
            folder.items.iter().filter_map(|id| self.inv.items.get(id)).any(|item| {
                if item.parent != folder.info.id {
                    return false;
                }
                // LLViewerInventoryItem::getType/getName and Appearance's rows use the link target.
                let original = if item.asset_type == 24 {
                    let Some(target) = self.inv.items.get(&item.asset_id) else {
                        // An unresolved wearable link's row shows its own label in grey.
                        return matches!(item.inv_type, 6 | 17 | 18 | 20) && item.name.to_lowercase().contains(self.needle);
                    };
                    target
                } else {
                    item
                };
                matches!(original.asset_type, 5 | 6 | 13 | 21) && original.name.to_lowercase().contains(self.needle)
            })
        })
    }

    fn groups(&self, groups: &[(String, Uuid)], depth: usize, matched: bool, out: &mut Vec<Entry>) -> usize {
        let mut count = 0;
        for (name, group) in groups {
            // (`children` keeps a folder only under its own parent, so a
            // cycle of parents is never entered again)
            if depth >= MAX_LEVELS {
                break;
            }
            let at = out.len();
            out.push(Entry {
                id: *group,
                depth,
                group: true,
                outfits: 0,
            });
            let inner = self.folder(*group, depth + 1, matched || name.contains(self.needle), out);
            if inner == 0 && !self.needle.is_empty() {
                out.truncate(at);
                continue;
            }
            out[at].outfits = inner;
            count += inner;
        }
        count
    }
}

/// The real folders searched inside an outfit, including the outfit itself.
pub fn contents_folders(inv: &Inventory, outfit: Uuid) -> impl Iterator<Item = &Folder> {
    let mut pending = vec![outfit];
    let mut seen = std::collections::HashSet::new();
    std::iter::from_fn(move || {
        loop {
            let id = pending.pop()?;
            let Some(folder) = inv.folders.get(&id).filter(|f| !f.library && seen.insert(id)) else {
                continue;
            };
            pending.extend(
                folder
                    .children
                    .iter()
                    .copied()
                    .filter(|child| inv.folders.get(child).is_some_and(|f| f.info.parent == id)),
            );
            return Some(folder);
        }
    })
}

/// Every group and outfit of My Outfits, for Appearance to keep loaded:
/// a group's outfits are known only once the group itself is.
pub fn folders(inv: &Inventory) -> Vec<Uuid> {
    let mut out = Vec::new();
    let Some(my) = my_outfits(inv) else {
        return out;
    };
    let mut seen = std::collections::HashSet::from([my]);
    let mut stack = vec![(my, 0)];
    while let Some((id, depth)) = stack.pop() {
        for child in inv.folders.get(&id).into_iter().flat_map(|f| &f.children) {
            if outfit(inv, *child) {
                out.push(*child);
            } else if plain_group(inv, *child) && depth < MAX_LEVELS && seen.insert(*child) {
                out.push(*child);
                stack.push((*child, depth + 1));
            }
        }
    }
    out
}

/// The most folders a group may hold: MAX_CONTENT of
/// can_move_to_my_outfits_as_subfolder.
pub const GROUP_CONTENT_LIMIT: usize = 255;

/// can_move_to_my_outfits_as_subfolder (llinventoryfunctions.cpp): whether
/// the plain folder `id` can sit in My Outfits as a group, brought in or
/// moved inside it. It holds no item and at most `GROUP_CONTENT_LIMIT`
/// folders, each an outfit or such a group itself, with no more than
/// `GROUP_LEVELS` levels of groups, its own included. The moves and the
/// pastes share it. Like Firestorm, it reads the folders as the inventory
/// holds them: one not read yet counts as empty, and one marked for a new
/// read keeps what it held (Appearance loads every group, `folders`).
pub fn group_fits(inv: &Inventory, id: Uuid) -> bool {
    fits(inv, id, 0, false)
}

/// `group_fits`, every plain folder of it read: what a copy needs, which
/// must know what it copies.
pub fn group_fits_read(inv: &Inventory, id: Uuid) -> bool {
    fits(inv, id, 0, true)
}

fn fits(inv: &Inventory, id: Uuid, level: usize, read: bool) -> bool {
    let Some(f) = inv.folders.get(&id) else {
        return false;
    };
    (!read || f.state == FetchState::Fetched)
        && f.items.is_empty()
        && f.info.type_default == FT_NONE
        && f.children.len() <= GROUP_CONTENT_LIMIT
        && level < GROUP_LEVELS
        // an outfit folder of any owner passes, Library ones included
        && f.children.iter().all(|child| {
            inv.folders.get(child).is_some_and(|c| c.info.type_default == FT_OUTFIT) || fits(inv, *child, level + 1, read)
        })
}

/// can_move_to_my_outfits_as_outfit as LLFolderBridge::dragCategoryIntoFolder
/// applies it to a plain folder already in My Outfits, which it then moves
/// as it is: no folder in it, and 1 to WearFolderLimit items, each one
/// can_move_to_outfit takes (wearables, objects, attachments, gestures,
/// textures and snapshots, and no coalesced object). A link is read as what
/// it points to, a broken one as itself
/// (LLViewerInventoryItem::getInventoryType and getFlags). Old-style
/// outfits and small groups of wearables.
pub fn moves_as_outfit(inv: &Inventory, id: Uuid) -> bool {
    inv.folders.get(&id).is_some_and(|f| {
        f.info.type_default == FT_NONE
            && !f.library
            && f.children.is_empty()
            && (1..=super::outfit_paste::WEAR_FOLDER_LIMIT).contains(&f.items.len())
            && f.items.iter().all(|item| {
                let target = actions::original(inv, *item).and_then(|o| inv.items.get(&o));
                target
                    .or_else(|| inv.items.get(item))
                    .is_some_and(|it| matches!(it.inv_type, 0 | 6 | 15 | 17 | 18 | 20) && !super::appearance::coalesced(it))
            })
            && container(inv, f.info.parent)
    })
}

/// Whether `id` can move within My Outfits at all, as
/// LLFolderBridge::dragCategoryIntoFolder takes a folder there: an outfit
/// of My Outfits, a group that `group_fits`, or a plain folder that
/// `moves_as_outfit`. A group holding loose items beside its folders, an
/// old-style outfit below it, or more than `GROUP_CONTENT_LIMIT` folders
/// stays where it is, as in Firestorm.
///
/// Aurora difference: an outfit moves whatever it holds, where Firestorm's
/// drag refuses one with a folder, more than WearFolderLimit items, or an
/// item can_move_to_outfit refuses (a notecard, a landmark, a folder link,
/// a coalesced object): Aurora lists an outfit's folders
/// (`contents_folders`), and refusing would strand such an outfit where it
/// is.
pub fn movable(inv: &Inventory, id: Uuid) -> bool {
    // an old-style outfit moves by Firestorm's rule (`moves_as_outfit`),
    // not by the outfit folders' difference above
    (in_my_outfits(inv, id) && !old_style(inv, id)) || (is_group(inv, id) && group_fits(inv, id)) || moves_as_outfit(inv, id)
}

/// Where a `movable` outfit or group may go: My Outfits or one of its
/// groups, at any depth, never itself nor below itself.
pub fn can_go(inv: &Inventory, id: Uuid, to: Uuid) -> bool {
    container(inv, to) && id != to && !actions::under(inv, to, id)
}

/// Whether `id` (an outfit or a group) can be moved into the container
/// `to`: `movable` and `can_go`.
pub fn can_move(inv: &Inventory, id: Uuid, to: Uuid) -> bool {
    movable(inv, id) && can_go(inv, id, to)
}

/// Moves outfits and groups into the container `to`; those already there
/// stay. LLViewerInventoryCategory::updateParentOnServer moves them (a
/// `parent_id` patch is sent as MoveInventoryFolder).
pub fn move_into(inv: &Inventory, ids: &[Uuid], to: Uuid) -> Result<Mutation, String> {
    let mut change = Mutation::default();
    for id in actions::roots(inv, ids) {
        if !can_move(inv, id, to) {
            return Err(aurora_i18n::tr!("world-outfit-folders-cannot-move-here").into());
        }
        let Some(from) = inv.folders.get(&id).map(|f| f.info.parent) else {
            return Err(aurora_i18n::tr!("common-item-not-found").into());
        };
        if from == to {
            continue;
        }
        change.operations.push(Operation::Patch {
            id,
            folder: true,
            body: llsd_map! { "parent_id" => to },
        });
        change.refresh.extend([from, to]);
    }
    if change.operations.is_empty() {
        return Err(aurora_i18n::tr!("world-outfit-folders-already-there").into());
    }
    change.refresh.sort();
    change.refresh.dedup();
    Ok(change)
}

/// A new, empty group in the container `parent`, at any depth.
pub fn create(inv: &Inventory, parent: Uuid, name: &str) -> Result<Mutation, String> {
    if !container(inv, parent) {
        return Err(aurora_i18n::tr!("world-outfit-folders-cannot-move-here").into());
    }
    actions::create_folder(parent, name)
}

/// A new group in `parent` and these outfits or groups moved into it, in
/// one mutation: the moves follow the folder's creation and take the id the
/// server gives it.
pub fn create_and_move(inv: &Inventory, parent: Uuid, name: &str, ids: &[Uuid]) -> Result<Mutation, String> {
    let mut change = create(inv, parent, name)?;
    let Some(Operation::Folder { id: new, .. }) = change.operations.first().cloned() else {
        return Err(aurora_i18n::tr!("common-item-not-found").into());
    };
    for id in actions::roots(inv, ids) {
        if !movable(inv, id) || id == parent || actions::under(inv, parent, id) {
            return Err(aurora_i18n::tr!("world-outfit-folders-cannot-move-here").into());
        }
        let Some(from) = inv.folders.get(&id).map(|f| f.info.parent) else {
            return Err(aurora_i18n::tr!("common-item-not-found").into());
        };
        change.operations.push(Operation::Patch {
            id,
            folder: true,
            body: llsd_map! { "parent_id" => new },
        });
        change.refresh.push(from);
    }
    change.refresh.sort();
    change.refresh.dedup();
    Ok(change)
}

pub fn rename(inv: &Inventory, id: Uuid, name: &str) -> Result<Mutation, String> {
    if !is_group(inv, id) {
        return Err(aurora_i18n::tr!("common-item-not-found").into());
    }
    actions::patch(inv, id, llsd_map! { "name" => actions::clean_name(name)? })
}

/// Whether a group holds the outfit being worn, which then cannot go to
/// the Trash (getCanRemoveOutfit keeps the current outfit).
pub fn holds_current(inv: &Inventory, id: Uuid) -> bool {
    base(inv).is_some_and(|current| current != id && actions::under(inv, current, id))
}

/// Moves a group, with the outfits it holds, to the Trash.
pub fn trash(inv: &Inventory, id: Uuid) -> Result<Mutation, String> {
    if !is_group(inv, id) {
        return Err(aurora_i18n::tr!("common-item-not-found").into());
    }
    if holds_current(inv, id) {
        return Err(aurora_i18n::tr!("world-appearance-the-current-outfit-cannot-be-deleted").into());
    }
    let trash = system_folder(inv, 14).ok_or(aurora_i18n::tr!("world-appearance-the-trash-folder-is-unavailable"))?;
    actions::patch(inv, id, llsd_map! { "parent_id" => trash })
}

/// The containers an outfit or a group can be moved to, in tree order:
/// My Outfits (depth 0), then every group.
pub fn targets(inv: &Inventory) -> Vec<(Uuid, usize)> {
    let mut out: Vec<_> = my_outfits(inv).map(|my| (my, 0)).into_iter().collect();
    out.extend(
        tree(inv, "", Sort::default(), Order::List)
            .into_iter()
            .filter(|e| e.group)
            .map(|e| (e.id, e.depth + 1)),
    );
    out
}

/// The names of the groups from My Outfits down to `id`, joined, for the
/// sections of the gallery ("Beach › Night").
pub fn path(inv: &Inventory, id: Uuid) -> String {
    let mut names = Vec::new();
    let mut at = id;
    while is_group(inv, at) {
        let Some(f) = inv.folders.get(&at) else { break };
        names.push(f.info.name.as_str());
        at = f.info.parent;
    }
    names.reverse();
    names.join(" › ")
}

/// Offline fixture for `AURORA_DEMO_APPEARANCE=folders…`: a "Club" group
/// with two outfits, a "Beach" group with one and a "Night" subgroup with
/// one, and an empty "Spring" group, beside the four demo outfits.
pub fn seed_demo(inv: &mut Inventory, agent: Uuid) {
    // the agent's inventory, as the login gives it
    if inv.owner.is_nil() {
        inv.owner = agent;
    }
    let Some(my) = my_outfits(inv) else {
        return;
    };
    let folder = |id: u128, parent: Uuid, name: &str, kind: i32| Folder {
        info: aurora_net::inventory::InvFolder {
            id: Uuid::from_u128(id),
            parent,
            name: name.into(),
            type_default: kind,
            version: 1,
            ..Default::default()
        },
        children: Vec::new(),
        items: Vec::new(),
        state: FetchState::Fetched,
        library: false,
    };
    let club = Uuid::from_u128(740);
    let beach = Uuid::from_u128(741);
    let night = Uuid::from_u128(742);
    let layout = [
        (740, my, "Club", FT_NONE),
        (741, my, "Beach", FT_NONE),
        (742, beach, "Night", FT_NONE),
        (743, my, "Spring", FT_NONE),
        (744, club, "Club Red", FT_OUTFIT),
        (745, club, "Club Black", FT_OUTFIT),
        (746, beach, "Beach Day", FT_OUTFIT),
        (747, night, "Beach Night", FT_OUTFIT),
    ];
    for (id, parent, name, kind) in layout {
        inv.folders.insert(Uuid::from_u128(id), folder(id, parent, name, kind));
        if let Some(f) = inv.folders.get_mut(&parent) {
            f.children.push(Uuid::from_u128(id));
        }
    }
    // the outfits wear a few of the demo clothes
    let items: Vec<_> = (710..717).map(Uuid::from_u128).filter(|id| inv.items.contains_key(id)).collect();
    for (outfit, take) in [(744, 5), (745, 6), (746, 4), (747, 7)] {
        let links: Vec<_> = items
            .iter()
            .take(take)
            .filter_map(|id| inv.items.get(id))
            .map(super::appearance::item_link)
            .collect();
        super::appearance::demo_replace(inv, agent, Uuid::from_u128(outfit), &links);
    }
}

/// Offline fixture for `AURORA_DEMO_APPEARANCE=folders-deep…`, on top of
/// `seed_demo`: groups six levels deep, as a resident sorts a large wardrobe
/// (avatar, look, hair, colour, store, season), two outfits at the bottom
/// and an empty group beside them (#5488); and a group holding a loose
/// notecard, which cannot move.
pub fn seed_demo_deep(inv: &mut Inventory, agent: Uuid) {
    // the agent's inventory, as the login gives it
    if inv.owner.is_nil() {
        inv.owner = agent;
    }
    let Some(my) = my_outfits(inv) else {
        return;
    };
    let Some(template) = inv.folders.get(&Uuid::from_u128(743)).cloned() else {
        return;
    };
    let layout = [
        (750, my, "Avatar", FT_NONE),
        (751, Uuid::from_u128(750), "Main look", FT_NONE),
        (752, Uuid::from_u128(751), "Long hair", FT_NONE),
        (753, Uuid::from_u128(752), "Silver hair", FT_NONE),
        (754, Uuid::from_u128(753), "Store, July", FT_NONE),
        (755, Uuid::from_u128(754), "Summer", FT_NONE),
        (756, Uuid::from_u128(754), "Store Look 1", FT_OUTFIT),
        (757, Uuid::from_u128(754), "Store Look 2", FT_OUTFIT),
        (770, my, "Shopping list", FT_NONE),
        (771, Uuid::from_u128(770), "Later", FT_NONE),
    ];
    for (id, parent, name, kind) in layout {
        let mut folder = template.clone();
        folder.info.id = Uuid::from_u128(id);
        folder.info.parent = parent;
        folder.info.name = name.into();
        folder.info.type_default = kind;
        inv.folders.insert(folder.info.id, folder);
        if let Some(f) = inv.folders.get_mut(&parent) {
            f.children.push(Uuid::from_u128(id));
        }
    }
    let items: Vec<_> = (710..717).map(Uuid::from_u128).filter(|id| inv.items.contains_key(id)).collect();
    for (outfit, take) in [(756, 5), (757, 3)] {
        let links: Vec<_> = items
            .iter()
            .take(take)
            .filter_map(|id| inv.items.get(id))
            .map(super::appearance::item_link)
            .collect();
        super::appearance::demo_replace(inv, agent, Uuid::from_u128(outfit), &links);
    }
    // A loose notecard beside a group: Shopping list cannot move (no group
    // holds items, `group_fits`), where the group Later inside it can.
    inv.add_items(vec![aurora_net::inventory::InvItem {
        id: Uuid::from_u128(772),
        parent: Uuid::from_u128(770),
        name: "Stores to visit".into(),
        asset_type: 7,
        inv_type: 7,
        ..Default::default()
    }]);
    inv.generation = inv.generation.wrapping_add(1);
}

/// The old-style outfit of `AURORA_DEMO_APPEARANCE=old-style`.
pub const DEMO_OLD_STYLE: Uuid = Uuid::from_u128(0x6367_0000);

/// Offline fixture for `AURORA_DEMO_APPEARANCE=old-style` (#6367): "Old
/// style look", a plain folder of My Outfits holding copies of five demo
/// clothes and no subfolder, as outfits were saved before they had their
/// own folder type. The Second Life viewer lists it with the outfits.
pub fn seed_demo_old_style(inv: &mut Inventory, agent: Uuid) {
    if inv.owner.is_nil() {
        inv.owner = agent;
    }
    let Some(my) = my_outfits(inv) else {
        return;
    };
    inv.folders.insert(
        DEMO_OLD_STYLE,
        Folder {
            info: aurora_net::inventory::InvFolder {
                id: DEMO_OLD_STYLE,
                parent: my,
                name: "Old style look".into(),
                type_default: FT_NONE,
                version: 1,
                ..Default::default()
            },
            children: Vec::new(),
            items: Vec::new(),
            state: FetchState::Fetched,
            library: false,
        },
    );
    if let Some(f) = inv.folders.get_mut(&my)
        && !f.children.contains(&DEMO_OLD_STYLE)
    {
        f.children.push(DEMO_OLD_STYLE);
    }
    let items = (710..717u128)
        .filter_map(|n| inv.items.get(&Uuid::from_u128(n)).cloned())
        .take(5)
        .enumerate()
        .map(|(at, mut it)| {
            it.id = Uuid::from_u128(0x6367_0001 + at as u128);
            it.parent = DEMO_OLD_STYLE;
            it
        })
        .collect();
    inv.apply(vec![aurora_net::inventory::FolderContents {
        folder_id: DEMO_OLD_STYLE,
        owner_id: agent,
        version: 2,
        folders: Vec::new(),
        items,
    }]);
}

/// A wardrobe with 320 destination groups for the long Move to folder menu.
pub fn seed_demo_many(inv: &mut Inventory) {
    let Some(my) = my_outfits(inv) else { return };
    let Some(template) = inv.folders.get(&Uuid::from_u128(743)).cloned() else {
        return;
    };
    for index in 0..320u128 {
        let id = Uuid::from_u128(1_485_000 + index);
        let parent = if index.is_multiple_of(4) {
            my
        } else {
            Uuid::from_u128(1_485_000 + index / 4 * 4)
        };
        let mut folder = template.clone();
        folder.info.id = id;
        folder.info.parent = parent;
        folder.info.name = if index.is_multiple_of(4) {
            format!("Wardrobe {:03}", index / 4)
        } else {
            format!("Style {index:03}")
        };
        inv.folders.insert(id, folder);
        if let Some(folder) = inv.folders.get_mut(&parent) {
            folder.children.push(id);
        }
    }
    inv.generation = inv.generation.wrapping_add(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn demo() -> Inventory {
        let mut inv = Inventory::default();
        super::super::appearance::seed_demo(&mut inv, Uuid::from_u128(1));
        seed_demo(&mut inv, Uuid::from_u128(1));
        inv
    }

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn rows(entries: &[Entry]) -> Vec<(u128, usize, bool, usize)> {
        entries.iter().map(|e| (e.id.as_u128(), e.depth, e.group, e.outfits)).collect()
    }

    #[test]
    fn inventory_outfit_moves_keep_group_rules_and_protection() {
        let inv = demo();
        let empty = std::collections::HashSet::new();
        let my = my_outfits(&inv).expect("My Outfits");
        for (ids, to) in [
            (vec![id(744), id(745)], id(742)),
            (vec![id(747)], my),
            (vec![id(740), id(744)], id(742)),
        ] {
            let change = actions::move_selection(&inv, &ids, to, &empty, &empty).expect("valid wardrobe move");
            assert!(change.move_only());
        }
        for (ids, to) in [
            (vec![id(744)], id(747)),          // an outfit cannot receive another outfit
            (vec![id(741)], id(742)),          // its own descendant
            (vec![id(710)], id(742)),          // a loose item
            (vec![id(744), id(710)], id(742)), // the whole mixed batch is refused
            (vec![id(701)], my),               // Current Outfit is protected
        ] {
            assert!(actions::move_selection(&inv, &ids, to, &empty, &empty).is_err());
        }
        // a locked folder holds only itself (LLFolderBridge::isProtected)
        let locked = |id| std::collections::HashSet::from([id]);
        assert!(actions::move_selection(&inv, &[id(744)], id(742), &locked(id(744)), &empty).is_err());
        for other in [id(740), id(742), id(741), my] {
            assert!(actions::move_selection(&inv, &[id(744)], id(742), &locked(other), &empty).is_ok());
        }
        let current = base(&inv).expect("current saved outfit");
        let trash = system_folder(&inv, 14).expect("Trash");
        assert!(actions::move_selection(&inv, &[current], trash, &empty, &empty).is_err());
        assert!(actions::move_selection(&inv, &[id(744)], trash, &empty, &empty).is_ok());
        // A group goes into a fourth level and deeper, as in Firestorm
        // (#5488); only what a group brings is limited.
        let mut inv = inv;
        let mut folder = inv.folders[&id(743)].clone();
        folder.info.id = id(748);
        folder.info.parent = id(742);
        inv.folders.get_mut(&id(742)).expect("Night").children.push(id(748));
        inv.folders.insert(id(748), folder.clone());
        folder.info.id = id(749);
        folder.info.parent = id(748);
        inv.folders.get_mut(&id(748)).expect("third level").children.push(id(749));
        inv.folders.insert(id(749), folder);
        assert!(actions::move_selection(&inv, &[id(740)], id(749), &empty, &empty).is_ok());
        let mut deeper = inv.folders[&id(743)].clone();
        deeper.info.id = id(758);
        deeper.info.parent = id(749);
        inv.folders.get_mut(&id(749)).expect("fourth level").children.push(id(758));
        inv.folders.insert(id(758), deeper);
        // Beach › Night › 748 › 749 › 758: five levels, more than a group brings
        assert!(actions::move_selection(&inv, &[id(741)], id(740), &empty, &empty).is_err());
        assert!(actions::move_selection(&inv, &[id(742)], id(740), &empty, &empty).is_ok());
        assert!(actions::move_selection(&inv, &[id(744)], id(749), &empty, &empty).is_ok());
        let mut current_folder = inv.folders[&current].info.clone();
        current_folder.parent = id(740);
        inv.server_updated(vec![current_folder], Vec::new());
        assert!(actions::move_selection(&inv, &[id(740)], trash, &empty, &empty).is_err());
    }

    #[test]
    fn the_tree_lists_groups_first_then_outfits_by_name() {
        let inv = demo();
        let all = rows(&tree(&inv, "", Sort::default(), Order::List));
        assert_eq!(
            all[..8],
            [
                (741, 0, true, 2),  // Beach
                (742, 1, true, 1),  //   Night
                (747, 2, false, 0), //     Beach Night
                (746, 1, false, 0), //   Beach Day
                (740, 0, true, 2),  // Club
                (745, 1, false, 0), //   Club Black
                (744, 1, false, 0), //   Club Red
                (743, 0, true, 0),  // Spring, empty
            ]
        );
        // the four demo outfits follow, by their names in this language
        let mut loose: Vec<_> = all[8..].iter().map(|r| (r.0, r.1, r.2)).collect();
        loose.sort();
        assert_eq!(loose, (702..706).map(|n| (n, 0, false)).collect::<Vec<_>>());
        let z_to_a = Sort {
            by: SortBy::NameDescending,
            ..Sort::default()
        };
        let reversed = tree(&inv, "", z_to_a, Order::List);
        assert_eq!(reversed[0].id, id(743), "Z to A: Spring first");
        assert!(reversed.last().is_some_and(|e| e.depth == 0 && !e.group), "loose outfits last");
    }

    #[test]
    fn the_gallery_puts_a_groups_outfits_before_its_subgroups() {
        let inv = demo();
        let all = rows(&tree(&inv, "", Sort::default(), Order::Gallery));
        assert_eq!(
            all[..4],
            [
                (741, 0, true, 2),  // Beach
                (746, 1, false, 0), //   Beach Day
                (742, 1, true, 1),  //   Night
                (747, 2, false, 0), //     Beach Night
            ]
        );
        // My Outfits keeps its groups first, its own outfits last
        assert!(all[8..].iter().all(|r| !r.2 && r.1 == 0));
    }

    #[test]
    fn a_filter_keeps_matching_outfits_and_the_outfits_of_matching_groups() {
        let inv = demo();
        // "night" names a group (its outfit stays) and the outfit itself
        assert_eq!(
            rows(&tree(&inv, "night", Sort::default(), Order::List)),
            vec![(741, 0, true, 1), (742, 1, true, 1), (747, 2, false, 0)]
        );
        // a group's name keeps all its outfits; empty groups go
        let club = rows(&tree(&inv, "club", Sort::default(), Order::List));
        assert_eq!(club, vec![(740, 0, true, 2), (745, 1, false, 0), (744, 1, false, 0)]);
        assert!(tree(&inv, "nothing", Sort::default(), Order::List).is_empty());
    }

    #[test]
    fn a_filter_also_keeps_the_outfits_that_contain_the_item() {
        let inv = demo();
        // "Earrings" is in "Neurolab" and "Leather Jacket" only, whatever
        // their names: the Legacy Viewer keeps a tab whose items match
        // (LLOutfitsList::applyFilterToTab with list->hasMatchedItems).
        let earrings = inv.items[&id(718)].name.to_lowercase();
        for order in [Order::List, Order::Gallery] {
            let rows = rows(&tree(&inv, &earrings, Sort::default(), order));
            let mut found: Vec<_> = rows.iter().map(|r| (r.0, r.2)).collect();
            found.sort();
            assert_eq!(found, vec![(704, false), (705, false)]);
        }
    }

    #[test]
    fn a_filter_walks_the_subfolders_of_an_outfit() {
        let mut inv = demo();
        let outfit = id(702);
        let inner = id(748);
        let mut folder = inv.folders[&id(743)].clone();
        folder.info.id = inner;
        folder.info.parent = outfit;
        folder.children.clear();
        folder.items.clear();
        inv.folders.insert(inner, folder);
        let mut item = inv.items[&id(719)].clone();
        item.id = id(750);
        item.parent = inner;
        item.name = "Zebra socks".into();
        inv.items.insert(item.id, item.clone());
        inv.folders.get_mut(&inner).expect("inner").items.push(item.id);
        inv.folders.get_mut(&outfit).expect("outfit").children.push(inner);
        assert_eq!(rows(&tree(&inv, "zebra", Sort::default(), Order::List)), vec![(702, 0, false, 0)]);
        inv.folders.get_mut(&inner).expect("inner").library = true;
        assert!(
            tree(&inv, "zebra", Sort::default(), Order::List).is_empty(),
            "the Library is outside the outfit"
        );
    }

    #[test]
    fn a_filter_matches_a_missing_wearable_links_grey_label_but_skips_folder_links() {
        let mut inv = demo();
        let outfit = id(704);
        let mut link = inv.items[&inv.folders[&outfit].items[0]].clone();
        link.id = id(9004);
        link.parent = outfit;
        link.asset_id = id(9005);
        link.asset_type = 24;
        link.inv_type = 18;
        link.name = "Unresolved garment".into();
        inv.missing_items.insert(link.asset_id);
        let mut folder_link = link.clone();
        folder_link.id = id(9006);
        folder_link.asset_type = 25;
        folder_link.asset_id = id(702);
        folder_link.name = "Referenced folder".into();
        inv.add_items(vec![link, folder_link]);
        assert_eq!(
            rows(&tree(&inv, "unresolved garment", Sort::default(), Order::List)),
            vec![(704, 0, false, 0)]
        );
        assert!(tree(&inv, "referenced folder", Sort::default(), Order::List).is_empty());
    }

    #[test]
    fn old_style_outfits_and_foreign_folders_are_not_groups() {
        let mut inv = demo();
        assert!(is_group(&inv, id(742)) && container(&inv, id(742)));
        assert_eq!(depth(&inv, id(742)), Some(2));
        assert!(container(&inv, my_outfits(&inv).expect("My Outfits")));
        assert!(!is_group(&inv, my_outfits(&inv).expect("My Outfits")));
        assert!(in_my_outfits(&inv, id(747)) && in_my_outfits(&inv, id(704)));
        // a plain folder of more than three items and no subfolder is an
        // old-style outfit (isOutfitFolder), not a group
        inv.folders.get_mut(&id(743)).expect("spring").items = (900..904).map(Uuid::from_u128).collect();
        assert!(!is_group(&inv, id(743)));
        // … that the outfits list (#6367)
        assert!(tree(&inv, "", Sort::default(), Order::List).contains(&Entry {
            id: id(743),
            depth: 0,
            group: false,
            outfits: 0,
        }));
        // the Current Outfit is not under My Outfits
        let cof = super::super::appearance::cof(&inv).expect("current outfit");
        assert!(!container(&inv, cof));
        // a Library outfit is not ours
        inv.folders.get_mut(&id(746)).expect("beach day").library = true;
        assert!(!in_my_outfits(&inv, id(746)));
    }

    /// LLOutfitListBase::isOutfitFolder: a plain folder of My Outfits with
    /// more than three items and no subfolder is listed as an outfit, at the
    /// top or in a group; with three items, or a subfolder, it stays a group;
    /// outside My Outfits or in the Library it is not ours to list (#6367).
    #[test]
    fn old_style_outfits_are_listed_with_the_outfits() {
        let mut inv = demo();
        seed_demo_old_style(&mut inv, id(1));
        let listed = |inv: &Inventory, outfit: Uuid| {
            tree(inv, "", Sort::default(), Order::Gallery)
                .iter()
                .any(|e| e.id == outfit && !e.group)
        };
        assert_eq!(inv.folders[&DEMO_OLD_STYLE].items.len(), 5, "the demo's copies");
        assert!(listed(&inv, DEMO_OLD_STYLE) && old_style_outfit(&inv, DEMO_OLD_STYLE) && in_my_outfits(&inv, DEMO_OLD_STYLE));
        assert!(!is_group(&inv, DEMO_OLD_STYLE) && !container(&inv, DEMO_OLD_STYLE));
        assert!(folders(&inv).contains(&DEMO_OLD_STYLE), "kept loaded like the other outfits");
        // the filter finds it by name
        assert!(
            tree(&inv, "old style", Sort::default(), Order::List)
                .iter()
                .any(|e| e.id == DEMO_OLD_STYLE)
        );
        // in a group, it is one of that group's outfits
        let my = my_outfits(&inv).expect("My Outfits");
        inv.folders
            .get_mut(&my)
            .expect("My Outfits")
            .children
            .retain(|c| *c != DEMO_OLD_STYLE);
        inv.folders.get_mut(&DEMO_OLD_STYLE).expect("old style").info.parent = id(740);
        inv.folders.get_mut(&id(740)).expect("Club").children.push(DEMO_OLD_STYLE);
        assert!(listed(&inv, DEMO_OLD_STYLE) && old_style_outfit(&inv, DEMO_OLD_STYLE));
        let club = tree(&inv, "", Sort::default(), Order::List)
            .into_iter()
            .find(|e| e.id == id(740))
            .expect("Club");
        assert_eq!(club.outfits, 3);
        // in the Library, it is not ours
        inv.folders.get_mut(&DEMO_OLD_STYLE).expect("old style").library = true;
        assert!(!listed(&inv, DEMO_OLD_STYLE) && !old_style_outfit(&inv, DEMO_OLD_STYLE));
        inv.folders.get_mut(&DEMO_OLD_STYLE).expect("old style").library = false;
        // a subfolder makes it a group of outfits
        inv.folders.get_mut(&DEMO_OLD_STYLE).expect("old style").children.push(id(9100));
        assert!(!old_style_outfit(&inv, DEMO_OLD_STYLE) && is_group(&inv, DEMO_OLD_STYLE));
        inv.folders.get_mut(&DEMO_OLD_STYLE).expect("old style").children.clear();
        // three items: a group, as before
        let kept = inv.folders.get_mut(&DEMO_OLD_STYLE).expect("old style").items.split_off(3);
        assert!(!listed(&inv, DEMO_OLD_STYLE) && is_group(&inv, DEMO_OLD_STYLE) && !old_style_outfit(&inv, DEMO_OLD_STYLE));
        inv.folders.get_mut(&DEMO_OLD_STYLE).expect("old style").items.extend(kept);
        // outside My Outfits, it is not an outfit of the list
        let root = inv.root;
        inv.folders.get_mut(&DEMO_OLD_STYLE).expect("old style").info.parent = root;
        assert!(!old_style_outfit(&inv, DEMO_OLD_STYLE));
    }

    /// A photo on its way is saved only in what is still an outfit of ours:
    /// not in an old-style outfit left with three items or moved out of My
    /// Outfits, nor in any outfit deleted meanwhile.
    #[test]
    fn a_photo_on_its_way_is_not_saved_in_what_is_no_outfit_any_more() {
        let mut inv = demo();
        seed_demo_old_style(&mut inv, id(1));
        let trash = system_folder(&inv, FT_TRASH).expect("Trash");
        let (my, root) = (my_outfits(&inv).expect("My Outfits"), inv.root);
        let typed = *folders(&inv)
            .iter()
            .find(|f| inv.folders[f].info.type_default == FT_OUTFIT)
            .expect("an outfit folder");
        assert!(takes_picture(&inv, DEMO_OLD_STYLE) && takes_picture(&inv, typed));
        // a group of outfits, and a folder that is gone, never do
        assert!(!takes_picture(&inv, id(740)) && !takes_picture(&inv, id(0xdead)));
        // an item left it: a plain folder, still writable
        let kept = inv.folders.get_mut(&DEMO_OLD_STYLE).expect("old style").items.split_off(3);
        assert!(actions::mutable(&inv, DEMO_OLD_STYLE) && !takes_picture(&inv, DEMO_OLD_STYLE));
        inv.folders.get_mut(&DEMO_OLD_STYLE).expect("old style").items.extend(kept);
        // moved out of My Outfits
        inv.folders.get_mut(&DEMO_OLD_STYLE).expect("old style").info.parent = root;
        assert!(actions::mutable(&inv, DEMO_OLD_STYLE) && !takes_picture(&inv, DEMO_OLD_STYLE));
        inv.folders.get_mut(&DEMO_OLD_STYLE).expect("old style").info.parent = my;
        assert!(takes_picture(&inv, DEMO_OLD_STYLE));
        // deleted, still an outfit folder of ours in the Trash
        inv.folders.get_mut(&typed).expect("outfit").info.parent = trash;
        assert!(own_outfit(&inv, typed) && !takes_picture(&inv, typed));
    }

    #[test]
    fn appearance_keeps_the_groups_and_their_outfits_loaded() {
        let inv = demo();
        let mut loaded = folders(&inv);
        loaded.sort();
        let mut expected: Vec<_> = (702..706).chain(740..748).map(Uuid::from_u128).collect();
        expected.sort();
        assert_eq!(loaded, expected);
    }

    #[test]
    fn moves_stay_within_my_outfits_and_its_depth() {
        let inv = demo();
        let my = my_outfits(&inv).expect("My Outfits");
        // outfits into a group, out of one
        let change = move_into(&inv, &[id(704), id(744)], id(742)).expect("moved");
        assert_eq!(change.operations.len(), 2);
        assert!(change.refresh.contains(&my) && change.refresh.contains(&id(740)) && change.refresh.contains(&id(742)));
        assert!(move_into(&inv, &[id(747)], my).is_ok());
        // already there
        assert!(move_into(&inv, &[id(744)], id(740)).is_err());
        // a group never into itself or below itself
        assert!(!can_move(&inv, id(741), id(741)));
        assert!(!can_move(&inv, id(741), id(742)));
        assert!(can_move(&inv, id(740), id(742)));
        // never outside My Outfits, never the COF
        let cof = super::super::appearance::cof(&inv).expect("current outfit");
        assert!(!can_move(&inv, id(704), cof));
        assert!(!can_move(&inv, cof, my));
        // the move is a parent change, sent as MoveInventoryFolder
        assert!(change.move_only());
    }

    /// Adds a plain group `n` to `parent`, as the inventory would list it.
    fn add_group(inv: &mut Inventory, n: u128, parent: Uuid) {
        let mut f = inv.folders[&id(743)].clone();
        f.info.id = id(n);
        f.info.parent = parent;
        f.children.clear();
        f.items.clear();
        inv.folders.insert(id(n), f);
        if let Some(p) = inv.folders.get_mut(&parent) {
            p.children.push(id(n));
        }
    }

    /// Puts the folder `n` in `to`, as the server's move would.
    fn reparent(inv: &mut Inventory, n: Uuid, to: Uuid) {
        let from = inv.folders[&n].info.parent;
        if let Some(f) = inv.folders.get_mut(&from) {
            f.children.retain(|c| *c != n);
        }
        inv.folders.get_mut(&n).expect("folder").info.parent = to;
        inv.folders.get_mut(&to).expect("folder").children.push(n);
    }

    /// Firestorm takes an outfit or a group into a plain folder of My Outfits
    /// at any depth and lists the outfits there; only a group moved in is
    /// limited, to three levels of plain folders below it (#5488).
    #[test]
    fn groups_and_outfits_sit_at_any_depth_like_firestorm() {
        let mut inv = demo();
        let my = my_outfits(&inv).expect("My Outfits");
        // Beach › Night (742) is two levels down; six more below it
        let mut parent = id(742);
        for n in 760..766 {
            assert!(create(&inv, parent, "Deeper").is_ok(), "a new group below {n}");
            add_group(&mut inv, n, parent);
            parent = id(n);
        }
        assert_eq!(depth(&inv, parent), Some(8));
        assert!(is_group(&inv, parent) && container(&inv, parent));
        assert!(create(&inv, parent, "Deeper still").is_ok());
        assert!(folders(&inv).contains(&parent));
        // an outfit and a small group go there, and show there
        assert!(can_move(&inv, id(744), parent));
        assert!(can_move(&inv, id(743), parent));
        assert!(move_into(&inv, &[id(744), id(743)], parent).is_ok());
        assert!(create_and_move(&inv, parent, "Store", &[id(744)]).is_ok());
        reparent(&mut inv, id(744), parent);
        assert!(in_my_outfits(&inv, id(744)));
        assert!(folders(&inv).contains(&id(744)));
        let entries = tree(&inv, "", Sort::default(), Order::List);
        assert!(entries.iter().any(|e| e.id == id(744) && e.depth == 8 && !e.group));
        assert!(entries.iter().any(|e| e.id == parent && e.depth == 7 && e.group));
        let night = entries.iter().find(|e| e.id == id(742)).expect("Night");
        assert_eq!(night.outfits, 2, "Beach Night and the outfit eight levels down");
        // filtered, it is still found
        let found = tree(&inv, "club red", Sort::default(), Order::Gallery);
        assert!(found.iter().any(|e| e.id == id(744)));
        // a group moved brings at most four levels of groups, itself included
        // (can_move_to_my_outfits_as_subfolder): 762 holds 763 › 764 › 765
        assert!(can_move(&inv, id(762), id(740)));
        assert!(can_move(&inv, id(762), my));
        assert!(!can_move(&inv, id(761), id(740)), "five levels");
        assert!(!can_move(&inv, id(741), my), "Beach holds eight levels");
        assert!(create_and_move(&inv, my, "Odd", &[id(761)]).is_err());
        // never below itself, however deep
        assert!(!can_move(&inv, id(762), parent));
        assert!(create(&inv, super::super::appearance::cof(&inv).expect("cof"), "x").is_err());
    }

    /// Whether a cut and paste of `group` into `to` moves it, as the move
    /// of `can_move` does.
    fn paste_moves(inv: &Inventory, group: Uuid, to: Uuid) -> bool {
        let none = std::collections::HashSet::new();
        matches!(
            super::super::outfit_paste::plan(inv, &[group], to, true, &none),
            Ok(super::super::outfit_paste::Paste::Edit(change))
                if change.move_only()
                    && change.operations.iter().any(|op| matches!(op, Operation::Patch { id, .. } if *id == group))
        )
    }

    /// Whether a copy and paste of `group` into `to` goes through.
    fn paste_copies(inv: &Inventory, group: Uuid, to: Uuid) -> bool {
        let none = std::collections::HashSet::new();
        matches!(
            super::super::outfit_paste::plan(inv, &[group], to, false, &none),
            Ok(super::super::outfit_paste::Paste::Edit(_))
        )
    }

    /// Puts a new item of this inventory type in the folder `parent`.
    fn add_item(inv: &mut Inventory, n: u128, parent: Uuid, inv_type: i32) {
        inv.add_items(vec![aurora_net::inventory::InvItem {
            id: id(n),
            parent,
            name: format!("item {n}"),
            asset_type: if inv_type == 7 { 7 } else { 0 },
            inv_type,
            ..Default::default()
        }]);
    }

    /// A group moves inside My Outfits on the rule of
    /// can_move_to_my_outfits_as_subfolder, the paste's: no loose items, no
    /// old-style outfit below it, at most 255 folders. A plain folder with
    /// no folder in it and items an outfit may hold moves too, as
    /// Firestorm's drag takes it for an outfit
    /// (can_move_to_my_outfits_as_outfit).
    #[test]
    fn a_group_moves_on_the_same_rule_as_its_paste() {
        let spring = id(743);
        let club = id(740);
        // Spring holding a group (780) that holds the outfit Club Black
        let nested = || {
            let mut inv = demo();
            add_group(&mut inv, 780, spring);
            reparent(&mut inv, id(745), id(780));
            inv
        };
        let base = demo();
        let my = my_outfits(&base).expect("My Outfits");
        let wearables: Vec<_> = (710..717).map(id).filter(|n| base.items.contains_key(n)).collect();
        assert!(wearables.len() >= 4, "the demo's clothes");
        // the demo's empty group, and one holding a group of outfits
        assert!(movable(&base, spring) && paste_moves(&base, spring, club));
        let inv = nested();
        assert!(group_fits(&inv, spring) && can_move(&inv, spring, club));
        assert!(paste_moves(&inv, spring, club) && paste_copies(&inv, spring, club));

        // loose items beside its folders: neither a group nor an outfit
        let mut loose = nested();
        loose.folders.get_mut(&spring).expect("Spring").items.push(wearables[0]);
        assert!(!movable(&loose, spring) && !can_move(&loose, spring, club));
        assert!(!paste_moves(&loose, spring, club));
        assert!(move_into(&loose, &[spring], club).is_err());
        assert!(create_and_move(&loose, club, "New", &[spring]).is_err());
        // its outfits and subgroups still move on their own
        assert!(can_move(&loose, id(780), club) && can_move(&loose, id(745), club));

        // no folder, and what an outfit may hold: Firestorm's drag moves it
        // as it is, a texture included (can_move_to_outfit)
        let mut few = demo();
        few.folders.get_mut(&spring).expect("Spring").items.extend(&wearables[..2]);
        add_item(&mut few, 790, spring, 0);
        assert!(few.folders[&spring].items.contains(&id(790)));
        assert!(is_group(&few, spring) && !group_fits(&few, spring));
        assert!(can_move(&few, spring, club));
        // a cut and paste moves it the same way (Firestorm's paste makes a
        // new outfit of it, as of a cut outfit)
        assert!(paste_moves(&few, spring, club));
        // a link is read as what it points to: one to a coalesced object
        // is refused, as can_move_to_outfit refuses the object
        let mut linked = demo();
        let object = |n: u128, flags: u32, parent: Uuid| aurora_net::inventory::InvItem {
            id: id(n),
            parent,
            name: format!("object {n}"),
            asset_type: 6,
            inv_type: 6,
            flags,
            ..Default::default()
        };
        let link = |n: u128, to: u128| aurora_net::inventory::InvItem {
            id: id(n),
            parent: spring,
            name: format!("link {n}"),
            asset_type: 24,
            inv_type: 6,
            asset_id: id(to),
            ..Default::default()
        };
        let coalesced = crate::ui::inventory::OBJECT_HAS_MULTIPLE_ITEMS;
        linked.add_items(vec![object(791, 0, club), object(792, coalesced, club), link(793, 791)]);
        assert!(linked.folders[&spring].items.contains(&id(793)));
        assert!(can_move(&linked, spring, id(742)), "a link to an object");
        linked.add_items(vec![link(794, 792)]);
        assert!(!can_move(&linked, spring, id(742)), "a link to a coalesced object");
        // a notecard is not something an outfit holds
        let mut note = demo();
        add_item(&mut note, 790, spring, 7);
        assert!(!can_move(&note, spring, club) && !paste_moves(&note, spring, club));
        // an old-style outfit of My Outfits (more than three items, no
        // folder) is not a group, and moves the same way
        let mut old_style = demo();
        old_style.folders.get_mut(&spring).expect("Spring").items.extend(&wearables[..4]);
        assert!(!is_group(&old_style, spring) && can_move(&old_style, spring, club));
        assert!(paste_moves(&old_style, spring, club));

        // an old-style outfit below a group is not a group
        let mut old = demo();
        add_group(&mut old, 780, spring);
        old.folders.get_mut(&id(780)).expect("group").items.extend(&wearables[..4]);
        assert!(!can_move(&old, spring, club) && !paste_moves(&old, spring, club));

        // at most 255 folders
        let mut many = demo();
        for n in 0..GROUP_CONTENT_LIMIT as u128 {
            add_group(&mut many, 3_000 + n, spring);
        }
        assert!(can_move(&many, spring, club) && paste_moves(&many, spring, club));
        add_group(&mut many, 3_000 + GROUP_CONTENT_LIMIT as u128, spring);
        assert!(!group_fits(&many, spring) && depth(&many, id(3_000)) == Some(2));
        assert!(!can_move(&many, spring, club) && !paste_moves(&many, spring, club));

        // a group marked for a new read keeps what it held: it still moves,
        // as in Firestorm; a copy waits for the read, to copy what it holds
        let mut unread = nested();
        unread.mark_unread([spring, id(780)]);
        assert!(can_move(&unread, spring, club) && paste_moves(&unread, spring, club));
        assert!(!paste_copies(&unread, spring, club));
        assert!(can_move(&unread, id(745), my), "an outfit inside it moves");
    }

    /// The walks stop at `MAX_LEVELS`, the Inventory window's own bound: a
    /// chain of groups deeper than that lists and takes nothing past it.
    #[test]
    fn the_walks_stop_past_the_inventory_windows_depth() {
        let mut inv = demo();
        let mut parent = my_outfits(&inv).expect("My Outfits");
        for n in 0..MAX_LEVELS as u128 + 3 {
            add_group(&mut inv, 2_000 + n, parent);
            parent = id(2_000 + n);
        }
        let last = id(2_000 + MAX_LEVELS as u128 - 1);
        assert_eq!(depth(&inv, last), Some(MAX_LEVELS));
        assert!(can_move(&inv, id(744), last));
        assert_eq!(depth(&inv, id(2_000 + MAX_LEVELS as u128)), None);
        assert!(!can_move(&inv, id(744), id(2_000 + MAX_LEVELS as u128)));
        let entries = tree(&inv, "", Sort::default(), Order::List);
        assert!(entries.iter().any(|e| e.id == last && e.depth == MAX_LEVELS - 1));
        assert!(entries.iter().all(|e| e.depth < MAX_LEVELS));
        let kept = folders(&inv);
        assert!(kept.contains(&last) && !kept.contains(&id(2_000 + MAX_LEVELS as u128)));
    }

    /// A malformed inventory whose parents and children loop ends the walks
    /// instead of hanging them.
    #[test]
    fn a_cycle_of_parents_ends_the_walk() {
        let mut inv = demo();
        add_group(&mut inv, 760, id(743));
        inv.folders.get_mut(&id(743)).expect("Spring").info.parent = id(760);
        inv.folders.get_mut(&id(760)).expect("group").children.push(id(743));
        assert_eq!(depth(&inv, id(760)), None);
        assert!(!container(&inv, id(743)));
        assert!(!can_move(&inv, id(744), id(760)));
        let _ = tree(&inv, "", Sort::default(), Order::List);
        let kept = folders(&inv);
        assert_eq!(kept.iter().filter(|f| **f == id(743)).count(), 1, "listed once");
    }

    /// The deep demo wardrobe (`AURORA_DEMO_APPEARANCE=folders-deep`).
    #[test]
    fn the_deep_demo_wardrobe_lists_its_outfits() {
        let mut inv = demo();
        seed_demo_deep(&mut inv, id(1));
        assert_eq!(depth(&inv, id(755)), Some(6));
        let entries = tree(&inv, "", Sort::default(), Order::List);
        for (outfit, level) in [(756, 5), (757, 5)] {
            assert!(entries.iter().any(|e| e.id == id(outfit) && e.depth == level), "{outfit}");
        }
        assert!(can_move(&inv, id(744), id(755)));
        assert!(can_move(&inv, id(756), id(740)));
        // Shopping list holds a loose notecard: it stays, its group moves
        assert!(inv.folders[&id(770)].items.contains(&id(772)));
        assert!(is_group(&inv, id(770)) && !movable(&inv, id(770)));
        assert!(can_move(&inv, id(771), id(740)));
    }

    #[test]
    fn a_new_group_can_take_the_selection_at_once() {
        let inv = demo();
        let my = my_outfits(&inv).expect("My Outfits");
        let change = create_and_move(&inv, my, "Work", &[id(703), id(744)]).expect("created");
        let Some(Operation::Folder { id: new, parent, .. }) = change.operations.first() else {
            panic!("the folder comes first: {change:?}");
        };
        assert_eq!(*parent, my);
        assert_eq!(change.operations.len(), 3);
        assert!(
            change.operations[1..]
                .iter()
                .all(|op| matches!(op, Operation::Patch { body, .. } if body["parent_id"].as_uuid() == *new))
        );
        assert!(change.refresh.contains(&my) && change.refresh.contains(&id(740)));
        // a group cannot go into a new folder made below itself
        assert!(create_and_move(&inv, id(742), "Inner", &[id(741)]).is_err());
        // nor anything from outside My Outfits
        let cof = super::super::appearance::cof(&inv).expect("current outfit");
        assert!(create_and_move(&inv, my, "Odd", &[cof]).is_err());
    }

    #[test]
    fn a_group_holding_the_worn_outfit_stays_out_of_the_trash() {
        let mut inv = demo();
        assert!(trash(&inv, id(740)).is_ok());
        assert!(trash(&inv, id(704)).is_err(), "an outfit is not a group");
        // the worn outfit (Leather jacket) moves into Club
        inv.folders.get_mut(&id(705)).expect("worn").info.parent = id(740);
        assert!(holds_current(&inv, id(740)));
        assert!(trash(&inv, id(740)).is_err());
        assert!(rename(&inv, id(740), "  Clubbing ").is_ok());
        assert!(rename(&inv, id(740), "   ").is_err());
        assert!(rename(&inv, id(705), "Outfit").is_err());
    }

    #[test]
    fn targets_and_paths_follow_the_tree() {
        let inv = demo();
        let my = my_outfits(&inv).expect("My Outfits");
        assert_eq!(targets(&inv), vec![(my, 0), (id(741), 1), (id(742), 2), (id(740), 1), (id(743), 1)]);
        assert_eq!(path(&inv, id(742)), "Beach › Night");
        assert_eq!(path(&inv, my), "");
    }

    /// The demo outfits, dated by the links added to them.
    fn dated(dates: &[(u128, i64)]) -> Inventory {
        let mut inv = Inventory::default();
        super::super::appearance::seed_demo(&mut inv, id(1));
        let items = dates.iter().enumerate().flat_map(|(n, (outfit, date))| {
            // the outfit's date is its newest link, whatever the order
            [date / 2, *date].map(|created_at| aurora_net::inventory::InvItem {
                id: Uuid::new_v4(),
                parent: id(*outfit),
                name: format!("link {n}"),
                created_at,
                ..Default::default()
            })
        });
        let items: Vec<_> = items.collect();
        inv.add_items(items);
        inv
    }

    fn sorted(inv: &Inventory, sort: Sort) -> Vec<u128> {
        tree(inv, "", sort, Order::List).iter().map(|e| e.id.as_u128()).collect()
    }

    fn by(by: SortBy) -> Sort {
        Sort { by, ..Sort::default() }
    }

    #[test]
    fn date_orders_use_the_newest_link_and_keep_undated_outfits_last() {
        // 702 has no dated link: not loaded yet, in both directions
        let inv = dated(&[(703, 300), (704, 100), (705, 200)]);
        assert_eq!(sorted(&inv, by(SortBy::Newest)), [703, 705, 704, 702]);
        assert_eq!(sorted(&inv, by(SortBy::Oldest)), [704, 705, 703, 702]);
    }

    #[test]
    fn outfits_saved_at_the_same_time_keep_name_order() {
        let inv = dated(&[(702, 100), (703, 100), (704, 100), (705, 100)]);
        let names = sorted(&inv, Sort::default());
        assert_eq!(sorted(&inv, by(SortBy::Newest)), names);
        assert_eq!(sorted(&inv, by(SortBy::Oldest)), names);
    }

    #[test]
    fn outfit_names_compare_their_numbers_by_value_in_every_order() {
        let mut inv = dated(&[(702, 100), (703, 100)]);
        for (outfit, name) in [(702, "Look 10"), (703, "Look 2")] {
            inv.folders.get_mut(&id(outfit)).expect("a demo outfit").info.name = name.into();
        }
        let ours = |inv: &Inventory, sort| -> Vec<u128> { sorted(inv, sort).into_iter().filter(|n| [702, 703].contains(n)).collect() };
        assert_eq!(ours(&inv, Sort::default()), [703, 702]);
        assert_eq!(ours(&inv, by(SortBy::Newest)), [703, 702]);
        assert_eq!(ours(&inv, by(SortBy::Oldest)), [703, 702]);
        assert_eq!(ours(&inv, by(SortBy::NameDescending)), [702, 703]);
    }

    #[test]
    fn favorites_and_images_go_on_top_of_any_order_and_combine() {
        let mut inv = dated(&[(702, 400), (703, 300), (704, 200), (705, 100)]);
        inv.folders.get_mut(&id(704)).expect("outfit").info.favorite = true;
        inv.folders.get_mut(&id(705)).expect("outfit").info.favorite = true;
        inv.folders.get_mut(&id(703)).expect("outfit").info.thumbnail = id(9);
        inv.folders.get_mut(&id(705)).expect("outfit").info.thumbnail = id(9);
        let sort = |favorites_first, images_first| Sort {
            by: SortBy::Newest,
            favorites_first,
            images_first,
        };
        assert_eq!(sorted(&inv, sort(false, false)), [702, 703, 704, 705]);
        assert_eq!(sorted(&inv, sort(true, false)), [704, 705, 702, 703]);
        assert_eq!(sorted(&inv, sort(false, true)), [703, 705, 702, 704]);
        assert_eq!(sorted(&inv, sort(true, true)), [705, 704, 703, 702]);
        // on a name order, each part stays reversed
        let z_to_a = Sort {
            by: SortBy::NameDescending,
            favorites_first: true,
            images_first: false,
        };
        let names = sorted(&inv, by(SortBy::NameDescending));
        let (top, rest): (Vec<u128>, Vec<u128>) = names.iter().partition(|n| [704, 705].contains(*n));
        assert_eq!(sorted(&inv, z_to_a), [top, rest].concat());
    }

    #[test]
    fn groups_stay_by_name_under_a_date_order_and_each_group_sorts_its_outfits() {
        let mut inv = demo();
        // Club holds two outfits: the later name gets the newer date
        let club: Vec<_> = inv.folders[&id(740)].children.clone();
        assert_eq!(club, [id(744), id(745)]);
        let names = |inv: &Inventory, sort| -> Vec<Uuid> {
            tree(inv, "", sort, Order::List)
                .iter()
                .map(|e| e.id)
                .filter(|e| club.contains(e))
                .collect()
        };
        let by_name = names(&inv, Sort::default());
        let links: Vec<_> = by_name
            .iter()
            .enumerate()
            .map(|(n, outfit)| aurora_net::inventory::InvItem {
                id: Uuid::new_v4(),
                parent: *outfit,
                created_at: 100 + n as i64,
                ..Default::default()
            })
            .collect();
        inv.add_items(links);
        let reversed: Vec<_> = by_name.iter().rev().copied().collect();
        assert_eq!(names(&inv, by(SortBy::Newest)), reversed);
        assert_eq!(names(&inv, by(SortBy::Oldest)), by_name);
        let groups = |sort| -> Vec<Uuid> { tree(&inv, "", sort, Order::List).iter().filter(|e| e.group).map(|e| e.id).collect() };
        assert_eq!(groups(by(SortBy::Newest)), groups(Sort::default()));
        assert_eq!(groups(by(SortBy::Oldest)), groups(Sort::default()));
    }

    #[test]
    fn the_filter_applies_to_date_orders_too() {
        let mut inv = dated(&[(702, 400), (703, 100), (704, 200), (705, 300)]);
        // the English names, in every language
        for (outfit, name) in [(702, "Empty"), (703, "Cop"), (705, "Leather Jacket")] {
            inv.folders.get_mut(&id(outfit)).expect("an outfit").info.name = name.into();
        }
        inv.items.get_mut(&id(720)).expect("an item").name = "Boots".into();
        let found = |sort| -> Vec<u128> { tree(&inv, "o", sort, Order::List).iter().map(|e| e.id.as_u128()).collect() };
        // "Cop" and "Neurolab" hold the letter, "Leather Jacket" in its
        // items' names; the newest outfit, empty, does not
        assert_eq!(found(by(SortBy::Newest)), [705, 704, 703]);
        assert_eq!(found(by(SortBy::Oldest)), [703, 704, 705]);
    }
}
