// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   newview/llpanelmaininventory.cpp, newview/llpanelmaininventory.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Where the explorer is, as Windows Explorer's address bar and Dolphin's
//! location bar show it: the folders from the top down, each a link back
//! to it and a place to drop cargo into; the chevron after a folder lists
//! its subfolders to go into; a click in the empty part of the bar (or
//! Ctrl+L, Alt+D) turns it into a path to type, completed from the
//! folders' names. Aurora difference: the Legacy Viewer's single folder
//! mode shows the folder's path as plain text (LLPanelMainInventory::
//! updateNavButtons, `path_text`).
//!
//! A path is the folders' names joined by `/`, the root written `~` as a
//! home folder (`~/Clothing/Shirts`; the root's translated name is read
//! too). A name may hold a `/` itself: the path is read from the top, each
//! level taking the longest name that fits (`resolve`).

use super::super::shortcuts::{self, Command};
use super::super::*;
use crate::ui::{menu, sheet, widgets};
use egui::{Sense, Vec2};

/// What separates two folders in a typed path.
pub(crate) const SEPARATOR: char = '/';
/// The inventory's root in a path, as a home folder on Linux and macOS:
/// `~/Clothing/Shirts`. It reads the same in every language, where the
/// root's name is translated ("My inventory", "Mon inventaire").
pub(crate) const HOME: &str = "~";
/// The most completions listed under a typed path.
const COMPLETIONS: usize = 10;
/// The most folders a typed path's complete part is read as, for its
/// completions.
const MAX_PARENTS: usize = 4;
/// The last levels the bar keeps in sight; the others go under "…".
const LEVELS: usize = 4;

/// The bar while a path is typed in it.
#[derive(Debug, Default)]
pub(crate) struct PathEdit {
    pub text: String,
    /// The folder chosen with the arrows, if any. Kept by id, not by row:
    /// a model update can move another folder into that row before Tab or
    /// Enter, and a folder no longer offered needs a fresh choice.
    pick: Option<Uuid>,
    /// The folder chosen with the arrows left the list: the next Tab or
    /// Enter waits for a fresh choice instead of taking the row there now.
    pick_gone: bool,
    /// A slash inside a name can make the completed text ambiguous.
    completed: Option<Uuid>,
    /// The text Tab wrote and the folder it chose: while the text still
    /// starts with it, completions and Enter read the rest from that
    /// folder, not from the text again.
    anchor: Option<(String, Uuid)>,
    /// What Tab wrote for a folder that went out of reach since: while the
    /// text still starts with it, the path leads nowhere (it must not be
    /// read again as a whole, where it could name another folder).
    expired: Option<String>,
    focus: bool,
    /// The typed path leads nowhere (shown until the text changes).
    missing: bool,
}

impl PathEdit {
    fn complete(&mut self, inv: &Inventory, base: Uuid, folder: Uuid) {
        self.text = format!("{}{SEPARATOR}", path_text(inv, base, folder));
        self.completed = Some(folder);
        self.anchor = Some((self.text.clone(), folder));
        self.expired = None;
        self.pick = None;
        self.pick_gone = false;
        self.focus = true;
        self.missing = false;
    }

    /// The folder Tab chose and the text typed after it, while the text
    /// still starts with what Tab wrote and the folder is still in reach.
    fn anchored(&self, inv: &Inventory, base: Uuid) -> Option<(Uuid, &str)> {
        let (prefix, folder) = self.anchor.as_ref()?;
        let rest = self.text.strip_prefix(prefix.as_str())?;
        (!chain(inv, base, *folder).is_empty()).then_some((*folder, rest))
    }

    /// An anchor that no longer holds (its folder moved out of reach)
    /// takes the keyboard's row with it: that row was in the anchor's list.
    fn drop_stale_anchor(&mut self, inv: &Inventory, base: Uuid) {
        if self.anchor.is_some() && self.anchored(inv, base).is_none() {
            if let Some((prefix, _)) = self.anchor.take()
                && self.text.starts_with(prefix.as_str())
            {
                self.expired = Some(prefix);
            }
            self.pick = None;
        }
        if self.expired.as_ref().is_some_and(|prefix| !self.text.starts_with(prefix.as_str())) {
            self.expired = None;
        }
    }

    /// The text still starts with what Tab wrote for a folder now out of reach.
    fn expired(&self) -> bool {
        self.expired.is_some()
    }

    pub(crate) fn new(text: String) -> Self {
        Self {
            text,
            pick: None,
            pick_gone: false,
            completed: None,
            anchor: None,
            expired: None,
            focus: true,
            missing: false,
        }
    }
}

/// The top a path from `base` may start at: `base` itself, or the Library
/// beside the inventory's root.
fn tops(inv: &Inventory, base: Uuid) -> impl Iterator<Item = Uuid> {
    [Some(base), (base == inv.root && !inv.lib_root.is_nil()).then_some(inv.lib_root)]
        .into_iter()
        .flatten()
}

/// The folders from `base` (or the Library, from the root) down to
/// `folder`, the top first; empty when `folder` is under neither.
pub(crate) fn chain(inv: &Inventory, base: Uuid, folder: Uuid) -> Vec<Uuid> {
    let mut path = Vec::new();
    let mut id = folder;
    let mut seen = HashSet::new();
    while seen.insert(id) && inv.folders.contains_key(&id) {
        path.push(id);
        if id == base || id == inv.root || id == inv.lib_root {
            break;
        }
        match rules::parent(inv, id) {
            Some(parent) => id = parent,
            None => break,
        }
    }
    if !path.last().is_some_and(|top| tops(inv, base).any(|t| t == *top)) {
        return Vec::new();
    }
    path.reverse();
    path
}

/// Reusable path text uses stored names for newly localized folders.
pub(crate) fn path_text(inv: &Inventory, base: Uuid, folder: Uuid) -> String {
    path_text_with(inv, base, folder, folder_name)
}

/// Whether `folder` has a path from `base` at all (it lies inside it).
pub(crate) fn has_path(inv: &Inventory, base: Uuid, folder: Uuid) -> bool {
    !chain(inv, base, folder).is_empty()
}

fn path_text_with(inv: &Inventory, base: Uuid, folder: Uuid, display_name: impl Fn(&Inventory, Uuid) -> String) -> String {
    let path = chain(inv, base, folder);
    let names: Vec<String> = path
        .iter()
        .map(|id| {
            if *id == inv.root {
                HOME.to_owned()
            } else {
                path_component(inv, *id)
            }
        })
        .collect();
    let join = |names: &[String]| names.join(&SEPARATOR.to_string());
    let text = join(&names);
    if path.is_empty() || opens(inv, base, &text, &display_name) == Some(folder) {
        return text;
    }
    // A stored name can also begin a longer literal name (`Clothing` and a
    // root folder named `Clothing/Shirts`) or be shared by a sibling (Enter
    // then shows both). Spell translated levels as they are shown instead:
    // one level first, from the top down, then two and more together, over
    // the first few translated levels only. With none that leads back here,
    // the stored names stay.
    const MAX_SPELLED_LEVELS: usize = 4;
    let shown: Vec<(usize, String)> = path
        .iter()
        .enumerate()
        .filter(|(_, id)| **id != inv.root)
        .map(|(n, id)| (n, display_name(inv, *id)))
        .filter(|(n, label)| *label != names[*n])
        .take(MAX_SPELLED_LEVELS)
        .collect();
    let mut sets: Vec<u32> = (1..1u32 << shown.len()).collect();
    sets.sort_by_key(|set| set.count_ones());
    for set in sets {
        let mut spelled = names.clone();
        for (bit, (n, label)) in shown.iter().enumerate() {
            if set & (1 << bit) != 0 {
                spelled[*n] = label.clone();
            }
        }
        let candidate = join(&spelled);
        if opens(inv, base, &candidate, &display_name) == Some(folder) {
            return candidate;
        }
    }
    text
}

/// Copy Path's text, only when Enter opens `folder` with it: with no
/// spelling that leads back here (literal folders named like the whole
/// path), nothing is copied rather than a path to another folder.
pub(crate) fn copied_path(inv: &Inventory, base: Uuid, folder: Uuid) -> Option<String> {
    // the menus that offer it ask every frame while open: the answer holds
    // until the inventory (or the one a relog brings) or the language
    // changes
    thread_local! {
        static LAST: std::cell::RefCell<Option<CopiedPath>> = const { std::cell::RefCell::new(None) };
    }
    let key = (inv.instance, inv.generation, aurora_i18n::language(), base, folder);
    LAST.with(|last| {
        if let Some((known, text)) = &*last.borrow()
            && *known == key
        {
            return text.clone();
        }
        let text = copied_path_with(inv, base, folder, folder_name);
        *last.borrow_mut() = Some((key, text.clone()));
        text
    })
}

