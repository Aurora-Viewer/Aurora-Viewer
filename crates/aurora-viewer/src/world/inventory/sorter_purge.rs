//! Empty in small steps: Pre-Trash or the Trash deleted for good in small
//! pieces, for a folder so large that one purge is refused (HTTP 403 on a
//! huge Trash). Aurora's own: Firestorm's Empty Trash
//! (LLInventoryModel::emptyFolderType, one PurgeDescendents) is left as it
//! is.
//!
//! The pieces go deepest first: a subfolder small enough is deleted whole,
//! a larger one is emptied (its folders, then its items a few at a time)
//! before it is deleted itself, then the folder's own items. A piece the
//! server refuses is split smaller ([`split_piece`]), down to one item.

use super::{FetchState, Inventory, Preferences, actions};
use std::collections::HashSet;
use uuid::Uuid;

/// The entries (folders and items, at any depth) a folder may hold to be
/// deleted in one request.
pub const PURGE_FOLDER: usize = 200;
/// The items deleted in one piece.
pub const PURGE_ITEMS: usize = 20;

/// One request's worth of a purge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    /// A folder deleted whole, with all it holds.
    Folder(Uuid),
    /// A folder deleted once its contents went piece by piece: never split
    /// again (a folder the server keeps refusing is counted as failed, not
    /// asked for in a loop).
    Emptied(Uuid),
    /// Items deleted one by one, in one request.
    Items(Vec<Uuid>),
}

impl Piece {
    /// The entries it removes, as the inventory holds them now.
    pub fn entries(&self, inv: &Inventory) -> usize {
        match self {
            Piece::Folder(id) => 1 + entries_below(inv, *id),
            // (its contents went, and were counted, piece by piece)
            Piece::Emptied(_) => 1,
            Piece::Items(ids) => ids.len(),
        }
    }

    /// Its first entry: how its request is known again.
    pub fn first(&self) -> Option<Uuid> {
        match self {
            Piece::Folder(id) | Piece::Emptied(id) => Some(*id),
            Piece::Items(ids) => ids.first().copied(),
        }
    }
}

/// The folders and items below `folder`, at any depth.
pub fn entries_below(inv: &Inventory, folder: Uuid) -> usize {
    let mut count = 0;
    let mut stack = vec![folder];
    let mut seen = HashSet::new();
    while let Some(id) = stack.pop() {
        let Some(f) = inv.folders.get(&id).filter(|_| seen.insert(id)) else {
            continue;
        };
        count += f.items.len() + f.children.len();
        stack.extend(f.children.iter().copied());
    }
    count
}

/// What a purge leaves in place whatever its size: the folders the user
/// locked and, in Pre-Trash, those they excluded or listed as their own
/// since, and the typed ones (an outfit dragged there). "Pre-Trash to Trash"
/// skips the same ones: what cannot be undone is never looser than what can.
/// The Trash's typed folders do go (a deleted outfit keeps its type).
#[derive(Debug, Default, Clone)]
pub struct Held {
    ids: HashSet<Uuid>,
    typed: bool,
}

impl Held {
    pub fn of(inv: &Inventory, folder: Uuid, prefs: &Preferences, protected: &HashSet<Uuid>) -> Self {
        let mut ids = protected.clone();
        let trash = actions::system(inv, 14) == Some(folder);
        if !trash {
            ids.extend(prefs.excluded.iter().chain(&prefs.own));
        }
        Self { ids, typed: !trash }
    }

    /// The folder or item `id` itself is left in place.
    fn holds(&self, inv: &Inventory, id: Uuid) -> bool {
        self.ids.contains(&id) || self.typed && inv.folders.get(&id).is_some_and(|f| f.info.type_default != -1)
    }

    /// `id`, or a folder above it below `root`, is left in place; the
    /// emptied folder itself counts only when the user locked it.
    pub fn keeps(&self, inv: &Inventory, id: Uuid, root: Uuid) -> bool {
        actions::ancestors(inv, id).take_while(|a| *a != root).any(|a| self.holds(inv, a)) || self.ids.contains(&root)
    }
}

/// A folder not read with all it holds: failed, over the server's limit,
/// or not loaded. What it holds was never seen, so it is never deleted.
pub fn blind(inv: &Inventory, id: Uuid) -> bool {
    inv.too_big.contains(&id) || inv.folders.get(&id).is_none_or(|f| f.state != FetchState::Fetched)
}

/// A blind folder, or an entry left in place ([`Held`]), at any depth below
/// `folder`, or the folder itself: it is never deleted whole (the unseen or
/// the kept would go with it).
pub fn holds_kept(inv: &Inventory, held: &Held, folder: Uuid) -> bool {
    let mut stack = vec![folder];
    let mut seen = HashSet::new();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        if blind(inv, id) || held.holds(inv, id) {
            return true;
        }
        if let Some(f) = inv.folders.get(&id) {
            if f.items.iter().any(|item| held.ids.contains(item)) {
                return true;
            }
            stack.extend(f.children.iter().copied());
        }
    }
    false
}

