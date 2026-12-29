//! Where an inventory item's button finds its item when the bars may not
//! keep its asset's id (human request, 2026-12-03): the folders that lead
//! to the entry dragged, from the root of the inventory or of the Library,
//! and the entry's name. The saved interfaces are shared by the accounts of
//! the PC and exported to notecards, so the button of an item held without
//! full permissions names no asset at all: each account looks for an entry
//! of that name, in the folders of those names, in its own inventory, and
//! does with it what its own rights let it do. An account without such an
//! entry has a button with nothing to do (`Found::Missing`).
//!
//! The first folder, when it is a system folder of the agent's (Landmarks,
//! Settings…), is found again by its type: its name is the server's, not
//! the same on every account. Its name is kept beside, for what shows the
//! place. Homonyms are followed one after the other, the folders by their
//! id, and of several entries of the name the newest answers.
//!
//! The command of such a button is `item:<kind>:at-<tag>`, the tag made of
//! the place itself: one place has one button, as one asset has one, and a
//! file written by hand cannot give a button the place of another.

use super::{Kind, PREFIX, TRASH, What};
use crate::world::inventory::{FetchState, Folder, Inventory};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cell::RefCell;
use std::fmt::Write as _;
use uuid::Uuid;

/// What opens the tag of a place in a command, where an asset's button has
/// its id.
const MARK: &str = "at-";

/// The folders a place may name: deeper, an entry makes no button.
pub const MAX_DEPTH: usize = 32;

/// The folders one search may open: homonyms at several levels multiply.
const MAX_VISITS: usize = 256;

/// The longest name the inventory gives a folder or an item, with room to
/// spare for another grid's.
const MAX_NAME: usize = 255;

/// The root folder's type: no step of a place.
const ROOT: i32 = 8;

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Place {
    /// In the Library, not in the agent's own inventory.
    #[serde(skip_serializing_if = "is_false")]
    pub library: bool,
    /// The type of the first folder when it is a system folder of the
    /// agent's: found by it, whatever the account calls it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<i32>,
    /// The folders' names, from the root's child to the entry's own; none
    /// for an entry of the root itself.
    pub folders: Vec<String>,
    /// The entry's name.
    pub name: String,
}

fn named(text: &str) -> bool {
    !text.is_empty() && text.chars().count() <= MAX_NAME && !text.chars().any(char::is_control)
}

/// The command of the button that does `what` with the entry at `place`.
pub fn command(what: What, place: &Place) -> String {
    let mut hash = Sha256::new();
    hash.update(what.code().as_bytes());
    hash.update([0, u8::from(place.library)]);
    hash.update(place.system.unwrap_or(-1).to_le_bytes());
    for folder in &place.folders {
        // (no name holds a control character: 0 parts them)
        hash.update(folder.as_bytes());
        hash.update([0]);
    }
    hash.update([1]);
    hash.update(place.name.as_bytes());
    let mut command = format!("{PREFIX}{}:{MARK}", what.code());
    for byte in hash.finalize().iter().take(8) {
        // (writing to a String does not fail)
        let _ = write!(command, "{byte:02x}");
    }
    command
}

/// What the button of `command` does, when it names a place: the command as
/// `command` writes it, whose place the bars' settings keep.
pub fn what(command: &str) -> Option<What> {
    let (code, tag) = command.strip_prefix(PREFIX)?.split_once(':')?;
    let tag = tag.strip_prefix(MARK)?;
    let hex = |byte: u8| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte);
    (tag.len() == 16 && tag.bytes().all(hex)).then(|| What::from_code(code)).flatten()
}

/// Whether `place` is one a drop could have made, and `command` its own:
/// what a settings file or a notecard is asked before its buttons are kept.
pub fn valid(command: &str, place: &Place) -> bool {
    named(&place.name)
        && place.folders.len() <= MAX_DEPTH
        && place.folders.iter().all(|folder| named(folder))
        && place
            .system
            .is_none_or(|kind| kind >= 0 && kind != ROOT && kind != TRASH && !place.library && !place.folders.is_empty())
        && what(command).is_some_and(|what| self::command(what, place) == command)
}

/// The place of the inventory entry `id`, a link's own included: none for
/// an entry that hangs from neither root, or too deep.
pub fn of(inv: &Inventory, id: Uuid) -> Option<Place> {
    let item = inv.items.get(&id)?;
    let mut folders = Vec::new();
    let mut top: Option<&Folder> = None;
    let mut current = item.parent;
    let library = loop {
        if current.is_nil() {
            return None;
        }
        if current == inv.root {
            break false;
        }
        if current == inv.lib_root {
            break true;
        }
        let folder = inv.folders.get(&current)?;
        if folders.len() == MAX_DEPTH {
            return None;
        }
        folders.push(folder.info.name.clone());
        top = Some(folder);
        current = folder.info.parent;
    };
    folders.reverse();
    let system = top
        .filter(|folder| !library && folder.info.type_default >= 0 && folder.info.type_default != ROOT)
        .filter(|folder| inv.system_folder(folder.info.type_default) == Some(folder.info.id))
        .map(|folder| folder.info.type_default);
    let place = Place {
        library,
        system,
        folders,
        name: item.name.clone(),
    };
    (named(&place.name) && place.folders.iter().all(|folder| named(folder))).then_some(place)
}