/// A Copy Path answer and what it was worked out for.
type CopiedPath = ((crate::world::inventory::Instance, u64, &'static str, Uuid, Uuid), Option<String>);

fn copied_path_with(inv: &Inventory, base: Uuid, folder: Uuid, display_name: impl Fn(&Inventory, Uuid) -> String) -> Option<String> {
    let text = path_text_with(inv, base, folder, &display_name);
    let matched = resolve_match(inv, base, &text, &display_name)?;
    if matched.folder == folder {
        return Some(text);
    }
    // folders of the same name in one place (two `Shirts`): Enter lists
    // them all, this one with them, as it does for the stored name
    let (parent, name) = duplicates(inv, matched, &display_name)?;
    // the same names `duplicates` compared, so this folder is in Enter's list
    let own = if matched.primary {
        path_component(inv, folder)
    } else {
        display_name(inv, folder)
    };
    let namesake = rules::parent(inv, folder) == Some(parent) && own.to_lowercase() == name.to_lowercase();
    namesake.then_some(text)
}

/// The folder Enter opens at once for a typed `text`: none when the text
/// leads nowhere or to folders of the same name (Enter then lists them).
fn opens(inv: &Inventory, base: Uuid, text: &str, display_name: impl Fn(&Inventory, Uuid) -> String) -> Option<Uuid> {
    let matched = resolve_match(inv, base, text, &display_name)?;
    duplicates(inv, matched, &display_name).is_none().then_some(matched.folder)
}

/// Keep the path spelling separate from resident-controlled label text.
fn path_detail(inv: &Inventory, id: Uuid, label: &str) -> String {
    let component = path_component(inv, id);
    if component == label { String::new() } else { component }
}

/// The subfolders of `folder` in natural order of their names.
pub(crate) fn subfolders(inv: &Inventory, folder: Uuid) -> Vec<(Uuid, String)> {
    subfolders_with(inv, folder, folder_name)
}

fn subfolders_with(inv: &Inventory, folder: Uuid, display_name: impl Fn(&Inventory, Uuid) -> String) -> Vec<(Uuid, String)> {
    let mut list: Vec<(Uuid, String)> = inv
        .folders
        .get(&folder)
        .map(|f| f.children.as_slice())
        .unwrap_or_default()
        .iter()
        .filter(|id| inv.folders.contains_key(id))
        .map(|id| (*id, display_name(inv, *id)))
        .collect();
    list.sort_by_cached_key(|(_, name)| crate::natural_order::key(name));
    list
}

/// Strip a complete leading path component, ignoring case.
fn strip_name<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let at = if text
        .get(..name.len())
        .is_some_and(|head| head.to_lowercase() == name.to_lowercase())
    {
        name.len()
    } else if text.is_ascii() && name.is_ascii() {
        return None;
    } else {
        // a lowercase form can be longer or shorter than the name (`İx`
        // typed as `i̇x`): find where it ends on a character boundary,
        // stopping once the typed part is longer
        let target = name.to_lowercase();
        let mut ends = text.char_indices().map(|(at, _)| at).skip(1).chain(std::iter::once(text.len()));
        loop {
            let at = ends.next()?;
            let head = text[..at].to_lowercase();
            if head == target {
                break at;
            }
            if head.len() > target.len() {
                return None;
            }
        }
    };
    let after = &text[at..];
    (after.is_empty() || after.starts_with(SEPARATOR)).then_some(after)
}

/// The folder a typed path names, read from `base` (its own name may lead
/// the path or not; a leading `/` is the top). Case does not count. None
/// when a level is not found.
#[cfg(test)]
fn resolve(inv: &Inventory, base: Uuid, text: &str) -> Option<Uuid> {
    resolve_with(inv, base, text, folder_name)
}

#[cfg(test)]
fn resolve_with(inv: &Inventory, base: Uuid, text: &str, display_name: impl Fn(&Inventory, Uuid) -> String) -> Option<Uuid> {
    resolve_match(inv, base, text, display_name).map(|matched| matched.folder)
}

#[derive(Clone, Copy)]
struct PathMatch {
    folder: Uuid,
    /// The final component matched the name used in the child's reusable path.
    primary: bool,
    /// The folder was reached by a typed name, not as the start itself
    /// (only those can have siblings of the same name in the path's reach).
    named: bool,
}

fn accepts_stored_top(inv: &Inventory, top: Uuid) -> bool {
    top != inv.root && !uses_existing_path_label(inv, top)
}

fn top_suffix<'a>(inv: &Inventory, top: Uuid, text: &'a str, display_name: impl Fn(&Inventory, Uuid) -> String) -> Option<&'a str> {
    // Only newly localized folders need a second spelling at the top.
    // The inbox keeps its existing display label as its only top prefix.
    strip_name(text, &display_name(inv, top)).or_else(|| {
        if accepts_stored_top(inv, top) {
            strip_name(text, &rules::name(inv, top))
        } else {
            None
        }
    })
}

// A newly accepted top alias cannot preempt a relative path that already
// worked. The top's reusable name keeps its explicit-prefix precedence.
fn prefers_relative_path(inv: &Inventory, top: Uuid, text: &str) -> bool {
    accepts_stored_top(inv, top) && strip_name(text, &rules::name(inv, top)).is_none()
}

fn resolve_match(inv: &Inventory, base: Uuid, text: &str, display_name: impl Fn(&Inventory, Uuid) -> String) -> Option<PathMatch> {
    resolve_matches(inv, base, text, display_name, 1).into_iter().next()
}

/// Up to `limit` folders a typed path can name, Enter's choice first.
fn resolve_matches(
    inv: &Inventory,
    base: Uuid,
    text: &str,
    display_name: impl Fn(&Inventory, Uuid) -> String,
    limit: usize,
) -> Vec<PathMatch> {
    let text = text.trim();
    let mut rest = text.trim_start_matches(SEPARATOR);
    // `~` is the root, within a window whose top it is
    if base == inv.root
        && let Some(after) = rest
            .strip_prefix(HOME)
            .filter(|after| after.is_empty() || after.starts_with(SEPARATOR))
    {
        rest = after;
    }
    // a top's own name may lead the path: the window's top, or the Library
    for top in tops(inv, base) {
        if let Some(after) = top_suffix(inv, top, rest, &display_name) {
            if prefers_relative_path(inv, top, rest) {
                let relative = resolve_from_all(inv, base, rest, &display_name, limit);
                return if relative.is_empty() {
                    resolve_from_all(inv, top, after, &display_name, limit)
                } else {
                    relative
                };
            }
            // Explicit inventory and Library prefixes select their own tree.
            if top == inv.root || top == inv.lib_root {
                return resolve_from_all(inv, top, after, &display_name, limit);
            }
            // Try the explicit top first. The same name may also belong
            // to a child of the window's top, so retry the relative path.
            let explicit = resolve_from_all(inv, top, after, &display_name, limit);
            if !explicit.is_empty() {
                return explicit;
            }
            break;
        }
    }
    resolve_from_all(inv, base, rest, &display_name, limit)
}

fn resolve_from(inv: &Inventory, at: Uuid, rest: &str, display_name: impl Fn(&Inventory, Uuid) -> String) -> Option<PathMatch> {
    resolve_from_all(inv, at, rest, display_name, 1).into_iter().next()
}

/// Up to `limit` different folders `rest` names below `at`, in the order
/// Enter tries them (the first is Enter's choice).
fn resolve_from_all(
    inv: &Inventory,
    at: Uuid,
    rest: &str,
    display_name: impl Fn(&Inventory, Uuid) -> String,
    limit: usize,
) -> Vec<PathMatch> {
    let mut found: Vec<PathMatch> = Vec::new();
    // Completion runs every frame while editing. Bound only the alternate
    // branches so a long unambiguous path can still resolve in full.
    const MAX_ALTERNATE_BRANCHES: usize = 64;
    let mut branches_left = MAX_ALTERNATE_BRANCHES;
    let mut pending = vec![(
        PathMatch {
            folder: at,
            primary: false,
            named: false,
        },
        rest,
        false,
    )];
    while let Some((matched, rest, alternate)) = pending.pop() {
        if alternate {
            let Some(left) = branches_left.checked_sub(1) else { break };
            branches_left = left;
        }
        let rest = rest.trim_start_matches(SEPARATOR);
        if rest.is_empty() {
            if !found.iter().any(|f| f.folder == matched.folder) {
                found.push(matched);
                if found.len() >= limit {
                    break;
                }
            }
            continue;
        }
        // Try longer matches first, measured in the typed text each one
        // takes (a name's lowercase form can be longer or shorter than
        // what was typed for it). At equal lengths the reusable path
        // component wins over an alias.
        let mut matches: Vec<_> = subfolders_with(inv, matched.folder, &display_name)
            .into_iter()
            .flat_map(|(id, label)| {
                let stored = rules::name(inv, id);
                let (primary, alias) = if uses_existing_path_label(inv, id) {
                    (label, stored)
                } else {
                    (stored, label)
                };
                let alternate = (alias != primary).then(|| strip_name(rest, &alias)).flatten();
                let taken = |after: &str| rest.len() - after.len();
                [
                    alternate.map(|after| ((taken(after), false), id, after)),
                    strip_name(rest, &primary).map(|after| ((taken(after), true), id, after)),
                ]
                .into_iter()
                .flatten()
            })
            .collect();
        matches.sort_by_key(|(rank, _, _)| *rank);
        if let Some(((_, primary), folder, rest)) = matches.pop() {
            let start = matches.len().saturating_sub(branches_left);
            pending.extend(matches.drain(start..).map(|((_, primary), folder, rest)| {
                (
                    PathMatch {
                        folder,
                        primary,
                        named: true,
                    },
                    rest,
                    true,
                )
            }));
            pending.push((
                PathMatch {
                    folder,
                    primary,
                    named: true,
                },
                rest,
                false,
            ));
        }
    }
    found
}

/// Check for true siblings of the winning full path. A slash in a stored
/// name is part of that component, so splitting the typed text is ambiguous.
/// A match on the shown name (`Amis` for two `Friends`) checks the shown
/// names; a match on the stored name keeps its own, so a resident folder
/// whose stored name was typed still opens at once.
fn duplicates(inv: &Inventory, matched: PathMatch, display_name: impl Fn(&Inventory, Uuid) -> String) -> Option<(Uuid, String)> {
    if !matched.named {
        return None;
    }
    let parent = rules::parent(inv, matched.folder)?;
    let siblings = if matched.primary {
        subfolders_with(inv, parent, path_component)
    } else {
        subfolders_with(inv, parent, &display_name)
    };
    let tail = siblings.iter().find(|(id, _)| *id == matched.folder)?.1.to_lowercase();
    let mut same = siblings.into_iter().filter(|(_, name)| name.to_lowercase() == tail);
    let (_, name) = same.next()?;
    same.next().map(|_| (parent, name))
}

/// One folder a typed path could go on with, as its completion row shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Completion {
    pub id: Uuid,
    /// The folder's menu label (`Habits (Clothing)` for a translated one).
    pub label: String,
    /// The row's muted detail: the parent's path when two parents both
    /// match, the folder's own stored-name path when another row has the
    /// same label (a resident folder may be named `Habits (Clothing)`),
    /// else empty.
    pub detail: String,
}

/// The longest completion detail shown whole, in characters.
const MAX_DETAIL_CHARS: usize = 40;

/// The shortest bound a narrow popup gives a detail, in characters.
const MIN_DETAIL_CHARS: usize = 8;

/// The width a completion detail may take, as drawn: `normal` for every
/// row, `clash` for a row that would otherwise read like another one.
#[derive(Clone, Copy)]
struct DetailRoom {
    normal: f32,
    clash: f32,
}