/// The entries a purge of `folder` would delete: what its pieces hold,
/// never what a folder never read, or one left in place, keeps.
pub fn deletable(inv: &Inventory, held: &Held, folder: Uuid) -> usize {
    purge_pieces(inv, held, folder).iter().map(|p| p.entries(inv)).sum()
}

/// The pieces that empty `folder` (Pre-Trash or the Trash), never the
/// folder itself: its subfolders deepest first, then its own items.
pub fn purge_pieces(inv: &Inventory, held: &Held, folder: Uuid) -> Vec<Piece> {
    let mut out = Vec::new();
    let Some(f) = inv.folders.get(&folder).filter(|_| !held.ids.contains(&folder)) else {
        return out;
    };
    for child in &f.children {
        pieces_of(inv, held, *child, &mut out);
    }
    let items: Vec<Uuid> = f.items.iter().copied().filter(|item| !held.ids.contains(item)).collect();
    for chunk in items.chunks(PURGE_ITEMS) {
        out.push(Piece::Items(chunk.to_vec()));
    }
    out
}

fn pieces_of(inv: &Inventory, held: &Held, id: Uuid, out: &mut Vec<Piece>) {
    // (a folder never read is left, with what holds it: only what was seen
    // is deleted)
    if blind(inv, id) || held.holds(inv, id) {
        return;
    }
    let Some(f) = inv.folders.get(&id) else { return };
    let kept_below = holds_kept(inv, held, id);
    if !kept_below && entries_below(inv, id) <= PURGE_FOLDER {
        out.push(Piece::Folder(id));
        return;
    }
    for child in &f.children {
        pieces_of(inv, held, *child, out);
    }
    let items: Vec<Uuid> = f.items.iter().copied().filter(|item| !held.ids.contains(item)).collect();
    for chunk in items.chunks(PURGE_ITEMS) {
        out.push(Piece::Items(chunk.to_vec()));
    }
    // (empty by now, unless it holds something left in place)
    if !kept_below {
        out.push(Piece::Emptied(id));
    }
}

