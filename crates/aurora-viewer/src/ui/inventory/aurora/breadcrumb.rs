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
/// The last levels the bar keeps in sight; the others go under "…".
const LEVELS: usize = 4;

/// The bar while a path is typed in it.
#[derive(Debug, Default)]
pub(crate) struct PathEdit {
    pub text: String,
    /// The completion chosen with the arrows, if any.
    pick: Option<usize>,
    /// A slash inside a name can make the completed text ambiguous.
    completed: Option<Uuid>,
    /// The text Tab wrote and the folder it chose: while the text still
    /// starts with it, completions and Enter read the rest from that
    /// folder, not from the text again.
    anchor: Option<(String, Uuid)>,
    focus: bool,
    /// The typed path leads nowhere (shown until the text changes).
    missing: bool,
}

impl PathEdit {
    fn complete(&mut self, inv: &Inventory, base: Uuid, folder: Uuid) {
        self.text = format!("{}{SEPARATOR}", path_text(inv, base, folder));
        self.completed = Some(folder);
        self.anchor = Some((self.text.clone(), folder));
        self.pick = None;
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

    pub(crate) fn new(text: String) -> Self {
        Self {
            text,
            pick: None,
            completed: None,
            anchor: None,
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
    if path.is_empty() || resolve_with(inv, base, &text, &display_name) == Some(folder) {
        return text;
    }
    // A stored name can also begin a longer literal name (`Clothing` and a
    // root folder named `Clothing/Shirts`). Spell one translated level as
    // it is shown, from the top down, until the text leads back here; with
    // none, the stored names stay (duplicates are handled by Enter).
    for (n, id) in path.iter().enumerate() {
        let label = display_name(inv, *id);
        if *id == inv.root || label == names[n] {
            continue;
        }
        let mut shown = names.clone();
        shown[n] = label;
        let candidate = join(&shown);
        if resolve_with(inv, base, &candidate, &display_name) == Some(folder) {
            return candidate;
        }
    }
    text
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
    let head = text.get(..name.len())?;
    let after = &text[name.len()..];
    ((after.is_empty() || after.starts_with(SEPARATOR)) && head.to_lowercase() == name.to_lowercase()).then_some(after)
}

/// The folder a typed path names, read from `base` (its own name may lead
/// the path or not; a leading `/` is the top). Case does not count. None
/// when a level is not found.
#[cfg(test)]
fn resolve(inv: &Inventory, base: Uuid, text: &str) -> Option<Uuid> {
    resolve_with(inv, base, text, folder_name)
}

fn resolve_with(inv: &Inventory, base: Uuid, text: &str, display_name: impl Fn(&Inventory, Uuid) -> String) -> Option<Uuid> {
    resolve_match(inv, base, text, display_name).map(|matched| matched.folder)
}

#[derive(Clone, Copy)]
struct PathMatch {
    folder: Uuid,
    /// The final component matched the name used in the child's reusable path.
    primary: bool,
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
                return resolve_from(inv, base, rest, &display_name).or_else(|| resolve_from(inv, top, after, &display_name));
            }
            // Explicit inventory and Library prefixes select their own tree.
            if top == inv.root || top == inv.lib_root {
                return resolve_from(inv, top, after, &display_name);
            }
            // Try the explicit top first. The same name may also belong
            // to a child of the window's top, so retry the relative path.
            if let Some(folder) = resolve_from(inv, top, after, &display_name) {
                return Some(folder);
            }
            break;
        }
    }
    resolve_from(inv, base, rest, &display_name)
}

fn resolve_from(inv: &Inventory, at: Uuid, rest: &str, display_name: impl Fn(&Inventory, Uuid) -> String) -> Option<PathMatch> {
    // Completion runs every frame while editing. Bound only the alternate
    // branches so a long unambiguous path can still resolve in full.
    const MAX_ALTERNATE_BRANCHES: usize = 64;
    let mut branches_left = MAX_ALTERNATE_BRANCHES;
    let mut pending = vec![(
        PathMatch {
            folder: at,
            primary: false,
        },
        rest,
        false,
    )];
    while let Some((matched, rest, alternate)) = pending.pop() {
        if alternate {
            branches_left = branches_left.checked_sub(1)?;
        }
        let rest = rest.trim_start_matches(SEPARATOR);
        if rest.is_empty() {
            return Some(matched);
        }
        // Try longer matches first. At equal lengths the reusable path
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
                [
                    alternate.map(|after| ((alias.len(), false), id, after)),
                    strip_name(rest, &primary).map(|after| ((primary.len(), true), id, after)),
                ]
                .into_iter()
                .flatten()
            })
            .collect();
        matches.sort_by_key(|(rank, _, _)| *rank);
        if let Some(((_, primary), folder, rest)) = matches.pop() {
            let start = matches.len().saturating_sub(branches_left);
            pending.extend(
                matches
                    .drain(start..)
                    .map(|((_, primary), folder, rest)| (PathMatch { folder, primary }, rest, true)),
            );
            pending.push((PathMatch { folder, primary }, rest, false));
        }
    }
    None
}