/// The completion rows' details, each bounded like [`short_detail_in`],
/// kept longer where two would read the same (paths that differ early
/// only), up to the whole path. `width` measures a detail as drawn, so
/// wide (CJK) characters count for what they take; a row never passes its
/// room, and the hover shows the whole path.
fn short_details(details: &[&str], width: impl Fn(&str) -> f32, room: DetailRoom) -> Vec<String> {
    // the longest bound under `limit` whose text fits `budget`
    let fit = |detail: &str, limit: usize, budget: f32| {
        let mut limit = limit.max(MIN_DETAIL_CHARS);
        loop {
            let shown = short_detail_in(detail, limit);
            if limit <= MIN_DETAIL_CHARS || width(&shown) <= budget {
                return shown;
            }
            limit = (limit * 3 / 4).max(MIN_DETAIL_CHARS);
        }
    };
    let mut limits = vec![MAX_DETAIL_CHARS; details.len()];
    let mut grown = vec![false; details.len()];
    loop {
        let shown: Vec<String> = (0..details.len())
            .map(|n| fit(details[n], limits[n], if grown[n] { room.clash } else { room.normal }))
            .collect();
        let mut grew = false;
        for (n, (limit, grown)) in limits.iter_mut().zip(grown.iter_mut()).enumerate() {
            let clash = (0..details.len()).any(|m| m != n && shown[m] == shown[n] && details[m] != details[n]);
            let length = details[n].chars().count();
            // once in the clash room, a text the width cut has no more room
            let cut_by_room = shown[n].chars().count() < (*limit).min(length);
            if clash && *limit < length && !(*grown && cut_by_room) {
                *limit *= 2;
                *grown = true;
                grew = true;
            }
        }
        if !grew {
            return shown;
        }
    }
}

/// A completion row's detail bounded to [`MAX_DETAIL_CHARS`].
#[cfg(test)]
fn short_detail(detail: &str) -> String {
    short_detail_in(detail, MAX_DETAIL_CHARS)
}

/// A detail bounded to `max` characters (at least 3): the last levels of
/// a long path after `…/`, so the row keeps room for its label and the
/// levels that tell two parents apart stay.
fn short_detail_in(detail: &str, max: usize) -> String {
    if detail.chars().count() <= max {
        return detail.to_owned();
    }
    debug_assert!(max >= 3, "room for `…/` and a character");
    let room = max.saturating_sub(2);
    let mut kept: Vec<&str> = Vec::new();
    let mut used = 0;
    for level in detail.rsplit(SEPARATOR) {
        let len = level.chars().count() + usize::from(!kept.is_empty());
        if used + len > room {
            break;
        }
        used += len;
        kept.push(level);
    }
    if kept.is_empty() {
        // one level longer than the room: its end
        let skip = detail.chars().count() - max.saturating_sub(1);
        return format!("…{}", detail.chars().skip(skip).collect::<String>());
    }
    kept.reverse();
    format!("…{SEPARATOR}{}", kept.join(&SEPARATOR.to_string()))
}

/// The folders a typed path could go on with: the subfolders of its
/// complete part, with menu labels. Tab builds the path from the ID.
pub(crate) fn completions(inv: &Inventory, base: Uuid, text: &str) -> Vec<Completion> {
    completions_with(inv, base, text, folder_name)
}

/// The complete part of a typed path and its unfinished last name.
fn split_last(text: &str) -> (&str, &str) {
    match text.rfind(SEPARATOR) {
        Some(at) => (&text[..at], &text[at + 1..]),
        None => ("", text),
    }
}

/// The completions after Tab chose `at`: `rest` is the text typed after
/// what Tab wrote, read from that folder only.
fn completions_under(
    inv: &Inventory,
    base: Uuid,
    at: Uuid,
    rest: &str,
    display_name: impl Fn(&Inventory, Uuid) -> String,
) -> Vec<Completion> {
    let (head, tail) = split_last(rest);
    // every folder the typed part names below `at`, as at the root
    let parents = resolve_from_all(inv, at, head.trim(), &display_name, MAX_PARENTS)
        .into_iter()
        .map(|matched| matched.folder)
        .collect();
    listed(inv, base, parents, tail, display_name)
}

fn completions_with(inv: &Inventory, base: Uuid, text: &str, display_name: impl Fn(&Inventory, Uuid) -> String) -> Vec<Completion> {
    let (head, tail) = split_last(text);
    // An unfinished component can match below either interpretation of a
    // scoped prefix. Use the same precedence as Enter does for a full
    // path, even when both interpretations can supply suggestions.
    let head = head.trim().trim_start_matches(SEPARATOR);
    let scoped_prefix = (base != inv.root && base != inv.lib_root)
        .then(|| top_suffix(inv, base, head, &display_name))
        .flatten();
    let parents = if let Some(after) = scoped_prefix {
        // every folder each reading names, not only its first
        let explicit = resolve_from_all(inv, base, after, &display_name, MAX_PARENTS);
        let relative = resolve_from_all(inv, base, head, &display_name, MAX_PARENTS);
        let order = if prefers_relative_path(inv, base, head) {
            [relative, explicit]
        } else {
            [explicit, relative]
        };
        // the first parent of each reading before the rest, so a reading
        // with many parents cannot leave the other one out
        let firsts = order.iter().filter_map(|reading| reading.first());
        let mut parents: Vec<Uuid> = Vec::new();
        for matched in firsts.chain(order.iter().flatten()) {
            if !parents.contains(&matched.folder) && parents.len() < MAX_PARENTS {
                parents.push(matched.folder);
            }
        }
        parents
    } else {
        // a name can lead to several folders (a resident `Habits` and the
        // system folder shown as `Habits`): Enter's choice first
        resolve_matches(inv, base, head, &display_name, MAX_PARENTS)
            .into_iter()
            .map(|matched| matched.folder)
            .collect()
    };
    listed(inv, base, parents, tail, display_name)
}

/// The subfolders of `parents` (Enter's choice first) whose label or
/// stored name starts with `tail`, each folder once.
fn listed(
    inv: &Inventory,
    base: Uuid,
    mut parents: Vec<Uuid>,
    tail: &str,
    display_name: impl Fn(&Inventory, Uuid) -> String,
) -> Vec<Completion> {
    let mut once = HashSet::new();
    parents.retain(|parent| once.insert(*parent));
    let show_parent = parents.len() > 1;
    let tail = tail.to_lowercase();
    let mut seen = HashSet::new();
    let mut rows: Vec<(Uuid, Completion)> = parents
        .into_iter()
        .flat_map(|parent| {
            let tail = &tail;
            let parent_path = if show_parent {
                path_text_with(inv, base, parent, &display_name)
            } else {
                String::new()
            };
            subfolders_with(inv, parent, &display_name)
                .into_iter()
                .filter(move |(id, label)| label.to_lowercase().starts_with(tail) || rules::name(inv, *id).to_lowercase().starts_with(tail))
                .map(move |(id, label)| {
                    (
                        parent,
                        Completion {
                            id,
                            label: folder_choice(label, &path_component(inv, id)),
                            detail: parent_path.clone(),
                        },
                    )
                })
        })
        .filter(|(_, c)| seen.insert(c.id))
        .take(COMPLETIONS)
        .collect();
    // two rows that read the same (and share their detail) show the
    // folder's own path, which tells them apart
    let reads = |rows: &[(Uuid, Completion)], row: &Completion| {
        rows.iter()
            .filter(|(_, other)| other.label == row.label && other.detail == row.detail)
            .count()
            > 1
    };
    let same: Vec<bool> = rows.iter().map(|(_, row)| reads(&rows, row)).collect();
    for ((_, row), same) in rows.iter_mut().zip(same) {
        if same {
            row.detail = path_text_with(inv, base, row.id, &display_name);
        }
    }
    // A row that still reads like an earlier one under another parent (no
    // spelling tells their paths apart) is left out: Enter's reading of the
    // path comes first. Rows under one parent stay, as their folder shows
    // them (Enter lists such namesakes).
    let mut kept: Vec<(Uuid, Completion)> = Vec::new();
    for (parent, row) in rows {
        if !kept
            .iter()
            .any(|(other_parent, other)| *other_parent != parent && other.label == row.label && other.detail == row.detail)
        {
            kept.push((parent, row));
        }
    }
    kept.into_iter().map(|(_, row)| row).collect()
}

/// Opens the bar for typing, on the explorer's path.
pub(crate) fn edit(inv: &Inventory, st: &mut InventoryUi) {
    if st.tab == 0 {
        let base = super::base(inv, st);
        st.path_edit = Some(PathEdit::new(path_text(inv, base, st.browse)));
    }
}

/// Goes into `folder` from the bar.
fn enter(st: &mut InventoryUi, folder: Uuid) {
    st.search.clear();
    st.browse = folder;
    st.selection.clear();
    st.selected = None;
}

