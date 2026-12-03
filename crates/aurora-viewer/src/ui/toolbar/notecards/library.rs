// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llinventorymodel.cpp, newview/llinventorymodel.h,
//   newview/llpreview.cpp, newview/llpreview.h, newview/llpreviewnotecard.cpp,
//   newview/llpreviewnotecard.h
//     Copyright (C) 2010-2014, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! The inventory folder "Export to notecard" writes to, and the one-time
//! reading of an account's notecards reads (`migration`): the saved
//! interfaces themselves are the PC's list (`saved::Library`).
//! The named inventory path is resolved only after its parents are fetched.
//! Folder creation uses LLInventoryModel::createNewCategory
//! (indra/newview/llinventorymodel.cpp) through the shared
//! inventory mutation service; dependent uploads wait for its acknowledgement.
use crate::world::inventory::{FetchState, Inventory, actions};
use aurora_net::inventory::operations::{Mutation, Operation};
use uuid::Uuid;

pub(super) const BRAND: &str = "#Aurora";
pub(super) const FOLDER: &str = "Aurora Interfaces";

pub(super) enum Path {
    Ready(Uuid),
    Loading,
    Missing { parent: Uuid, brand: bool },
}

/// The folder's path, as the inventory shows it.
pub(super) fn path() -> String {
    format!("{BRAND}/{FOLDER}")
}

pub(super) fn unavailable() -> String {
    aurora_i18n::tr!("toolbar-notecard-folder-error").into()
}

pub(super) fn resolve(inv: &mut Inventory) -> Result<Path, String> {
    if inv.root.is_nil() {
        return Err(unavailable());
    }
    let mut parent = inv.root;
    for (index, name) in [BRAND, FOLDER].into_iter().enumerate() {
        if !ready(inv, parent)? {
            return Ok(Path::Loading);
        }
        let next = child(inv, parent, name);
        let Some(next) = next else {
            return Ok(Path::Missing { parent, brand: index == 0 });
        };
        if !actions::destination(inv, next) {
            return Err(unavailable());
        }
        parent = next;
    }
    Ok(if ready(inv, parent)? { Path::Ready(parent) } else { Path::Loading })
}

fn child(inv: &Inventory, parent: Uuid, name: &str) -> Option<Uuid> {
    inv.folders
        .get(&parent)?
        .children
        .iter()
        .copied()
        .filter(|id| {
            inv.folders
                .get(id)
                .is_some_and(|child| !child.library && child.info.parent == parent && child.info.name == name)
        })
        .min()
}

fn ready(inv: &mut Inventory, folder: Uuid) -> Result<bool, String> {
    if !actions::destination(inv, folder) {
        return Err(unavailable());
    }
    if inv.held.is_some() {
        inv.request(folder);
        return Ok(false);
    }
    match inv.folders.get(&folder).map(|folder| folder.state) {
        Some(FetchState::Fetched) => Ok(true),
        Some(FetchState::Failed) | None => Err(unavailable()),
        _ => {
            inv.request(folder);
            Ok(false)
        }
    }
}

pub(super) fn retry(inv: &mut Inventory) {
    let mut parent = inv.root;
    let mut names = [BRAND, FOLDER].into_iter();
    loop {
        if inv.folders.get(&parent).is_some_and(|folder| folder.state == FetchState::Failed) {
            inv.request(parent);
        }
        let Some(name) = names.next() else { break };
        let next = child(inv, parent, name);
        let Some(next) = next else { break };
        parent = next;
    }
}

pub(super) fn create(parent: Uuid, brand: bool) -> Mutation {
    let mut change = Mutation::default();
    change.refresh.push(parent);
    let mut parent = parent;
    for name in [BRAND, FOLDER].into_iter().skip(usize::from(!brand)) {
        let id = Uuid::new_v4();
        change.operations.push(Operation::Folder {
            id,
            parent,
            name: name.into(),
            type_default: -1,
        });
        change.refresh.push(id);
        parent = id;
    }
    change
}

/// A notecard of the folder.
pub(super) struct Entry {
    pub id: Uuid,
    pub name: String,
    pub writable: bool,
    pub asset: Uuid,
}

/// The notecards of the folder, read again when the inventory changes.
#[derive(Default)]
pub(super) struct Catalog {
    pub entries: Vec<Entry>,
    generation: Option<u64>,
    folder: Option<Uuid>,
}

impl Catalog {
    pub fn sync(&mut self, inv: &Inventory, folder: Uuid) {
        if self.generation == Some(inv.generation) && self.folder == Some(folder) {
            return;
        }
        self.generation = Some(inv.generation);
        self.folder = Some(folder);
        self.entries = notecards(inv, folder)
            .map(|item| Entry {
                id: item.id,
                name: item.name.clone(),
                writable: replaceable(inv, item.id, item.parent, item.asset_id),
                asset: item.asset_id,
            })
            .collect();
    }

    /// The notecard an export under `name` replaces: the only one of that
    /// name, when it may be changed. `Ok(None)` writes a new one; two of
    /// that name, or one that cannot be changed, refuse the export rather
    /// than add a third or guess which one is meant.
    pub fn target(&self, name: &str) -> Result<Option<&Entry>, String> {
        let mut matches = self.entries.iter().filter(|entry| entry.name == name);
        let first = matches.next();
        if matches.next().is_some() || first.is_some_and(|entry| !entry.writable) {
            return Err(aurora_i18n::tr!("toolbar-export-unavailable", name = name, folder = path()));
        }
        Ok(first)
    }
}

/// The notecards directly in `folder`.
pub(super) fn notecards(inv: &Inventory, folder: Uuid) -> impl Iterator<Item = &aurora_net::inventory::InvItem> {
    inv.folders
        .get(&folder)
        .into_iter()
        .flat_map(|folder| &folder.items)
        .filter_map(|id| inv.items.get(id))
        .filter(move |item| item.parent == folder && item.asset_type == 7)
}

// LLPreview::canModify and LLPreviewNotecard::saveIfNeeded (indra/newview/
// llpreview.cpp, llpreviewnotecard.cpp). Reuse COPY/MODIFY and Library checks;
// no elevated god permissions, and only a live item in the dedicated folder.
pub(super) fn replaceable(inv: &Inventory, item: Uuid, parent: Uuid, asset: Uuid) -> bool {
    super::context_notecards::available(inv, item).is_some_and(|item| item.parent == parent && item.asset_id == asset)
        && crate::world::inventory::preview::can_edit(inv, item, 0)
}