/// Check for true siblings of the winning full path. A slash in a stored
/// name is part of that component, so splitting the typed text is ambiguous.
fn duplicates(inv: &Inventory, matched: PathMatch) -> Option<(Uuid, String)> {
    if !matched.primary {
        return None;
    }
    let parent = rules::parent(inv, matched.folder)?;
    let tail = path_component(inv, matched.folder).to_lowercase();
    let mut same = subfolders_with(inv, parent, path_component)
        .into_iter()
        .filter(|(_, name)| name.to_lowercase() == tail);
    let (_, name) = same.next()?;
    same.next().map(|_| (parent, name))
}

/// One folder a typed path could go on with, as its completion row shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Completion {
    pub id: Uuid,
    /// The folder's menu label (`Habits (Clothing)` for a translated one).
    pub label: String,
    /// The parent's path when two parents both match, else empty: the
    /// row's muted detail.
    pub parent: String,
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
    let parent = resolve_from(inv, at, head.trim(), &display_name).map(|matched| matched.folder);
    listed(inv, base, [parent, None], tail, display_name)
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
        let explicit = resolve_from(inv, base, after, &display_name).map(|matched| matched.folder);
        let relative = resolve_from(inv, base, head, &display_name).map(|matched| matched.folder);
        if prefers_relative_path(inv, base, head) {
            [relative, explicit]
        } else {
            [explicit, relative]
        }
    } else {
        [resolve_with(inv, base, head, &display_name), None]
    };
    listed(inv, base, parents, tail, display_name)
}

/// The subfolders of `parents` whose label or stored name starts with
/// `tail`, each folder once.
fn listed(
    inv: &Inventory,
    base: Uuid,
    parents: [Option<Uuid>; 2],
    tail: &str,
    display_name: impl Fn(&Inventory, Uuid) -> String,
) -> Vec<Completion> {
    let show_parent = matches!(parents, [Some(a), Some(b)] if a != b);
    let tail = tail.to_lowercase();
    let mut seen = HashSet::new();
    parents
        .into_iter()
        .flatten()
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
                .map(move |(id, label)| Completion {
                    id,
                    label: folder_choice(label, &path_component(inv, id)),
                    parent: parent_path.clone(),
                })
        })
        .filter(|c| seen.insert(c.id))
        .take(COMPLETIONS)
        .collect()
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
    menu::context_menu(link, p, |ui| {
        if menu::item(ui, p, "copy-filled", aurora_i18n::tr!("inventory-copy-path")) {
            chosen = 1;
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
        1 => link.ctx.copy_text(path_text(inv, super::base(inv, st), folder)),
        2 => edit(inv, st),
        3 => st.open_folder_window(folder),
        _ => {}
    }
}

/// The bar as a text field, with its completions under it.
fn typing(ui: &mut egui::Ui, p: &Palette, inv: &Inventory, st: &mut InventoryUi) {
    let base = super::base(inv, st);
    let Some(edit) = st.path_edit.as_mut() else { return };
    let options = match edit.anchored(inv, base) {
        Some((at, rest)) => completions_under(inv, base, at, rest, folder_name),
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
    if !options.is_empty() {
        let last = options.len() - 1;
        if down {
            edit.pick = Some(edit.pick.map_or(0, |n| (n + 1).min(last)));
        }
        if up {
            edit.pick = edit.pick.and_then(|n| n.checked_sub(1));
        }
    }
    if tab && let Some(option) = options.get(edit.pick.unwrap_or(0)) {
        edit.complete(inv, base, option.id);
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
        if edit
            .anchor
            .as_ref()
            .is_some_and(|(prefix, _)| !edit.text.starts_with(prefix.as_str()))
        {
            edit.anchor = None;
        }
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
                    for (n, option) in options.iter().enumerate() {
                        // the parent's path, muted at the right end, tells
                        // two folders of the same name apart
                        if menu::suggestion_row(ui, p, "folder-filled", &option.label, &option.parent, edit.pick == Some(n)).clicked() {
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
        if let Some(option) = edit.pick.and_then(|n| options.get(n)) {
            chosen = Some(option.id);
        } else if let Some(id) = edit.completed {
            if !chain(inv, base, id).is_empty() {
                chosen = Some(id);
            } else {
                edit.missing = true;
                edit.focus = true;
            }
        } else if let Some(matched) = match edit.anchored(inv, base) {
            Some((at, rest)) => resolve_from(inv, at, rest.trim(), folder_name),
            None => resolve_match(inv, base, &edit.text, folder_name),
        } {
            if let Some((parent, name)) = duplicates(inv, matched) {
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
        duplicates(inv, resolve_match(inv, base, text, french_name)?)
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
            assert_eq!(duplicates(&inv, matched), None);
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
            parent: String::new(),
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
                    parent: "Clothing/Habits".into(),
                },
                Completion {
                    id: top_shirts,
                    label: "Shirts".into(),
                    parent: "Clothing".into(),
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
        assert_eq!(path_text(&inv, root, shirts), "~/Clothing/Shirts");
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