/// The bar, in the room the toolbar gives it.
#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    ui: &mut egui::Ui,
    p: &Palette,
    inv: &Inventory,
    st: &mut InventoryUi,
    prefs: &InventoryPreferences,
    facts: &Facts,
    actions: &mut Vec<InvAction>,
) {
    ui.spacing_mut().item_spacing.x = 4.0;
    // the bar keeps all the room it is given, whatever its path holds: the
    // tools after it never lie over it
    let given = ui.available_rect_before_wrap();
    ui.set_min_size(given.size());
    if st.tab != 0 {
        ui.add(egui::Label::new(sheet::semibold(ui, super::toolbar::tab_name(st.tab), 13.0, p.ink)).truncate());
        return;
    }
    if st.path_edit.is_some() {
        typing(ui, p, inv, st);
        return;
    }
    // the bar itself, a field as the search's: its empty part, under the
    // folders, takes a click to type a path
    let room = ui.available_rect_before_wrap();
    let blank = ui.interact(room, ui.scope_id().with("inventory_breadcrumb_blank"), Sense::click());
    let radius = ui.visuals().widgets.inactive.corner_radius;
    ui.painter().rect_filled(room, radius, p.field);
    if blank.hovered() {
        ui.painter()
            .rect_stroke(room, radius, egui::Stroke::new(1.0, p.muted_dim), egui::StrokeKind::Inside);
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    }
    ui.add_space(6.0);
    let base = super::base(inv, st);
    let path = chain(inv, base, st.browse);
    let start = path.len().saturating_sub(LEVELS);
    if start > 0 {
        let more = ui
            .add(egui::Label::new(egui::RichText::new("…").size(13.0).color(p.muted)).sense(Sense::click()))
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let mut chosen = None;
        menu::dropdown(&more, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
            for folder in path[..start].iter().rev() {
                let name = folder_name(inv, *folder);
                if menu::item_detail(ui, p, "folder-filled", &name, &path_detail(inv, *folder, &name)) {
                    chosen = Some(*folder);
                }
            }
        });
        if let Some(folder) = chosen {
            enter(st, folder);
        }
        widgets::glyph(ui, "chevron-right", p.muted_dim, 12.0);
    }
    for (n, folder) in path[start..].iter().enumerate() {
        let index = start + n;
        let last = index + 1 == path.len();
        let name = folder_name(inv, *folder);
        let detail = path_detail(inv, *folder, &name);
        let mut link = if last {
            ui.add(
                egui::Label::new(sheet::semibold(ui, &name, 13.0, p.ink))
                    .truncate()
                    // the hover text below already holds the whole name
                    .show_tooltip_when_elided(detail.is_empty())
                    .sense(Sense::click()),
            )
        } else {
            ui.add(egui::Label::new(egui::RichText::new(&name).size(13.0).color(p.muted)).sense(Sense::click()))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
        };
        // a translated system folder keeps its stored name (the one a typed
        // path uses) out of the bar, as Firestorm does, but in its hover
        // text, written as Move To writes it: `Habits (Clothing)`
        if !detail.is_empty() {
            link = link.on_hover_text(folder_choice(name.clone(), &detail));
        }
        #[cfg(test)]
        ui.ctx()
            .data_mut(|data| data.insert_temp(egui::Id::unique(("inventory_crumb", *folder)), link.rect));
        if link.clicked() && !last {
            enter(st, *folder);
        }
        // cargo dropped on a folder of the path goes into it
        drag::target(ui, p, &link, inv, *folder, st, prefs, facts, actions);
        segment_menu(&link, p, inv, st, *folder);
        let children = subfolders(inv, *folder);
        if children.is_empty() {
            continue;
        }
        let chevron = chevron(ui, p, *folder);
        let next = path.get(index + 1).copied();
        let mut chosen = None;
        menu::dropdown(&chevron, p, egui::PopupCloseBehavior::CloseOnClick, |ui| {
            crate::ui::scroll_area::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for (id, name) in &children {
                    if menu::check_keys(ui, p, "folder-filled", name, Some(*id) == next, true, &path_detail(inv, *id, name)) {
                        chosen = Some(*id);
                    }
                }
            });
        });
        if let Some(folder) = chosen {
            enter(st, folder);
        }
    }
    if blank.clicked() {
        edit(inv, st);
    }
    blank.on_hover_text(shortcuts::tip(ui.ctx(), aurora_i18n::tr!("inventory-path-edit"), Command::EditPath));
}

