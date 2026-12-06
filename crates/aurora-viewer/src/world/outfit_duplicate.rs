//! "Duplicate outfit": a new outfit beside the first, holding copies of the
//! items the first one links to, so editing a copy leaves the original as
//! it was. Aurora's own: the Legacy Viewer's outfit copies
//! (`outfit_paste`, LLFolderBridge::pasteFromClipboard) link the same items.
//!
//!   Outfit A                 Outfit A copy
//!   ├── → Shirt ─┐           ├── Shirt      (a copy)
//!   ├── → Hair   │ copy      ├── Hair       (a copy)
//!   └── → Ring ──┘ no-copy   └── → Ring     (still a link)
//!
//! A no-copy item cannot be in two places: it stays linked.

use super::appearance::FT_OUTFIT;
use super::inventory::{FetchState, Inventory, actions as rules};
use aurora_net::inventory::operations::{CopyItem, Mutation, Operation};
use aurora_net::outfits::OutfitLink;
use uuid::Uuid;

/// Item links and folder links (LLAssetType::AT_LINK, AT_LINK_FOLDER).
const LINK: i32 = 24;
const FOLDER_LINK: i32 = 25;

/// What a duplicate sends, and what it does with the outfit's items.
#[derive(Debug)]
pub struct Duplicate {
    pub change: Mutation,
    /// Items copied into the new outfit.
    pub copied: usize,
    /// No-copy items: the new outfit links them instead.
    pub linked: usize,
}

/// Whether `outfit` is an outfit of the agent's that can be duplicated.
pub fn allowed(inv: &Inventory, outfit: Uuid) -> bool {
    let Some(folder) = inv.folders.get(&outfit) else {
        return false;
    };
    folder.info.type_default == FT_OUTFIT && !rules::library(inv, outfit) && rules::mutable(inv, folder.info.parent)
}

/// The duplicate of `outfit`, named `name`, next to it.
pub fn plan(inv: &Inventory, outfit: Uuid, name: &str) -> Result<Duplicate, String> {
    if !allowed(inv, outfit) {
        return Err(aurora_i18n::tr!("common-item-not-found").into());
    }
    let parent = inv.folders[&outfit].info.parent;
    let mut duplicate = Duplicate {
        change: Mutation {
            defer_folder_contents: true,
            refresh: vec![parent],
            ..Default::default()
        },
        copied: 0,
        linked: 0,
    };
    copy_folder(inv, outfit, parent, name, FT_OUTFIT, &mut duplicate)?;
    Ok(duplicate)
}

/// Copies the folder `id` into `to`, its links resolved to their items.
fn copy_folder(inv: &Inventory, id: Uuid, to: Uuid, name: &str, kind: i32, out: &mut Duplicate) -> Result<(), String> {
    let folder = &inv.folders[&id];
    if folder.state != FetchState::Fetched {
        return Err(aurora_i18n::tr!("world-inventory-actions-load-all-subfolders-before-copying-this-folder").into());
    }
    let new = Uuid::new_v4();
    out.change.operations.push(Operation::Folder {
        id: new,
        parent: to,
        name: name.into(),
        type_default: kind,
    });
    out.change.refresh.push(new);

    for item in &folder.items {
        copy_item(inv, *item, new, out)?;
    }

    // An outfit rarely has subfolders; they come as plain folders.
    for child in &folder.children {
        let Some(sub) = inv.folders.get(child) else {
            continue;
        };
        copy_folder(inv, *child, new, &sub.info.name.clone(), -1, out)?;
    }
    Ok(())
}

/// One entry of the outfit: a copy of what it is or links to, or a link
/// when that cannot be copied.
fn copy_item(inv: &Inventory, id: Uuid, to: Uuid, out: &mut Duplicate) -> Result<(), String> {
    let Some(entry) = inv.items.get(&id) else {
        return Err(aurora_i18n::tr!("common-item-not-found").into());
    };
    let target = rules::original(inv, id).ok_or(aurora_i18n::tr!("common-the-link-is-broken"))?;

    // A folder link (Firestorm's outfit folder link) stays a link.
    if entry.asset_type == FOLDER_LINK {
        link(entry, target, to, true, out);
        return Ok(());
    }
    let Some(item) = inv.items.get(&target) else {
        return Err(aurora_i18n::tr!("common-the-link-is-broken").into());
    };
    let library = rules::library(inv, target);
    if rules::held(inv, item) & rules::COPY == 0 && !library {
        link(entry, target, to, false, out);
        out.linked += 1;
        return Ok(());
    }

    // A link's own name is the one the outfit shows.
    let renamed = entry.asset_type == LINK && entry.name != item.name;
    out.change.copies.push(CopyItem {
        item: target,
        owner: if library { inv.lib_owner } else { item.owner },
        parent: to,
        name: if renamed { entry.name.clone() } else { String::new() },
    });
    out.copied += 1;
    Ok(())
}

fn link(entry: &aurora_net::inventory::InvItem, target: Uuid, to: Uuid, folder: bool, out: &mut Duplicate) {
    out.change.operations.push(Operation::Links {
        parent: to,
        links: vec![OutfitLink {
            target,
            name: entry.name.clone(),
            desc: entry.desc.clone(),
            folder,
            inv_type: entry.inv_type,
        }],
    });
}

/// The duplicate's name: "<outfit> copy", or the default outfit name when
/// the outfit's name cannot take it.
pub fn name(outfit: &str) -> String {
    use crate::text_validation::Policy;
    let suggested = aurora_i18n::tr!("inventory-duplicate-outfit-name", name = outfit.to_string());
    if Policy::PrintableNoPipe.accepts(&suggested) && !outfit.trim().is_empty() {
        return suggested.to_string();
    }
    crate::text_validation::default_name("inventory-new-outfit").into()
}

#[cfg(test)]
#[path = "outfit_duplicate_tests.rs"]
mod tests;