/// A refused piece in smaller ones: a folder's own folders and its items a
/// few at a time, then the folder; items in halves. None when it cannot be
/// smaller (one item, an empty folder): it is counted as failed.
pub fn split_piece(inv: &Inventory, piece: &Piece) -> Option<Vec<Piece>> {
    match piece {
        // (a folder not read now is never split into its cached items)
        Piece::Folder(id) if blind(inv, *id) => None,
        Piece::Folder(id) => {
            let f = inv.folders.get(id)?;
            if f.children.is_empty() && f.items.is_empty() {
                return None;
            }
            let mut out: Vec<Piece> = f.children.iter().map(|c| Piece::Folder(*c)).collect();
            out.extend(f.items.chunks(5).map(|c| Piece::Items(c.to_vec())));
            out.push(Piece::Emptied(*id));
            Some(out)
        }
        Piece::Items(ids) if ids.len() > 1 => {
            let (a, b) = ids.split_at(ids.len() / 2);
            Some(vec![Piece::Items(a.to_vec()), Piece::Items(b.to_vec())])
        }
        Piece::Items(_) | Piece::Emptied(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::inventory::{FetchState, Folder};
    use aurora_net::inventory::{InvFolder, InvItem};

    fn id(n: u128) -> Uuid {
        Uuid::from_u128(n)
    }

    fn add_folder(inv: &mut Inventory, at: u128, parent: u128) {
        inv.folders.insert(
            id(at),
            Folder {
                info: InvFolder {
                    id: id(at),
                    parent: id(parent),
                    type_default: if at == 1 { 14 } else { -1 },
                    ..Default::default()
                },
                children: Vec::new(),
                items: Vec::new(),
                state: FetchState::Fetched,
                library: false,
            },
        );
        if let Some(p) = inv.folders.get_mut(&id(parent)) {
            p.children.push(id(at));
        }
    }

    fn add_items(inv: &mut Inventory, parent: u128, from: u128, count: u128) {
        inv.add_items(
            (from..from + count)
                .map(|n| InvItem {
                    id: id(n),
                    parent: id(parent),
                    name: format!("Item {n}"),
                    asset_type: 6,
                    inv_type: 6,
                    ..Default::default()
                })
                .collect(),
        );
    }

    /// A huge Trash goes deepest first: small folders whole, a large one
    /// emptied before it goes, then the loose items a few at a time; a
    /// refused piece is split down to one item.
    #[test]
    fn a_huge_trash_is_emptied_in_small_pieces_deepest_first() {
        let mut inv = Inventory::default();
        add_folder(&mut inv, 1, 0);
        // a small folder, a large one holding a small one, loose items
        add_folder(&mut inv, 10, 1);
        add_items(&mut inv, 10, 1_000, 5);
        add_folder(&mut inv, 20, 1);
        add_folder(&mut inv, 21, 20);
        add_items(&mut inv, 21, 2_000, 10);
        add_items(&mut inv, 20, 3_000, 250);
        add_items(&mut inv, 1, 4_000, 45);
        let pieces = purge_pieces(&inv, &Held::default(), id(1));
        assert_eq!(pieces[0], Piece::Folder(id(10)), "a small folder whole");
        assert_eq!(pieces[1], Piece::Folder(id(21)), "the large folder's small one first");
        let big = pieces
            .iter()
            .position(|p| *p == Piece::Emptied(id(20)))
            .expect("the large folder, once empty");
        assert!(
            pieces[2..big]
                .iter()
                .all(|p| matches!(p, Piece::Items(v) if v.len() <= PURGE_ITEMS)),
            "its items a few at a time before it"
        );
        let loose: usize = pieces[big + 1..]
            .iter()
            .map(|p| match p {
                Piece::Items(v) => v.len(),
                Piece::Folder(_) | Piece::Emptied(_) => 0,
            })
            .sum();
        assert_eq!(loose, 45, "then the loose items");
        assert!(!pieces.contains(&Piece::Folder(id(1))), "never the Trash itself");
        // refused: smaller, down to one item
        let parts = split_piece(&inv, &Piece::Folder(id(10))).expect("splits");
        assert_eq!(parts.last(), Some(&Piece::Emptied(id(10))));
        assert!(split_piece(&inv, &Piece::Emptied(id(10))).is_none(), "split once, never in a loop");
        let halves = split_piece(&inv, &Piece::Items(vec![id(1), id(2), id(3)])).expect("halves");
        assert_eq!(halves.len(), 2);
        assert!(split_piece(&inv, &Piece::Items(vec![id(1)])).is_none());
        // a subfolder never read: neither it nor what holds it goes whole
        add_folder(&mut inv, 30, 1);
        add_folder(&mut inv, 31, 30);
        add_items(&mut inv, 30, 5_000, 3);
        inv.folders.get_mut(&id(31)).expect("folder").state = FetchState::Failed;
        let pieces = purge_pieces(&inv, &Held::default(), id(1));
        assert!(
            !pieces
                .iter()
                .any(|p| matches!(p, Piece::Folder(f) | Piece::Emptied(f) if *f == id(30) || *f == id(31)))
        );
        assert!(
            pieces.iter().any(|p| matches!(p, Piece::Items(v) if v.contains(&id(5_000)))),
            "what was seen goes"
        );
    }
    /// What the user locked, or in Pre-Trash excluded, listed as their own
    /// or typed, is left with what holds it; its neighbours go. The Trash
    /// keeps only the locked ones: a deleted outfit goes.
    #[test]
    fn what_is_locked_or_excluded_since_is_never_purged() {
        let mut inv = Inventory {
            root: id(9),
            ..Default::default()
        };
        for (at, parent) in [(9, 0), (1, 9), (2, 9)] {
            add_folder(&mut inv, at, parent);
        }
        for root in [1u128, 2] {
            let n = root * 100;
            for at in [n, n + 1, n + 2, n + 4] {
                add_folder(&mut inv, at, root);
                add_items(&mut inv, at, at * 100, 2);
            }
            // locked below an ordinary folder
            add_folder(&mut inv, n + 3, n + 4);
            inv.folders.get_mut(&id(n + 2)).expect("outfit").info.type_default = 47;
        }
        let prefs = Preferences {
            excluded: vec![id(101), id(201)],
            ..Default::default()
        };
        let locked: HashSet<Uuid> = [id(103), id(203)].into();
        let whole = |root: u128| {
            let held = Held::of(&inv, id(root), &prefs, &locked);
            assert!(held.keeps(&inv, id(root * 100 + 3), id(root)));
            assert!(!held.keeps(&inv, id(root * 100), id(root)));
            assert!(holds_kept(&inv, &held, id(root * 100 + 4)));
            let pieces = purge_pieces(&inv, &held, id(root));
            assert!(
                pieces.contains(&Piece::Items(vec![id((root * 100 + 4) * 100), id((root * 100 + 4) * 100 + 1)])),
                "the items beside a locked folder go"
            );
            pieces
                .into_iter()
                .filter(|p| matches!(p, Piece::Folder(_) | Piece::Emptied(_)))
                .collect::<Vec<_>>()
        };
        assert_eq!(whole(1), [100, 101, 102].map(|n| Piece::Folder(id(n))), "the Trash");
        assert_eq!(whole(2), [Piece::Folder(id(200))], "Pre-Trash");
    }
}