/// The small button after a folder that lists its subfolders.
fn chevron(ui: &mut egui::Ui, p: &Palette, folder: Uuid) -> egui::Response {
    // a button of its own, as Explorer's chevrons between the folders
    let (rect, _) = ui.allocate_exact_size(Vec2::new(18.0, 22.0), Sense::hover());
    let response = ui.interact(rect, ui.scope_id().with(("inventory_crumb_chevron", folder)), Sense::click());
    #[cfg(test)]
    ui.ctx()
        .data_mut(|data| data.insert_temp(egui::Id::unique(("inventory_crumb_chevron", folder)), rect));
    let hot = response.hovered() || response.has_focus();
    if hot {
        ui.painter().rect_filled(
            rect,
            ui.visuals().widgets.inactive.corner_radius,
            p.raised.lerp_to_gamma(p.ink, 0.16),
        );
    }
    let open = egui::Popup::is_id_open(ui.ctx(), egui::Popup::default_response_id(&response));
    widgets::paint_glyph(
        ui.painter(),
        if open { "chevron-down" } else { "chevron-right" },
        rect.center(),
        13.0,
        if hot { p.ink } else { p.muted },
    );
    if hot {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.on_hover_text(aurora_i18n::tr!("inventory-path-subfolders"))
}

/// A folder of the path: copy its path, type a path, open it in a window.
fn segment_menu(link: &egui::Response, p: &Palette, inv: &Inventory, st: &mut InventoryUi, folder: Uuid) {
    let mut chosen = 0;
    let mut copy = None;
    let base = super::base(inv, st);
    menu::context_menu(link, p, |ui| {
        // greyed out when no typed path opens this folder alone
        let copied = copied_path(inv, base, folder);
        let tip = if copied.is_some() {
            ""
        } else {
            aurora_i18n::tr!("inventory-copy-path-ambiguous")
        };
        if menu::item_tip(ui, p, "copy-filled", aurora_i18n::tr!("inventory-copy-path"), copied.is_some(), tip) {
            chosen = 1;
            copy = copied;
        }
        let keys = shortcuts::label(ui.ctx(), Command::EditPath).unwrap_or_default();
        if menu::item_keys(ui, p, "pencil-filled", aurora_i18n::tr!("inventory-path-edit"), &keys) {
            chosen = 2;
        }
        if menu::item(
            ui,
            p,
            "external-link-filled",
            aurora_i18n::tr!("ui-inventory-context-show-in-a-new-window"),
        ) {
            chosen = 3;
        }
    });
    match chosen {
        1 => {
            if let Some(text) = copy {
                link.ctx.copy_text(text);
            }
        }
        2 => edit(inv, st),
        3 => st.open_folder_window(folder),
        _ => {}
    }
}

/// The bar as a text field, with its completions under it.
fn typing(ui: &mut egui::Ui, p: &Palette, inv: &Inventory, st: &mut InventoryUi) {
    let base = super::base(inv, st);
    let Some(edit) = st.path_edit.as_mut() else { return };
    edit.drop_stale_anchor(inv, base);
    let options = match edit.anchored(inv, base) {
        Some((at, rest)) => completions_under(inv, base, at, rest, folder_name),
        None if edit.expired() => Vec::new(),
        None => completions(inv, base, &edit.text),
    };
    // the arrows and Tab work the list before the field sees them
    let (down, up, tab, enter_key, escape) = ui.input_mut(|i| {
        (
            i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
            i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
            i.consume_key(egui::Modifiers::NONE, egui::Key::Tab),
            i.key_pressed(egui::Key::Enter),
            i.key_pressed(egui::Key::Escape),
        )
    });
    // the row of the folder chosen with the arrows, while it is offered
    let row = edit.pick.map(|id| options.iter().position(|option| option.id == id));
    // that folder is no longer in the list: the next Tab or Enter waits for
    // a fresh choice instead of taking whatever row is there now
    if row == Some(None) {
        edit.pick = None;
        edit.pick_gone = true;
    }
    let row = row.flatten();
    if !options.is_empty() && (down || up) {
        let last = options.len() - 1;
        if down {
            edit.pick = Some(options[row.map_or(0, |n| (n + 1).min(last))].id);
        }
        if up {
            edit.pick = row.and_then(|n| n.checked_sub(1)).map(|n| options[n].id);
        }
        // only a row picked again is a fresh choice: Up with no row picked
        // picks nothing, so the next Tab or Enter still waits
        if edit.pick.is_some() {
            edit.pick_gone = false;
        }
    }
    if tab && std::mem::take(&mut edit.pick_gone) {
        edit.focus = true;
    } else if tab {
        let folder = edit.pick.or_else(|| options.first().map(|option| option.id));
        if let Some(folder) = folder {
            edit.complete(inv, base, folder);
        }
    }
    let field = egui::TextEdit::singleline(&mut edit.text)
        .id(ui.scope_id().with("inventory_path_field"))
        .desired_width(ui.available_width())
        .text_color(if edit.missing { p.danger } else { p.ink })
        .font(egui::FontId::proportional(13.0));
    let r = ui.add(field);
    if std::mem::take(&mut edit.focus) {
        r.request_focus();
        if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), r.id) {
            let end = egui::text::CCursor::new(edit.text.chars().count());
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
            state.store(ui.ctx(), r.id);
        }
    }
    if r.changed() {
        edit.completed = None;
        edit.missing = false;
        edit.pick = None;
        edit.pick_gone = false;
        if edit
            .anchor
            .as_ref()
            .is_some_and(|(prefix, _)| !edit.text.starts_with(prefix.as_str()))
        {
            edit.anchor = None;
        }
        edit.drop_stale_anchor(inv, base);
    }
    let mut chosen = None;
    let mut popup = None;
    if !options.is_empty() {
        let below = egui::pos2(r.rect.left(), r.rect.bottom() + 2.0);
        let shown = egui::Area::new(ui.scope_id().with("inventory_path_completions"))
            .order(egui::Order::Foreground)
            .fixed_pos(below)
            .show(ui.ctx(), |ui| {
                egui::Frame::menu(ui.style()).show(ui, |ui| {
                    ui.set_min_width(r.rect.width().min(420.0));
                    // a long parent path keeps its end and leaves the
                    // folder's name room, longer where two would read the
                    // same; the whole path shows on hover
                    // most of the row, as drawn: the folder name keeps
                    // the rest, a little less for two rows that would
                    // otherwise read the same
                    let width = r.rect.width().min(420.0);
                    let room = DetailRoom {
                        normal: width * 0.6,
                        clash: width * 0.8,
                    };
                    let font = egui::FontId::proportional(11.5);
                    let painter = ui.painter().clone();
                    let measure = |text: &str| painter.layout_no_wrap(text.to_owned(), font.clone(), p.muted).size().x;
                    let details = short_details(
                        &options.iter().map(|option| option.detail.as_str()).collect::<Vec<_>>(),
                        measure,
                        room,
                    );
                    for (option, detail) in options.iter().zip(details) {
                        // the parent's path, muted at the right end, tells
                        // two folders of the same name apart; each row's id
                        // is its folder's, so a list that changes between
                        // press and release cannot hand the click to the
                        // folder now in that place
                        let picked = edit.pick == Some(option.id);
                        let row = ui.push_id(option.id, |ui| {
                            let resp = menu::suggestion_row(ui, p, "folder-filled", &option.label, &detail, picked);
                            let resp = if detail != option.detail {
                                resp.on_hover_text(option.detail.as_str())
                            } else {
                                resp
                            };
                            resp.clicked()
                        });
                        if row.inner {
                            chosen = Some(option.id);
                        }
                    }
                });
            });
        popup = Some(shown.response.rect);
    }
    if escape {
        st.path_edit = None;
        clipboard::request_focus(ui, st);
        return;
    }
    if enter_key {
        if let Some(id) = edit.pick {
            chosen = Some(id);
        } else if std::mem::take(&mut edit.pick_gone) {
            edit.focus = true;
        } else if let Some(id) = edit.completed {
            if !chain(inv, base, id).is_empty() {
                chosen = Some(id);
            } else {
                edit.missing = true;
                edit.focus = true;
            }
        } else if edit.expired() {
            edit.missing = true;
            edit.focus = true;
        } else if let Some(matched) = match edit.anchored(inv, base) {
            Some((at, rest)) => resolve_from(inv, at, rest.trim(), folder_name),
            None => resolve_match(inv, base, &edit.text, folder_name),
        } {
            if let Some((parent, name)) = duplicates(inv, matched, folder_name) {
                st.path_edit = None;
                enter(st, parent);
                st.folder_filter = Some(name);
                st.folder_filter_at = Some(parent);
                clipboard::request_focus(ui, st);
                return;
            }
            chosen = Some(matched.folder);
        } else {
            edit.missing = true;
            edit.focus = true;
        }
    }
    if let Some(folder) = chosen {
        st.path_edit = None;
        enter(st, folder);
        clipboard::request_focus(ui, st);
    } else if ui.input(|i| i.pointer.any_pressed())
        && !r.contains_pointer()
        && !popup.is_some_and(|rect| ui.rect_contains_pointer(rect) || ui.ctx().pointer_hover_pos().is_some_and(|pos| rect.contains(pos)))
    {
        // a click elsewhere leaves the path as it was (the completions'
        // clicks are read above, before this)
        st.path_edit = None;
    } else if !r.has_focus() && !enter_key && ui.memory(|m| m.focused().is_none_or(|f| f == clipboard::focus_id(st))) {
        // the field keeps the keyboard while it is open (the list asks for
        // it back when it is revealed)
        r.request_focus();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::inventory::{FetchState, Folder};

    fn folder(inv: &mut Inventory, id: u128, parent: u128, name: &str) -> Uuid {
        let id = Uuid::from_u128(id);
        let parent = Uuid::from_u128(parent);
        inv.folders.insert(
            id,
            Folder {
                info: aurora_net::inventory::InvFolder {
                    id,
                    parent,
                    name: name.into(),
                    type_default: -1,
                    ..Default::default()
                },
                children: Vec::new(),
                items: Vec::new(),
                state: FetchState::Fetched,
                library: false,
            },
        );
        if let Some(p) = inv.folders.get_mut(&parent) {
            p.children.push(id);
        }
        id
    }

    fn tree() -> (Inventory, Uuid) {
        let mut inv = Inventory::default();
        let root = folder(&mut inv, 1, 0, "My Inventory");
        inv.root = root;
        folder(&mut inv, 2, 1, "Clothing");
        folder(&mut inv, 3, 2, "Shirts");
        folder(&mut inv, 4, 2, "Shoes");
        folder(&mut inv, 5, 1, "AC/DC");
        folder(&mut inv, 6, 5, "Tour");
        folder(&mut inv, 7, 1, "AC");
        folder(&mut inv, 8, 1, "Item 10");
        folder(&mut inv, 9, 1, "Item 9");
        (inv, root)
    }

    #[test]
    fn a_path_names_the_folders_from_the_top() {
        let (inv, root) = tree();
        // the root is ~, in every language
        assert_eq!(path_text(&inv, root, Uuid::from_u128(3)), "~/Clothing/Shirts");
        assert_eq!(path_text(&inv, root, root), "~");
        // a folder window's path starts at its folder
        assert_eq!(path_text(&inv, Uuid::from_u128(2), Uuid::from_u128(3)), "Clothing/Shirts");
        assert!(chain(&inv, Uuid::from_u128(5), Uuid::from_u128(3)).is_empty());
    }

    #[test]
    fn a_typed_path_is_found_whatever_its_case_and_its_top() {
        let (inv, root) = tree();
        let shirts = Some(Uuid::from_u128(3));
        // the top's name as the window shows it, in this PC's language
        // ("My inventory", "Mon inventaire"), in any case
        let top = folder_name(&inv, root).to_uppercase();
        assert_eq!(resolve(&inv, root, &format!("{top}/Clothing/Shirts")), shirts);
        assert_eq!(resolve(&inv, root, "clothing/SHIRTS/"), shirts);
        assert_eq!(resolve(&inv, root, "/Clothing/Shirts"), shirts);
        assert_eq!(resolve(&inv, root, "  "), Some(root));
        assert_eq!(resolve(&inv, root, &top), Some(root));
        // ~ is the root, as a home folder
        assert_eq!(resolve(&inv, root, "~/Clothing/Shirts"), shirts);
        assert_eq!(resolve(&inv, root, "~"), Some(root));
        assert_eq!(resolve(&inv, root, "~/"), Some(root));
        // a folder window has no ~ above its top
        assert_eq!(resolve(&inv, Uuid::from_u128(2), "~/Shirts"), None);
        assert_eq!(resolve(&inv, root, "Clothing/Hats"), None);
    }

    fn french_name(inv: &Inventory, id: Uuid) -> String {
        folder_name_with(inv, id, "fr", |key| aurora_i18n::text_in("fr", key))
    }

    fn english_name(inv: &Inventory, id: Uuid) -> String {
        folder_name_with(inv, id, "en", |key| aurora_i18n::text_in("en", key))
    }

    /// The French tree with Calling Cards and two `Friends` under it.
    fn calling_cards() -> (Inventory, Uuid, Uuid, Uuid, Uuid) {
        let (mut inv, root) = tree();
        let cards = folder(&mut inv, 30, 1, "Calling Cards");
        inv.folders.get_mut(&cards).unwrap().info.type_default = 2;
        let friends = folder(&mut inv, 31, 30, "Friends");
        let twin = folder(&mut inv, 32, 30, "Friends");
        (inv, root, cards, friends, twin)
    }

    #[test]
    fn a_system_folder_path_accepts_the_displayed_and_stored_names() {
        let (mut inv, root) = tree();
        let clothing = Uuid::from_u128(2);
        let shirts = Uuid::from_u128(3);
        inv.folders.get_mut(&clothing).unwrap().info.type_default = 5;
        assert_eq!(french_name(&inv, clothing), "Habits");
        for text in ["~/Habits/Shirts", "~/Clothing/Shirts"] {
            assert_eq!(resolve_with(&inv, root, text, french_name), Some(shirts));
        }
        for text in ["Habits/Shirts", "Clothing/Shirts", "Shirts"] {
            assert_eq!(resolve_with(&inv, clothing, text, french_name), Some(shirts));
        }
    }

    #[test]
    fn a_translated_folder_does_not_shadow_a_stored_path() {
        let mut inv = Inventory::default();
        let root = folder(&mut inv, 1, 0, "My Inventory");
        inv.root = root;
        let custom = folder(&mut inv, 2, 1, "Habits");
        let archive = folder(&mut inv, 3, 2, "Archive");
        let custom_shared = folder(&mut inv, 4, 2, "Shared");
        let system = folder(&mut inv, 5, 1, "Clothing");
        inv.folders.get_mut(&system).unwrap().info.type_default = 5;
        let shirts = folder(&mut inv, 6, 5, "Shirts");
        folder(&mut inv, 7, 5, "Shared");
        assert_eq!(french_name(&inv, custom), french_name(&inv, system));
        assert_eq!(path_text(&inv, root, system), "~/Clothing");
        assert_eq!(resolve_with(&inv, root, &path_text(&inv, root, system), french_name), Some(system));
        assert_eq!(several(&inv, root, "~/Habits"), None);

        for (text, folder) in [
            ("~/Habits/Archive", archive),
            ("~/Habits/Shared", custom_shared),
            ("~/Habits/Shirts", shirts),
            ("~/Clothing/Shirts", shirts),
        ] {
            assert_eq!(resolve_with(&inv, root, text, french_name), Some(folder));
        }
        folder(&mut inv, 8, 1, "Clothing");
        assert_eq!(several(&inv, root, "~/Clothing"), Some((root, "Clothing".into())));
    }

    #[test]
    fn a_top_name_can_also_be_the_first_relative_component() {
        let (mut inv, _) = tree();
        let clothing = Uuid::from_u128(2);
        inv.folders.get_mut(&clothing).unwrap().info.type_default = 5;
        let habits = folder(&mut inv, 10, 2, "Habits");
        let archive = folder(&mut inv, 11, 10, "Archive");
        let custom_clothing = folder(&mut inv, 12, 2, "Clothing");
        let reserve = folder(&mut inv, 13, 12, "Reserve");
        assert_eq!(resolve_with(&inv, clothing, "Habits/Archive", french_name), Some(archive));
        assert_eq!(resolve_with(&inv, clothing, "Clothing/Reserve", french_name), Some(reserve));
        assert_eq!(resolve_with(&inv, clothing, "Habits", french_name), Some(habits));
        assert_eq!(resolve_with(&inv, clothing, "Clothing", french_name), Some(clothing));
        assert_eq!(inv.folders[&archive].info.parent, habits);
        assert_eq!(inv.folders[&reserve].info.parent, custom_clothing);
    }

    #[test]
    fn ambiguous_paths_have_a_search_budget() {
        let (mut inv, root) = tree();
        for id in 100..300 {
            folder(&mut inv, id, 1, "Duplicate");
            folder(&mut inv, id + 300, id, "Child");
        }
        let visits = std::cell::Cell::new(0);
        assert_eq!(
            resolve_with(&inv, root, "~/Duplicate/Missing", |inv, id| {
                let name = rules::name(inv, id);
                if name == "Child" {
                    visits.set(visits.get() + 1);
                }
                name
            }),
            None
        );
        assert!((2..200).contains(&visits.get()));

        let mut leaf = root;
        for id in 700..800 {
            leaf = folder(&mut inv, id, leaf.as_u128(), "Nested");
        }
        assert_eq!(resolve(&inv, root, &format!("~{}", "/Nested".repeat(100))), Some(leaf));
    }

    #[test]
    fn the_library_has_a_path_of_its_own() {
        let (mut inv, root) = tree();
        let lib = folder(&mut inv, 50, 0, "Library");
        inv.lib_root = lib;
        let clothing = folder(&mut inv, 51, 50, "Clothing");
        let top = folder_name(&inv, lib);
        assert_eq!(path_text(&inv, root, clothing), format!("{top}/Clothing"));
        assert_eq!(resolve(&inv, root, &format!("{top}/clothing")), Some(clothing));
        // the inventory's own Clothing is still the one without the top
        assert_eq!(resolve(&inv, root, "Clothing"), Some(Uuid::from_u128(2)));
    }

    fn several(inv: &Inventory, base: Uuid, text: &str) -> Option<(Uuid, String)> {
        duplicates(inv, resolve_match(inv, base, text, french_name)?, french_name)
    }

    #[test]
    fn full_path_priority_precedes_duplicate_handling() {
        let (mut inv, root) = tree();
        let clothing = Uuid::from_u128(2);
        inv.folders.get_mut(&clothing).unwrap().info.type_default = 5;
        folder(&mut inv, 10, 2, "X");
        folder(&mut inv, 11, 2, "x");
        let literal = folder(&mut inv, 12, 1, "Habits/X");
        let copied = path_text(&inv, root, literal);
        assert_eq!(resolve_with(&inv, root, &copied, french_name), Some(literal));
        assert_eq!(several(&inv, root, &copied), None);
        assert_eq!(several(&inv, root, "~/Clothing/X").map(|(parent, _)| parent), Some(clothing));

        folder(&mut inv, 13, 1, "Habits/X");
        assert_eq!(several(&inv, root, &copied), Some((root, "Habits/X".into())));
    }

    #[test]
    fn the_marketplace_inbox_and_a_same_named_personal_folder_keep_distinct_paths() {
        let (mut inv, root) = tree();
        let inbox = folder(&mut inv, 10, 1, "Received Items");
        inv.folders.get_mut(&inbox).unwrap().info.type_default = 50;
        let custom = folder(&mut inv, 11, 1, "Received Items");

        assert_ne!(path_text(&inv, root, inbox), path_text(&inv, root, custom));
        for id in [inbox, custom] {
            let matched = resolve_match(&inv, root, &path_text(&inv, root, id), folder_name).unwrap();
            assert_eq!(matched.folder, id);
            assert_eq!(duplicates(&inv, matched, folder_name), None);
        }
    }

    #[test]
    fn a_scoped_marketplace_inbox_keeps_its_own_display_label_as_the_top() {
        let (mut inv, _) = tree();
        let inbox = folder(&mut inv, 10, 1, "Received Items");
        inv.folders.get_mut(&inbox).unwrap().info.type_default = 50;
        let label = folder_name(&inv, inbox);
        let named_like_display = folder(&mut inv, 11, 10, &label);

        assert_eq!(resolve(&inv, inbox, &path_text(&inv, inbox, inbox)), Some(inbox));
        let child_path = path_text(&inv, inbox, named_like_display);
        assert_eq!(resolve(&inv, inbox, &child_path), Some(named_like_display));
    }

    #[test]
    fn a_scoped_marketplace_inbox_does_not_consume_a_childs_stored_name() {
        let (mut inv, _) = tree();
        let inbox = folder(&mut inv, 10, 1, "Received Items");
        inv.folders.get_mut(&inbox).unwrap().info.type_default = 50;
        let child = folder(&mut inv, 11, 10, "Received Items");
        assert_eq!(resolve(&inv, inbox, "Received Items"), Some(child));
    }

    #[test]
    fn an_explicit_library_prefix_never_falls_back_to_a_personal_folder() {
        let (mut inv, root) = tree();
        let lib = folder(&mut inv, 50, 0, "Library");
        inv.lib_root = lib;
        let label = french_name(&inv, lib);
        folder(&mut inv, 51, 1, &label);
        let own = folder(&mut inv, 52, 51, "Personal only");
        assert_eq!(resolve_with(&inv, root, &format!("{label}/Personal only"), french_name), None);
        assert_eq!(resolve_with(&inv, root, &path_text(&inv, root, own), french_name), Some(own));
    }

    #[test]
    fn a_path_ending_on_several_folders_of_the_name_gives_their_parent() {
        let (mut inv, root) = tree();
        let clothing = Uuid::from_u128(2);
        assert_eq!(several(&inv, root, "~/Clothing/Shirts"), None, "one Shirts: it is gone into");
        folder(&mut inv, 10, 2, "shirts");
        assert_eq!(several(&inv, root, "~/Clothing/Shirts"), Some((clothing, "Shirts".into())));
        assert_eq!(
            several(&inv, root, "clothing/SHIRTS/"),
            Some((clothing, "Shirts".into())),
            "any case, a last /"
        );
        assert_eq!(several(&inv, root, "~/Clothing/Shoes"), None);
        assert_eq!(several(&inv, root, "~/Clothing"), None);
        assert_eq!(several(&inv, root, "~/Hats/Shirts"), None, "a parent not found");
        assert_eq!(several(&inv, root, "AC/DC"), None, "a name holding the separator");
        folder(&mut inv, 11, 1, "Clothing");
        assert_eq!(several(&inv, root, "Clothing"), Some((root, "Clothing".into())), "at the top too");
    }

    #[test]
    fn a_name_holding_the_separator_is_read_whole() {
        let (inv, root) = tree();
        assert_eq!(resolve(&inv, root, "AC/DC/Tour"), Some(Uuid::from_u128(6)));
        assert_eq!(resolve(&inv, root, "AC/DC"), Some(Uuid::from_u128(5)));
        assert_eq!(resolve(&inv, root, "AC"), Some(Uuid::from_u128(7)));
    }

    #[test]
    fn completions_match_a_localized_folder_by_either_name() {
        let (mut inv, root) = tree();
        let clothing = Uuid::from_u128(2);
        inv.folders.get_mut(&clothing).unwrap().info.type_default = 5;
        let suggestion = vec![Completion {
            id: clothing,
            label: "Habits (Clothing)".into(),
            detail: String::new(),
        }];
        assert_eq!(completions_with(&inv, root, "~/clo", french_name), suggestion);
        assert_eq!(completions_with(&inv, root, "~/HAB", french_name), suggestion);
        assert_eq!(
            completions_with(&inv, root, "~/", french_name)
                .iter()
                .filter(|c| c.id == clothing)
                .count(),
            1
        );
        assert_eq!(path_text(&inv, root, clothing), "~/Clothing");
    }

    #[test]
    fn a_localized_top_alias_does_not_redirect_an_existing_relative_path() {
        let (mut inv, _) = tree();
        let clothing = Uuid::from_u128(2);
        inv.folders.get_mut(&clothing).unwrap().info.type_default = 5;
        folder(&mut inv, 10, 2, "Habits");
        let relative_shirts = folder(&mut inv, 11, 10, "Shirts");
        let top_shirts = Uuid::from_u128(3);

        assert_eq!(resolve_with(&inv, clothing, "Habits/Shirts", french_name), Some(relative_shirts));
        assert_eq!(
            completions_with(&inv, clothing, "Habits/Shi", french_name),
            [
                Completion {
                    id: relative_shirts,
                    label: "Shirts".into(),
                    detail: "Clothing/Habits".into(),
                },
                Completion {
                    id: top_shirts,
                    label: "Shirts".into(),
                    detail: "Clothing".into(),
                }
            ]
        );
        let stored_path = path_text(&inv, clothing, top_shirts);
        assert_eq!(resolve_with(&inv, clothing, &stored_path, french_name), Some(top_shirts));
    }

    #[test]
    fn scoped_completion_checks_both_interpretations_when_the_top_alias_names_a_child() {
        let (mut inv, _) = tree();
        let clothing = Uuid::from_u128(2);
        inv.folders.get_mut(&clothing).unwrap().info.type_default = 5;
        folder(&mut inv, 10, 2, "Habits");
        let relative = folder(&mut inv, 11, 10, "Shorts");
        let archive = folder(&mut inv, 12, 10, "Archive");
        let absolute = Uuid::from_u128(3);

        assert_eq!(resolve_with(&inv, clothing, "Habits/Shirts", french_name), Some(absolute));
        let ids = |text| {
            completions_with(&inv, clothing, text, french_name)
                .into_iter()
                .map(|c| c.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("Habits/Shi"), [absolute]);
        assert_eq!(ids("Habits/Sho"), [relative, Uuid::from_u128(4)]);
        assert_eq!(ids("Habits/Ar"), [archive]);
    }

    #[test]
    fn tab_keeps_the_selected_folder_when_a_literal_slash_shadows_its_path() {
        let (mut inv, root) = tree();
        let literal = folder(&mut inv, 20, 1, "Clothing/Shirts");
        let nested = Uuid::from_u128(3);
        let mut edit = PathEdit::new("~/Clothing/Sh".into());
        edit.complete(&inv, root, nested);
        assert_eq!(resolve(&inv, root, &edit.text), Some(literal));
        assert_eq!(edit.completed, Some(nested));
        assert_eq!(path_detail(&inv, Uuid::from_u128(2), "Habits"), "Clothing");
        assert!(path_detail(&inv, literal, "Clothing/Shirts").is_empty());
    }

    #[test]
    fn a_copied_path_leads_back_to_its_folder_when_a_stored_name_starts_a_literal_root_folder() {
        let (mut inv, root) = tree();
        let clothing = Uuid::from_u128(2);
        let shirts = Uuid::from_u128(3);
        inv.folders.get_mut(&clothing).unwrap().info.type_default = 5;
        // without a collision the stored names stay
        assert_eq!(path_text_with(&inv, root, shirts, french_name), "~/Clothing/Shirts");
        let literal = folder(&mut inv, 20, 1, "Clothing/Shirts");
        // the stored-name text now names the literal folder, so the
        // translated level is spelled as shown
        let copied = path_text_with(&inv, root, shirts, french_name);
        assert_eq!(copied, "~/Habits/Shirts");
        assert_eq!(resolve_with(&inv, root, &copied, french_name), Some(shirts));
        let literal_path = path_text_with(&inv, root, literal, french_name);
        assert_eq!(literal_path, "~/Clothing/Shirts");
        assert_eq!(resolve_with(&inv, root, &literal_path, french_name), Some(literal));
        // in English no level has another spelling: the stored names stay
        // (Tab still keeps the chosen folder, see the next test)
        assert_eq!(path_text_with(&inv, root, shirts, english_name), "~/Clothing/Shirts");
    }

    #[test]
    fn completions_after_tab_continue_under_the_chosen_folder() {
        let (mut inv, root) = tree();
        let nested = Uuid::from_u128(3);
        let literal = folder(&mut inv, 20, 1, "Clothing/Shirts");
        folder(&mut inv, 21, 20, "Literal child");
        let sleeves = folder(&mut inv, 22, 3, "Sleeves");
        let mut edit = PathEdit::new("~/Clothing/Sh".into());
        edit.complete(&inv, root, nested);
        // the text alone would read the literal folder's children
        assert_eq!(resolve(&inv, root, &edit.text), Some(literal));
        let under = |edit: &PathEdit| {
            let (at, rest) = edit.anchored(&inv, root).expect("anchored after Tab");
            completions_under(&inv, root, at, rest, french_name)
                .into_iter()
                .map(|c| c.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(under(&edit), [sleeves]);
        edit.text.push_str("Sl");
        assert_eq!(under(&edit), [sleeves]);
        edit.text.push_str("eeves");
        let (at, rest) = edit.anchored(&inv, root).unwrap();
        assert_eq!(resolve_from(&inv, at, rest, french_name).map(|m| m.folder), Some(sleeves));
        // editing what Tab wrote drops the anchor
        edit.text = "~/Clothing/Shir".into();
        assert!(edit.anchored(&inv, root).is_none());
    }

    #[test]
    fn a_copied_path_opens_the_folder_at_once_when_a_resident_folder_shares_its_stored_name() {
        let (mut inv, root) = tree();
        let system = Uuid::from_u128(2);
        inv.folders.get_mut(&system).unwrap().info.type_default = 5;
        let resident = folder(&mut inv, 20, 1, "Clothing");
        // `~/Clothing` lists both folders (Enter's duplicate view)
        assert!(several(&inv, root, "~/Clothing").is_some());
        assert_eq!(path_text_with(&inv, root, system, french_name), "~/Habits");
        assert_eq!(opens(&inv, root, "~/Habits", french_name), Some(system));
        // the resident folder has no other spelling and keeps the duplicate view
        assert_eq!(path_text_with(&inv, root, resident, french_name), "~/Clothing");
    }

    #[test]
    fn a_copied_path_spells_several_levels_as_shown_when_one_is_not_enough() {
        let (mut inv, root, _, friends, _) = calling_cards();
        inv.folders.remove(&Uuid::from_u128(32));
        inv.folders
            .get_mut(&Uuid::from_u128(30))
            .unwrap()
            .children
            .retain(|id| *id != Uuid::from_u128(32));
        for (n, name) in [
            (40, "Calling Cards/Friends"),
            (41, "Cartes de visite/Friends"),
            (42, "Calling Cards/Amis"),
        ] {
            folder(&mut inv, n, 1, name);
        }
        let copied = path_text_with(&inv, root, friends, french_name);
        assert_eq!(copied, "~/Cartes de visite/Amis");
        assert_eq!(opens(&inv, root, &copied, french_name), Some(friends));
    }

    #[test]
    fn a_name_matches_whatever_the_length_of_its_lowercase_form() {
        // `İ` lowercases to two characters (`i` and a combining dot)
        assert_eq!(strip_name("i\u{307}x/y", "İx"), Some("/y"));
        assert_eq!(strip_name("İX", "i\u{307}x"), Some(""));
        assert_eq!(strip_name("i\u{307}xa", "İx"), None, "a longer name");
        assert_eq!(strip_name("Clothing/Shirts", "clothing"), Some("/Shirts"));
        let (mut inv, root) = tree();
        let dotted = folder(&mut inv, 20, 1, "İx");
        assert_eq!(resolve(&inv, root, "~/i\u{307}x"), Some(dotted));
    }

    #[test]
    fn the_longest_match_is_measured_in_the_typed_text() {
        let (mut inv, root) = tree();
        // nine bytes stored, but it takes only the six of `İİİ` typed
        folder(&mut inv, 20, 1, "i\u{307}i\u{307}i\u{307}");
        let nested = folder(&mut inv, 21, 20, "x");
        // eight bytes, all of the typed text: what Copy Path wrote for it
        let literal = folder(&mut inv, 22, 1, "İİİ/x");
        let copied = path_text(&inv, root, literal);
        assert_eq!(copied, "~/İİİ/x");
        assert_eq!(resolve(&inv, root, &copied), Some(literal));
        // the nested folder stays a further choice for the same text
        let all = resolve_matches(&inv, root, &copied, folder_name, 4);
        assert_eq!(all.iter().map(|m| m.folder).collect::<Vec<_>>(), [literal, nested]);
    }

    #[test]
    fn a_shown_name_shared_by_true_siblings_lists_them_all() {
        let (inv, root, cards, friends, twin) = calling_cards();
        assert_eq!(french_name(&inv, friends), "Amis");
        assert_eq!(french_name(&inv, twin), "Amis");
        for text in ["~/Calling Cards/Friends", "~/Calling Cards/Amis", "~/Cartes de visite/Amis"] {
            assert_eq!(several(&inv, root, text).map(|(parent, _)| parent), Some(cards), "{text}");
        }
        // a resident folder whose stored name was typed still opens at once
        let mut inv = inv;
        let resident = folder(&mut inv, 33, 30, "Amis");
        let matched = resolve_match(&inv, root, "~/Calling Cards/Amis", french_name).unwrap();
        assert_eq!(matched.folder, resident);
        assert_eq!(duplicates(&inv, matched, french_name), None);
        // the start of a path is never a duplicate, even beside a twin
        let matched = resolve_match(&inv, cards, "", french_name).unwrap();
        assert_eq!(duplicates(&inv, matched, french_name), None);
    }

    #[test]
    fn root_completions_list_the_children_of_both_folders_a_name_leads_to() {
        let (mut inv, root) = tree();
        let system = Uuid::from_u128(2);
        let shirts = Uuid::from_u128(3);
        inv.folders.get_mut(&system).unwrap().info.type_default = 5;
        let resident = folder(&mut inv, 20, 1, "Habits");
        let hats = folder(&mut inv, 21, 20, "Shorts");
        // Enter on the full path finds the system folder's child
        assert_eq!(resolve_with(&inv, root, "~/Habits/Shirts", french_name), Some(shirts));
        let rows = completions_with(&inv, root, "~/Habits/Sh", french_name);
        assert_eq!(
            rows.iter().map(|row| row.id).collect::<Vec<_>>(),
            [hats, shirts, Uuid::from_u128(4)]
        );
        assert_eq!(rows[0].detail, "~/Habits");
        assert_eq!(rows[1].detail, "~/Clothing");
        assert_eq!(resolve_with(&inv, root, "~/Habits", french_name), Some(resident));
    }

    #[test]
    fn completion_rows_that_read_the_same_show_their_own_paths() {
        let (mut inv, root) = tree();
        let system = Uuid::from_u128(2);
        inv.folders.get_mut(&system).unwrap().info.type_default = 5;
        let lookalike = folder(&mut inv, 20, 1, "Habits (Clothing)");
        let rows = completions_with(&inv, root, "~/Hab", french_name);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.label == "Habits (Clothing)"));
        let detail = |id| rows.iter().find(|row| row.id == id).unwrap().detail.clone();
        assert_eq!(detail(system), "~/Clothing");
        assert_eq!(detail(lookalike), "~/Habits (Clothing)");
        // a row no other row reads like keeps an empty detail
        let rows = completions_with(&inv, root, "~/It", french_name);
        assert!(rows.len() == 2 && rows.iter().all(|row| row.detail.is_empty()));
    }

    #[test]
    fn an_anchor_out_of_reach_drops_the_keyboard_row() {
        let (mut inv, _) = tree();
        let clothing = Uuid::from_u128(2);
        let nested = Uuid::from_u128(3);
        let mut edit = PathEdit::new("Clothing/Sh".into());
        edit.complete(&inv, clothing, nested);
        edit.pick = Some(nested);
        edit.drop_stale_anchor(&inv, clothing);
        assert_eq!(edit.pick, Some(nested), "the anchor still holds");
        // the chosen folder moves out of the window's reach
        inv.folders.get_mut(&nested).unwrap().info.parent = Uuid::from_u128(1);
        edit.drop_stale_anchor(&inv, clothing);
        assert_eq!(edit.pick, None);
        assert!(edit.anchor.is_none());
        // the text Tab wrote, and what was typed after it, leads nowhere now
        // (Enter must not read it again as a whole)
        edit.text.push_str("Sleeves");
        edit.drop_stale_anchor(&inv, clothing);
        assert!(edit.expired());
        // a new text is read as typed again
        edit.text = "Clothing/Sh".into();
        edit.drop_stale_anchor(&inv, clothing);
        assert!(!edit.expired());
    }

    #[test]
    fn completions_list_the_children_of_every_folder_a_name_leads_to() {
        let (mut inv, root) = tree();
        inv.folders.get_mut(&Uuid::from_u128(2)).unwrap().info.type_default = 5;
        folder(&mut inv, 20, 1, "Habits");
        folder(&mut inv, 21, 1, "HABITS");
        let second = folder(&mut inv, 22, 20, "Sacs");
        let third = folder(&mut inv, 23, 21, "Sandales");
        let rows = completions_with(&inv, root, "~/Habits/S", french_name);
        let ids: Vec<Uuid> = rows.iter().map(|row| row.id).collect();
        for id in [Uuid::from_u128(3), Uuid::from_u128(4), second, third] {
            assert!(ids.contains(&id), "{id} in {ids:?}");
        }
    }

    #[test]
    fn copy_path_copies_nothing_when_no_spelling_opens_the_folder() {
        let (mut inv, root) = tree();
        let clothing = Uuid::from_u128(2);
        let shirts = Uuid::from_u128(3);
        inv.folders.get_mut(&clothing).unwrap().info.type_default = 5;
        assert_eq!(
            copied_path_with(&inv, root, shirts, french_name).as_deref(),
            Some("~/Clothing/Shirts")
        );
        // one literal folder: the shown spelling still leads back
        folder(&mut inv, 20, 1, "Clothing/Shirts");
        assert_eq!(
            copied_path_with(&inv, root, shirts, french_name).as_deref(),
            Some("~/Habits/Shirts")
        );
        // and with none in English
        assert_eq!(copied_path_with(&inv, root, shirts, english_name), None);
        // both spellings taken by literal folders: nothing to copy
        folder(&mut inv, 21, 1, "Habits/Shirts");
        assert_eq!(copied_path_with(&inv, root, shirts, french_name), None);
        // the literal folders themselves still copy
        for literal in [Uuid::from_u128(20), Uuid::from_u128(21)] {
            let text = copied_path_with(&inv, root, literal, french_name).expect("a literal folder's path");
            assert_eq!(resolve_with(&inv, root, &text, french_name), Some(literal));
        }
    }

    #[test]
    fn copy_path_still_copies_a_folder_that_has_a_namesake_beside_it() {
        let (mut inv, root) = tree();
        let shirts = Uuid::from_u128(3);
        let twin = folder(&mut inv, 40, 2, "shirts");
        // Enter on either text lists both folders, this one with them
        for id in [shirts, twin] {
            let text = copied_path_with(&inv, root, id, english_name).expect("a path for a folder with a namesake");
            assert!(text.to_lowercase().ends_with("/clothing/shirts"), "{text}");
            assert!(resolve_match(&inv, root, &text, english_name).is_some_and(|m| duplicates(&inv, m, english_name).is_some()));
        }
    }

    /// One unit per character, two for a wide (CJK) one, as drawn.
    fn cells(text: &str) -> f32 {
        text.chars().map(|c| if c >= '\u{2E80}' { 2.0 } else { 1.0 }).sum()
    }

    fn room(normal: f32, clash: f32) -> DetailRoom {
        DetailRoom { normal, clash }
    }

    #[test]
    fn a_narrow_popup_bounds_every_completion_detail() {
        let early = [
            "~/Alpha/Clothing/Boots and shoes/Winter/Archive",
            "~/Beta/Clothing/Boots and shoes/Winter/Archive",
        ];
        // a field about 420 px wide holds some 39 digits at 60%: the two
        // still grow into the clash room and differ
        let wide = short_details(&early, cells, room(39.0, 52.0));
        assert_ne!(wide[0], wide[1], "{wide:?}");
        // narrow: no detail grows past its room, the hover has the rest
        for (normal, clash) in [(12.0, 16.0), (20.0, 26.0)] {
            for shown in short_details(&early, cells, room(normal, clash)) {
                assert!(cells(&shown) <= clash, "{shown} in {clash}");
            }
        }
        // a room under the floor still shows a few characters
        for shown in short_details(&early, cells, room(2.0, 2.0)) {
            assert_eq!(shown.chars().count(), MIN_DETAIL_CHARS, "{shown}");
        }
    }

    #[test]
    fn a_completion_detail_in_wide_characters_keeps_to_its_drawn_room() {
        let wide = ["~/服装/冬のコレクション/二号店/靴とブーツ/アーカイブ/古いもの/もっと古いもの"];
        let shown = short_details(&wide, cells, room(30.0, 40.0));
        assert!(cells(&shown[0]) <= 30.0, "{}", shown[0]);
        assert!(shown[0].starts_with('…'), "{}", shown[0]);
    }

    #[test]
    fn a_long_completion_detail_keeps_its_last_levels() {
        assert_eq!(short_detail("Clothing/Habits"), "Clothing/Habits");
        let long = "~/Archive 2019/Winter collection/Second shop/Boots and shoes/Archive";
        let short = short_detail(long);
        assert!(short.chars().count() <= MAX_DETAIL_CHARS, "{short}");
        assert!(short.starts_with("…/") && short.ends_with("/Boots and shoes/Archive"), "{short}");
        let one = "x".repeat(60);
        let short = short_detail(&one);
        assert_eq!(short.chars().count(), MAX_DETAIL_CHARS);
        assert!(short.starts_with('…'));
        // two parents whose paths differ early only keep enough to differ
        let early = [
            "~/Archive 2019/Winter collection/Second shop/Boots and shoes/Archive",
            "~/Archive 2020/Winter collection/Second shop/Boots and shoes/Archive",
            "Clothing",
        ];
        let shown = short_details(&early, cells, room(f32::MAX, f32::MAX));
        assert_ne!(shown[0], shown[1]);
        assert_eq!(shown[2], "Clothing");
        assert_eq!(
            short_details(&early[..1], cells, room(f32::MAX, f32::MAX)),
            [short_detail(early[0])]
        );
    }

    #[test]
    fn scoped_and_tab_anchored_completions_list_the_children_of_every_matching_parent() {
        let (mut inv, root) = tree();
        let clothing = Uuid::from_u128(2);
        inv.folders.get_mut(&clothing).unwrap().info.type_default = 5;
        // two folders the same typed name leads to, inside Clothing
        folder(&mut inv, 30, 2, "Sub");
        folder(&mut inv, 31, 2, "SUB");
        let alpha = folder(&mut inv, 32, 30, "Alpha");
        let avocado = folder(&mut inv, 33, 31, "Avocado");
        let ids = |rows: Vec<Completion>| rows.into_iter().map(|row| row.id).collect::<Vec<_>>();
        // a window whose top is Clothing, with its shown name leading the path
        let scoped = ids(completions_with(&inv, clothing, "Habits/Sub/A", french_name));
        assert!(scoped.contains(&alpha) && scoped.contains(&avocado), "{scoped:?}");
        // the text typed after a Tab that chose Clothing
        let under = ids(completions_under(&inv, root, clothing, "Sub/A", french_name));
        assert!(under.contains(&alpha) && under.contains(&avocado), "{under:?}");
    }

    #[test]
    fn scoped_completion_keeps_a_parent_of_each_reading_when_one_fills_the_list() {
        let (mut inv, _) = tree();
        let clothing = Uuid::from_u128(2);
        inv.folders.get_mut(&clothing).unwrap().info.type_default = 5;
        // `Habits/Sub` read from the top (Clothing's own `Sub`s) and read
        // inside the window (a resident `Habits` in Clothing): four parents
        // each, more than MAX_PARENTS together
        let habits = folder(&mut inv, 40, 2, "Habits");
        let mut explicit = Vec::new();
        let mut relative = Vec::new();
        for (n, name) in ["Sub", "SUB", "sub", "sUb"].into_iter().enumerate() {
            let n = n as u128;
            let top = folder(&mut inv, 50 + n, 2, name);
            explicit.push(folder(&mut inv, 60 + n, top.as_u128(), &format!("A{n}")));
            let inside = folder(&mut inv, 70 + n, habits.as_u128(), name);
            relative.push(folder(&mut inv, 80 + n, inside.as_u128(), &format!("A{}", n + 4)));
        }
        let rows: Vec<Uuid> = completions_with(&inv, clothing, "Habits/Sub/A", french_name)
            .into_iter()
            .map(|row| row.id)
            .collect();
        assert!(rows.iter().any(|id| explicit.contains(id)), "{rows:?}");
        assert!(rows.iter().any(|id| relative.contains(id)), "{rows:?}");
    }

    #[test]
    fn copy_path_does_not_reuse_an_answer_of_the_inventory_a_relog_replaced() {
        // same folder IDs, same generation, another name: a relog's inventory
        let (before, root) = tree();
        let (mut after, _) = tree();
        after.folders.get_mut(&Uuid::from_u128(3)).unwrap().info.name = "Tees".into();
        assert_eq!(before.generation, after.generation);
        let shirts = Uuid::from_u128(3);
        assert_eq!(copied_path(&before, root, shirts).as_deref(), Some("~/Clothing/Shirts"));
        assert_eq!(copied_path(&after, root, shirts).as_deref(), Some("~/Clothing/Tees"));
    }

    #[test]
    fn a_completion_no_path_tells_apart_from_an_earlier_one_is_left_out() {
        let (mut inv, root) = tree();
        let first = folder(&mut inv, 20, 1, "Archive");
        let twin = folder(&mut inv, 21, 1, "Archive");
        let shirts = folder(&mut inv, 22, 20, "Shirts");
        folder(&mut inv, 23, 21, "Shirts");
        let found: Vec<Uuid> = resolve_matches(&inv, root, "~/Archive", english_name, MAX_PARENTS)
            .into_iter()
            .map(|matched| matched.folder)
            .collect();
        assert_eq!(found.len(), 2);
        assert!(found.contains(&first) && found.contains(&twin));
        // both rows would read `Shirts` with the path `~/Archive/Shirts`
        let rows = completions_with(&inv, root, "~/Archive/Sh", english_name);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, if found[0] == first { shirts } else { Uuid::from_u128(23) });
        // two namesakes in Enter's folder both stay, as that folder shows them
        let lead = found[0].as_u128();
        folder(&mut inv, 24, lead, "Shirts");
        let rows = completions_with(&inv, root, "~/Archive/Sh", english_name);
        assert_eq!(rows.len(), 2, "the other folder's look-alike is still left out");
        assert!(rows.iter().all(|row| inv.folders[&row.id].info.parent == found[0]));
    }

    #[test]
    fn completions_list_the_matching_subfolders_in_natural_order() {
        let (inv, root) = tree();
        let names = |text: &str| completions(&inv, root, text).into_iter().map(|c| c.label).collect::<Vec<_>>();
        assert_eq!(names("Clothing/sh"), vec!["Shirts", "Shoes"]);
        assert_eq!(names("~/Item"), vec!["Item 9", "Item 10"]);
        // the root's translated name still leads to the same folders
        let top = folder_name(&inv, root);
        assert_eq!(names(&format!("{top}/Item")), vec!["Item 9", "Item 10"]);
        assert!(names("Nowhere/x").is_empty());
        assert!(names("~/AC").iter().any(|label| label == "AC/DC"));
    }
}