/// What an account's inventory answers a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// The entry, and what its button does with it now.
    Item(Kind),
    /// Not found yet in a folder the inventory has not read.
    Loading,
    /// No such entry: the folders were read.
    Missing,
}

/// The entry of `place` in `inv` that does `what`: an item of that name, or
/// a link to one, in the folders of those names, out of the Trash.
pub fn find(inv: &Inventory, what: What, place: &Place) -> Found {
    let root = if place.library { inv.lib_root } else { inv.root };
    if root.is_nil() || !inv.folders.contains_key(&root) {
        // before the login's folders
        return Found::Loading;
    }
    let (start, steps) = match place.system {
        Some(kind) => match (inv.system_folder(kind), place.folders.split_first()) {
            (Some(folder), Some((_, rest))) => (folder, rest),
            _ => return Found::Missing,
        },
        None => (root, &place.folders[..]),
    };
    let mut visits = MAX_VISITS;
    walk(inv, what, start, steps, &place.name, &mut visits)
}

fn walk(inv: &Inventory, what: What, folder: Uuid, steps: &[String], name: &str, visits: &mut usize) -> Found {
    let Some(here) = inv.folders.get(&folder) else {
        return Found::Missing;
    };
    if *visits == 0 {
        return Found::Missing;
    }
    *visits -= 1;
    let Some((step, rest)) = steps.split_first() else {
        return entry(inv, what, here, name);
    };
    let mut next: Vec<Uuid> = here
        .children
        .iter()
        .copied()
        .filter(|id| inv.folders.get(id).is_some_and(|child| child.info.name == *step))
        .collect();
    next.sort_unstable();
    let mut found = Found::Missing;
    for id in next {
        match walk(inv, what, id, rest, name, visits) {
            Found::Item(kind) => return Found::Item(kind),
            Found::Loading => found = Found::Loading,
            Found::Missing => {}
        }
    }
    found
}

fn entry(inv: &Inventory, what: What, folder: &Folder, name: &str) -> Found {
    let newest = folder
        .items
        .iter()
        .filter_map(|id| inv.items.get(id))
        .filter(|entry| entry.name == name && !inv.in_folder_type(entry.id, TRASH))
        .filter_map(|entry| {
            let original = crate::world::inventory::actions::original(inv, entry.id)?;
            let kind = super::kind(inv.items.get(&original)?)?;
            (kind.what() == what && !inv.in_folder_type(original, TRASH)).then_some((entry.created_at, entry.id, kind))
        })
        .max_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
    match newest {
        Some((_, _, kind)) => Found::Item(kind),
        None if folder.state != FetchState::Fetched => Found::Loading,
        None => Found::Missing,
    }
}

/// The folder of `place` as the inventory windows write a path: the names
/// it was dropped with, the root's own for an entry of the root.
pub fn folder(place: &Place) -> String {
    let root = if place.library {
        aurora_i18n::tr!("common-library")
    } else {
        aurora_i18n::tr!("common-my-inventory")
    };
    if place.folders.is_empty() {
        return root.into();
    }
    let mut parts: Vec<&str> = Vec::with_capacity(place.folders.len() + 1);
    if place.library {
        parts.push(root);
    }
    parts.extend(place.folders.iter().map(String::as_str));
    parts.join(" / ")
}

thread_local! {
    /// The place of the entry a drag carries to the bars, with its command
    /// (`offer`).
    static OFFERED: RefCell<Option<(String, Place)>> = const { RefCell::new(None) };
}

/// The drag of an inventory entry offers the bars the button of `command`,
/// which finds its item at `place`: the drop that takes the button takes
/// the place with it (`super::reconcile`), on whatever path it lands.
pub fn offer(command: &str, place: Place) {
    OFFERED.with_borrow_mut(|offered| {
        if offered.as_ref().is_none_or(|(known, _)| known != command) {
            *offered = Some((command.to_owned(), place));
        }
    });
}

/// The place offered with the button of `command`, if it is the last one.
pub(super) fn offered(command: &str) -> Option<Place> {
    OFFERED.with_borrow(|offered| {
        offered
            .as_ref()
            .filter(|(known, _)| known == command)
            .map(|(_, place)| place.clone())
    })
}

#[cfg(test)]
mod tests;
