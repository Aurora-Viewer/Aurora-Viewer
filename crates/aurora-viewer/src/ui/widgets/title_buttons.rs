// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llfloater.cpp, llui/llfloater.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
//     with changes by Hecklezz (FS:TJ, hidden help buttons)
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Which buttons a window's title bar shows (Preferences › Layout › Window
//! title bars, and the title bar's right-click menu).
//!
//! Only the buttons most windows share can be hidden, each with a key
//! ([`KNOWN`]): collapse, expand, outside, inside, help and reset. The close
//! cross and a window's own buttons (`Floater::action`: a compact view,
//! undo, export…) always stay: they are often why the window is open.
//! Choices live in two layers, as [`TitleButtons`]: all windows, then one
//! kind of window (`window_kind`: every profile, every script editor) over
//! it. A key nobody chose is shown, and keys this build does not know are
//! kept.
//!
//! Hiding a button never takes its action away: the title bar's
//! right-click menu lists every action of the window, hidden ones included.
//!
//! Firestorm hides one of them only: the help button, for every window,
//! with its FSHideHelpButtons debug setting (LLFloater::initFloater,
//! mButtonsEnabled[BUTTON_HELP], llfloater.cpp; off by default, read once
//! at start). Aurora's choice is per button, per kind of window, live.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Mutex;
#[cfg(not(test))]
use std::sync::RwLock;

/// Collapse on an open window, or its compact view on a window that has one
/// (`Floater::compact_when_minimized`).
pub const COLLAPSE: &str = "collapse";
/// Expand on a collapsed window's bar, or its full view on a window in its
/// compact view: a key of its own, so that the bars of collapsed windows
/// can go without it (a double click on the title and the right-click menu
/// still expand them).
pub const EXPAND: &str = "expand";
/// Out of the viewer's window, into a window of the system.
pub const OUTSIDE: &str = "outside";
/// Back inside the viewer's window, on a window outside it.
pub const INSIDE: &str = "inside";
/// The "?" with the window's help in its tooltip.
pub const HELP: &str = "help";
/// The window alone back to its default place and size.
pub const RESET: &str = "reset";

/// A button that can be hidden, as the menu and Preferences name it.
pub struct Known {
    pub key: &'static str,
    pub icon: &'static str,
    pub label: fn() -> &'static str,
}

/// The buttons that can be hidden, in the order the bar shows them from the
/// close cross.
pub const KNOWN: &[Known] = &[
    Known {
        key: COLLAPSE,
        icon: "minus",
        label: || aurora_i18n::tr!("ui-title-buttons-collapse"),
    },
    Known {
        key: EXPAND,
        icon: "square",
        label: || aurora_i18n::tr!("ui-title-buttons-expand"),
    },
    Known {
        key: OUTSIDE,
        icon: super::OUTSIDE_ICON,
        label: || aurora_i18n::tr!("common-window-outside"),
    },
    Known {
        key: INSIDE,
        icon: super::INSIDE_ICON,
        label: || aurora_i18n::tr!("common-window-inside"),
    },
    Known {
        key: HELP,
        icon: "help-circle-filled",
        label: || aurora_i18n::tr!("ui-title-buttons-help"),
    },
    Known {
        key: RESET,
        icon: super::RESET_ICON,
        label: || aurora_i18n::tr!("common-window-reset"),
    },
];

/// The two layers of choices, saved with the settings
/// (`Settings::title_buttons`): `true` shows a button, `false` hides it, a
/// key missing from both shows it. While `sync` is on, only the first
/// counts.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TitleButtons {
    /// Every window: button key → shown.
    pub all: BTreeMap<String, bool>,
    /// One kind of window (`window_kind`), over `all`: kind → key → shown.
    pub windows: BTreeMap<String, BTreeMap<String, bool>>,
    /// "Sync to every window": every change made from a title bar is every
    /// window's, and the kinds' own choices wait (kept, not drawn) until
    /// it is turned off.
    pub sync: bool,
    /// The name of each kind in `windows` when it was last seen, for
    /// Preferences before that window is drawn again in a run.
    pub names: BTreeMap<String, Seen>,
}

impl TitleButtons {
    /// Whether the window `id` shows the button `key`.
    pub fn shown(&self, id: &str, key: &str) -> bool {
        self.shown_in(window_kind(id), key)
    }

    /// Whether a window of the kind `kind` (`window_kind`) shows `key`.
    pub fn shown_in(&self, kind: &str, key: &str) -> bool {
        if self.sync {
            return self.shown_all(key);
        }
        self.window_choice(kind, key).or_else(|| self.all.get(key).copied()).unwrap_or(true)
    }

    /// Whether no button that can be hidden is hidden anywhere and no kind
    /// chose its own (the sync switch aside: a way of choosing, not a
    /// choice; keys this build does not know draw nothing here).
    pub fn all_shown(&self) -> bool {
        let known = |key: &String| KNOWN.iter().any(|k| k.key == key);
        !self.all.keys().any(known) && !self.windows.values().any(|w| w.keys().any(known))
    }

    /// Notes the name of each kind with choices of its own seen this run
    /// (`seen`), so that Preferences names it after a restart too.
    pub fn name_kinds(&mut self, seen: &BTreeMap<String, Seen>) {
        for kind in self.windows.keys() {
            if let Some(s) = seen.get(kind)
                && self.names.get(kind) != Some(s)
            {
                self.names.insert(kind.clone(), s.clone());
            }
        }
    }

    /// Whether every window shows `key`, where no window chose otherwise.
    pub fn shown_all(&self, key: &str) -> bool {
        self.all.get(key).copied().unwrap_or(true)
    }

    /// This kind of window's own choice for `key`, if it made one.
    pub fn window_choice(&self, kind: &str, key: &str) -> Option<bool> {
        self.windows.get(kind).and_then(|w| w.get(key)).copied()
    }

    /// Applies one change (`Edit`), keeping the layers as small as the
    /// choices: a window's change back to every window's choice drops its
    /// own, and an every-window choice back to shown is dropped.
    pub fn apply(&mut self, edit: Edit) {
        self.apply_one(edit);
        // (the names of kinds whose choices are gone go too)
        let windows = &self.windows;
        self.names.retain(|kind, _| windows.contains_key(kind));
    }

    fn apply_one(&mut self, edit: Edit) {
        match edit {
            Edit::Window { kind, key, shown } => {
                if shown == self.shown_all(&key) {
                    self.forget(&kind, &key);
                } else {
                    self.windows.entry(kind).or_default().insert(key, shown);
                }
            }
            Edit::All { key, shown } => {
                // the kinds' own choices stay: hiding a button everywhere
                // then showing it again gives back a window that hid it
                if shown {
                    self.all.remove(&key);
                } else {
                    self.all.insert(key, false);
                }
            }
            Edit::Sync { on, from } => {
                // turned on from a title bar: that window's buttons, as it
                // shows them, become every window's
                if on
                    && !self.sync
                    && let Some((kind, mut keys)) = from
                {
                    // its choices for buttons it does not show now too
                    // ("inside" while it is inside the viewer)
                    for key in self.windows.get(&kind).into_iter().flat_map(|w| w.keys()) {
                        if !keys.contains(key) {
                            keys.push(key.clone());
                        }
                    }
                    for key in keys {
                        let shown = self.window_choice(&kind, &key).unwrap_or_else(|| self.shown_all(&key));
                        self.apply_one(Edit::All { key, shown });
                    }
                    self.windows.remove(&kind);
                }
                self.sync = on;
            }
            Edit::ForgetWindow { kind } => {
                self.windows.remove(&kind);
            }
            Edit::ForgetAll => {
                self.all.clear();
                self.windows.clear();
            }
        }
    }

    fn forget(&mut self, kind: &str, key: &str) {
        if let Some(w) = self.windows.get_mut(kind) {
            w.remove(key);
            if w.is_empty() {
                self.windows.remove(kind);
            }
        }
    }
}

/// One change asked from a title bar's menu or the Preferences page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    /// This kind of window shows or hides `key`.
    Window { kind: String, key: String, shown: bool },
    /// Every window shows or hides `key`.
    All { key: String, shown: bool },
    /// "Sync to every window" on or off; turned on from a title bar
    /// (`from`: its kind and the keys of its buttons), that window's
    /// choices become every window's first.
    Sync { on: bool, from: Option<(String, Vec<String>)> },
    /// This kind of window follows every window's choices again.
    ForgetWindow { kind: String },
    /// Every button shown everywhere again (the sync switch stays).
    ForgetAll,
}

/// The kind of window an id names: the id without the uuids and numbers a
/// window of many ends with ("script_editor_<object>_<item>" →
/// "script_editor", "profile-photo-12" → "profile-photo"): the last parts
/// that are a whole uuid (some of whose groups hold no digit) or that hold
/// a digit. A choice made in one profile is every profile's.
pub fn window_kind(id: &str) -> &str {
    const SEPARATORS: [char; 4] = ['_', '-', ':', '/'];
    let mut end = id.len();
    while end > 0 {
        let head = &id[..end];
        // a whole uuid, after a separator
        if let Some(cut) = end.checked_sub(36)
            && cut > 0
            && head.is_char_boundary(cut)
            && head[..cut].ends_with(SEPARATORS)
            && uuid::Uuid::try_parse(&head[cut..]).is_ok()
        {
            end = cut - 1;
            continue;
        }
        let start = head.rfind(SEPARATORS).map_or(0, |i| i + 1);
        let part = &head[start..];
        // (an id that is a uuid alone is not cut into)
        if start == 0 || !part.chars().any(|c| c.is_ascii_digit()) || uuid::Uuid::try_parse(head).is_ok() {
            break;
        }
        end = start - 1;
    }
    &id[..end]
}

/// The choices the windows draw with this frame, given by the app
/// (`publish`).
#[cfg(not(test))]
static CURRENT: RwLock<TitleButtons> = RwLock::new(TitleButtons {
    all: BTreeMap::new(),
    windows: BTreeMap::new(),
    sync: false,
    names: BTreeMap::new(),
});

// (each test thread its own: the tests run side by side)
#[cfg(test)]
thread_local! {
    static CURRENT: std::cell::RefCell<TitleButtons> = std::cell::RefCell::new(TitleButtons::default());
}

#[cfg(not(test))]
fn with_current<R>(f: impl FnOnce(&TitleButtons) -> R) -> R {
    match CURRENT.read() {
        Ok(c) => f(&c),
        Err(_) => f(&TitleButtons::default()),
    }
}

#[cfg(test)]
fn with_current<R>(f: impl FnOnce(&TitleButtons) -> R) -> R {
    CURRENT.with(|c| f(&c.borrow()))
}

/// The changes asked since the app last took them (`take_edits`).
#[cfg(not(test))]
static EDITS: Mutex<Vec<Edit>> = Mutex::new(Vec::new());

#[cfg(test)]
thread_local! {
    static EDITS: std::cell::RefCell<Vec<Edit>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// A kind of window seen this run, for the Preferences list: its title.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Seen {
    pub title: String,
    /// Its id names one of many windows of its kind (a profile).
    pub many: bool,
}

static SEEN: Mutex<BTreeMap<String, Seen>> = Mutex::new(BTreeMap::new());

/// The app's choices for the windows to draw with
/// (`AURORA_TITLE_BUTTONS` over them in a demo, `demo_override`).
pub fn publish(choices: &TitleButtons) {
    #[cfg(not(test))]
    if let Ok(mut c) = CURRENT.write()
        && *c != *choices
    {
        *c = choices.clone();
    }
    #[cfg(test)]
    CURRENT.with(|c| c.borrow_mut().clone_from(choices));
}

/// Whether a window of the kind `kind` (`window_kind`, worked out once a
/// frame by its title bar) shows the button `key`, with the published
/// choices.
pub fn shown_in(kind: &str, key: &str) -> bool {
    with_current(|c| c.shown_in(kind, key))
}

/// A copy of the published choices (the menu's checks).
pub fn current() -> TitleButtons {
    with_current(TitleButtons::clone)
}

/// Asks for a change; the app applies and saves it (`take_edits`).
pub fn ask(edit: Edit) {
    #[cfg(not(test))]
    if let Ok(mut e) = EDITS.lock() {
        e.push(edit);
    }
    #[cfg(test)]
    EDITS.with(|e| e.borrow_mut().push(edit));
}

/// The changes asked since the last call, in order.
pub fn take_edits() -> Vec<Edit> {
    #[cfg(not(test))]
    return EDITS.lock().map(|mut e| std::mem::take(&mut *e)).unwrap_or_default();
    #[cfg(test)]
    EDITS.with(|e| std::mem::take(&mut *e.borrow_mut()))
}

/// Notes a window drawn this frame, for the Preferences list: its kind's
/// title. The window whose id is its kind alone names it (the inventory,
/// not one of its folder windows); otherwise the first window of many
/// does (two profiles keep the first).
pub fn saw(id: &str, title: &str) {
    let kind = window_kind(id);
    let many = names_one_of_many(&id[kind.len()..]);
    let Ok(mut seen) = SEEN.lock() else { return };
    if let Some(s) = seen.get(kind)
        && if many { s.many } else { s.title == title }
    {
        return;
    }
    let entry = seen.entry(kind.to_owned()).or_default();
    let named = !entry.title.is_empty();
    entry.many |= many;
    if !many || !named {
        title.clone_into(&mut entry.title);
    }
}

/// The end `window_kind` took off an id names one of many windows: a uuid
/// or a number, not a version (`asset_imports_v7`).
fn names_one_of_many(tail: &str) -> bool {
    tail.len() >= 36
        || tail
            .split(['_', '-', ':', '/'])
            .any(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()))
}

/// The kinds of window seen this run.
pub fn seen() -> BTreeMap<String, Seen> {
    SEEN.lock().map(|s| s.clone()).unwrap_or_default()
}

/// `AURORA_TITLE_BUTTONS=help:0,reset:0,inventory/outside:0` (demo mode):
/// `key:0|1` for every window, `kind/key:0|1` for one kind of window,
/// `sync:0|1` for the sync switch, over the saved choices for this run
/// only, never saved.
pub fn demo_override(base: &TitleButtons) -> TitleButtons {
    std::env::var("AURORA_TITLE_BUTTONS").map_or_else(|_| base.clone(), |raw| parse_override(&raw, base))
}

fn parse_override(raw: &str, base: &TitleButtons) -> TitleButtons {
    let mut out = base.clone();
    for part in raw.split(',') {
        let Some((target, value)) = part.trim().split_once(':') else {
            continue;
        };
        let shown = match value.trim() {
            "0" => false,
            "1" => true,
            _ => continue,
        };
        if target.trim() == "sync" {
            out.sync = shown;
            continue;
        }
        match target.split_once('/') {
            Some((kind, key)) => out.apply(Edit::Window {
                kind: kind.trim().to_owned(),
                key: key.trim().to_owned(),
                shown,
            }),
            None => out.apply(Edit::All {
                key: target.trim().to_owned(),
                shown,
            }),
        }
    }
    out
}

/// Asked from a title bar's menu: Preferences opened on the window title
/// bars (`take_preferences_asked`).
static PREFERENCES_ASKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether a title bar's menu asked for the Preferences section since the
/// last call.
pub fn take_preferences_asked() -> bool {
    PREFERENCES_ASKED.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// What a title bar's right-click menu asked of its window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Pick {
    Collapse,
    Outside,
    Inside,
    /// The window's own button at this place of `Floater::actions`.
    Action(usize),
    Reset,
    Close,
}

/// A window as its title bar's menu lists it.
pub(super) struct MenuWindow<'a> {
    pub id: &'a str,
    /// The icon and the words of its collapse button as it stands
    /// (collapse, expand, compact or full view); None for a window outside
    /// the viewer's without a compact view, which has none.
    pub collapse: Option<(&'static str, &'static str)>,
    /// None: it never leaves the viewer's window; Some(false): it is inside
    /// and can go outside; Some(true): it is outside.
    pub outside: Option<bool>,
    /// (place in `Floater::actions`, icon, tooltip) of each of its own
    /// buttons the menu lists.
    pub actions: Vec<(usize, &'a str, &'a str)>,
    pub help: Option<&'a str>,
    pub closable: bool,
}

impl MenuWindow<'_> {
    /// (key, icon, words) of every button its bar can hide, in the bar's
    /// order from the close cross: the switches of the menu.
    pub fn buttons(&self) -> Vec<(String, String, String)> {
        fn standard(key: &str) -> (String, String, String) {
            let k = KNOWN.iter().find(|k| k.key == key).expect("a standard key");
            (k.key.to_owned(), k.icon.to_owned(), (k.label)().to_owned())
        }
        let mut out = Vec::new();
        if self.collapse.is_some() {
            out.push(standard(COLLAPSE));
            out.push(standard(EXPAND));
        }
        if self.outside.is_some() {
            out.push(standard(OUTSIDE));
            out.push(standard(INSIDE));
        }
        if self.help.is_some() {
            out.push(standard(HELP));
        }
        out.push(standard(RESET));
        out
    }
}

/// The title bar's right-click menu: every action of the window, hidden
/// buttons' included, then the choice of its buttons, then Close. Returns
/// the action picked; the choices go through `ask`.
pub(super) fn menu(ui: &mut egui::Ui, p: &crate::theme::Palette, w: &MenuWindow) -> Option<Pick> {
    use crate::ui::menu;
    let mut pick = None;
    if let Some((icon, label)) = w.collapse
        && menu::item(ui, p, icon, label)
    {
        pick = Some(Pick::Collapse);
    }
    match w.outside {
        Some(false) if menu::item(ui, p, super::OUTSIDE_ICON, aurora_i18n::tr!("common-window-outside")) => pick = Some(Pick::Outside),
        Some(true) if menu::item(ui, p, super::INSIDE_ICON, aurora_i18n::tr!("common-window-inside")) => pick = Some(Pick::Inside),
        _ => {}
    }
    for &(i, icon, tip) in &w.actions {
        if menu::item(ui, p, icon, tip) {
            pick = Some(Pick::Action(i));
        }
    }
    if let Some(help) = w.help {
        menu::submenu(ui, p, "help-circle-filled", aurora_i18n::tr!("ui-title-buttons-help"), true, |ui| {
            ui.set_max_width(320.0);
            ui.label(egui::RichText::new(help).color(p.ink));
        });
    }
    if menu::item(ui, p, super::RESET_ICON, aurora_i18n::tr!("common-window-reset")) {
        pick = Some(Pick::Reset);
    }
    menu::separator(ui, p);
    menu::submenu(
        ui,
        p,
        "layout-navbar-filled",
        aurora_i18n::tr!("ui-title-buttons-menu"),
        true,
        |ui| {
            let choices = current();
            let kind = window_kind(w.id).to_owned();
            let buttons = w.buttons();
            for (key, icon, label) in &buttons {
                let shown = choices.shown(w.id, key);
                if menu::check(ui, p, icon, label, shown, true) {
                    // synced: the change is every window's
                    ask(if choices.sync {
                        Edit::All {
                            key: key.clone(),
                            shown: !shown,
                        }
                    } else {
                        Edit::Window {
                            kind: kind.clone(),
                            key: key.clone(),
                            shown: !shown,
                        }
                    });
                }
            }
            menu::separator(ui, p);
            let mut sync = choices.sync;
            if menu::toggle(ui, p, "versions-filled", aurora_i18n::tr!("ui-title-buttons-sync"), &mut sync) {
                ask(Edit::Sync {
                    on: sync,
                    from: Some((kind.clone(), buttons.into_iter().map(|(key, _, _)| key).collect())),
                });
            }
            if menu::item(ui, p, "settings-filled", aurora_i18n::tr!("ui-title-buttons-preferences")) {
                PREFERENCES_ASKED.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        },
    );
    if w.closable {
        menu::separator(ui, p);
        if menu::item(ui, p, "x", aurora_i18n::tr!("common-close")) {
            pick = Some(Pick::Close);
        }
    }
    pick
}

#[cfg(test)]
mod tests {
    use super::*;

    fn win(kind: &str, key: &str, shown: bool) -> Edit {
        Edit::Window {
            kind: kind.into(),
            key: key.into(),
            shown,
        }
    }

    fn all(key: &str, shown: bool) -> Edit {
        Edit::All { key: key.into(), shown }
    }

    #[test]
    fn a_window_of_many_is_its_kind() {
        assert_eq!(window_kind("inventory"), "inventory");
        assert_eq!(window_kind("poser-compact"), "poser-compact");
        assert_eq!(
            window_kind("script_editor_6a0b8c2e-1d2f-4a8b-9c3d-0e1f2a3b4c5d_00000000-0000-0000-0000-000000000007"),
            "script_editor"
        );
        assert_eq!(window_kind("gesture_6a0b8c2e-1d2f-4a8b-9c3d-0e1f2a3b4c5d"), "gesture");
        assert_eq!(window_kind("inventory_move_to_3"), "inventory_move_to");
        assert_eq!(window_kind("profile-photo-12"), "profile-photo");
        assert_eq!(window_kind("7"), "7", "an id that is all number stays itself");
        // a uuid some of whose groups are letters only
        assert_eq!(
            window_kind("script_editor_deadbeef-cafe-face-abcd-0123456789ab_fedcba98-7654-4321-9abc-0123456789ab"),
            "script_editor"
        );
        assert_eq!(window_kind("gesture_abcdefab-cdef-abcd-efab-cdefabcdefab"), "gesture");
        assert_eq!(
            window_kind("deadbeef-cafe-face-abcd-0123456789ab"),
            "deadbeef-cafe-face-abcd-0123456789ab",
            "a uuid alone stays itself"
        );
    }

    #[test]
    fn a_kind_keeps_its_first_title() {
        saw("saw_fixture", "Fixture");
        saw("saw_fixture", "Fixture renamed");
        let s = &seen()["saw_fixture"];
        assert!(!s.many);
        assert_eq!(s.title, "Fixture renamed", "one window: its title as it stands");
        // two windows of one kind: the first title stays
        saw("saw_profile_00000000-0000-0000-0000-000000000001", "Bob");
        saw("saw_profile_00000000-0000-0000-0000-000000000002", "Ann");
        let s = &seen()["saw_profile"];
        assert!(s.many);
        assert_eq!(s.title, "Bob");
        // the main window names its kind, a folder window of it does not
        saw("saw_inventory", "Inventory");
        saw("saw_inventory_6a0b8c2e-1d2f-4a8b-9c3d-0e1f2a3b4c5d", "Clothing");
        assert_eq!(seen()["saw_inventory"].title, "Inventory");
        assert!(seen()["saw_inventory"].many);
        saw("saw_bag_6a0b8c2e-1d2f-4a8b-9c3d-0e1f2a3b4c5d", "Clothing");
        saw("saw_bag", "Bag");
        saw("saw_bag_6a0b8c2e-1d2f-4a8b-9c3d-0e1f2a3b4c5e", "Shoes");
        assert_eq!(seen()["saw_bag"].title, "Bag", "seen after a folder window, it still names it");
        // a version is not one of many
        saw("saw_imports_v7", "Imports");
        assert!(!seen()["saw_imports"].many);
    }

    #[test]
    fn nothing_chosen_shows_every_button() {
        let c = TitleButtons::default();
        for k in KNOWN {
            assert!(c.shown("inventory", k.key), "{}", k.key);
        }
        assert!(c.shown("perf", "from-a-later-build"), "a key this build does not know too");
    }

    #[test]
    fn a_window_kind_overrides_every_window_both_ways() {
        let mut c = TitleButtons::default();
        c.apply(all(HELP, false));
        c.apply(win("profile", HELP, true));
        c.apply(win("inventory", RESET, false));
        assert!(!c.shown("perf", HELP), "every window hides help");
        assert!(c.shown("profile_6a0b8c2e-1d2f-4a8b-9c3d-0e1f2a3b4c5d", HELP), "profiles show it");
        assert!(!c.shown("inventory", RESET));
        assert!(c.shown("perf", RESET), "only the inventory hides reset");
    }

    #[test]
    fn the_layers_keep_only_real_choices() {
        let mut c = TitleButtons::default();
        c.apply(win("inventory", RESET, true));
        assert_eq!(c, TitleButtons::default(), "shown as everywhere: no choice kept");
        c.apply(win("inventory", RESET, false));
        c.apply(all(RESET, false));
        c.apply(all(RESET, true));
        assert!(
            !c.shown("inventory", RESET),
            "hidden everywhere then shown again: the inventory's own choice stays"
        );
        assert!(c.shown("perf", RESET));
        c.apply(win("inventory", RESET, true));
        assert_eq!(c, TitleButtons::default(), "back to every window's: nothing kept");
    }

    #[test]
    fn sync_from_a_window_makes_its_buttons_every_windows() {
        let mut c = TitleButtons::default();
        c.apply(all(HELP, false));
        c.apply(win("inventory", OUTSIDE, false));
        // a choice for a button the inventory does not show now
        c.apply(win("inventory", INSIDE, false));
        c.apply(win("perf", HELP, true));
        c.apply(Edit::Sync {
            on: true,
            from: Some(("inventory".into(), vec![HELP.into(), OUTSIDE.into(), RESET.into()])),
        });
        assert!(c.sync);
        assert!(!c.shown("destinations", OUTSIDE), "the inventory's choice is everyone's");
        assert!(!c.shown("destinations", INSIDE), "its choices for buttons it does not show now too");
        assert!(c.shown("destinations", RESET));
        assert!(c.window_choice("inventory", HELP).is_none(), "its own layer is every window's now");
        assert!(!c.shown("perf", HELP), "synced: perf's own choice waits");
        assert_eq!(c.window_choice("perf", HELP), Some(true), "kept, not lost");
        // turned on again from another window: nothing copied twice
        let before = c.clone();
        c.apply(Edit::Sync {
            on: true,
            from: Some(("perf".into(), vec![HELP.into()])),
        });
        assert_eq!(c, before);
    }

    #[test]
    fn synced_changes_reach_every_window_and_sync_off_brings_the_kinds_back() {
        let mut c = TitleButtons::default();
        c.apply(win("perf", RESET, false));
        c.apply(win("inventory", HELP, false));
        c.apply(Edit::Sync { on: true, from: None });
        assert!(c.shown("perf", RESET) && c.shown("inventory", HELP), "the kinds' choices wait");
        // what the menu asks while synced
        c.apply(all(RESET, false));
        for id in ["perf", "inventory", "profile_6a0b8c2e-1d2f-4a8b-9c3d-0e1f2a3b4c5d"] {
            assert!(!c.shown(id, RESET), "{id}");
        }
        c.apply(all(RESET, true));
        assert!(c.shown("perf", RESET), "shown again everywhere, perf included");
        c.apply(Edit::Sync { on: false, from: None });
        assert!(!c.sync);
        assert!(!c.shown("perf", RESET) && !c.shown("inventory", HELP), "their own choices again");
        assert!(c.shown("destinations", RESET));
    }

    #[test]
    fn forgetting_keeps_the_sync_switch() {
        let mut c = TitleButtons::default();
        c.apply(all(HELP, false));
        c.apply(win("perf", RESET, false));
        c.apply(Edit::ForgetWindow { kind: "perf".into() });
        assert!(c.shown("perf", RESET));
        c.apply(Edit::Sync { on: true, from: None });
        assert!(!c.all_shown());
        c.apply(Edit::ForgetAll);
        assert!(c.all_shown() && c.sync, "every button shown, still synced");
        assert!(c.shown("perf", HELP));
        c.apply(Edit::Sync { on: false, from: None });
        assert_eq!(c, TitleButtons::default());
    }

    #[test]
    fn a_kind_keeps_its_name_while_it_has_choices() {
        let seen = BTreeMap::from([(
            "perf".to_owned(),
            Seen {
                title: "Performance".into(),
                many: false,
            },
        )]);
        let mut c = TitleButtons::default();
        c.name_kinds(&seen);
        assert!(c.names.is_empty(), "no choice: no name kept");
        c.apply(win("perf", HELP, false));
        c.name_kinds(&seen);
        assert_eq!(c.names["perf"].title, "Performance");
        let back: TitleButtons = serde_json::from_str(&serde_json::to_string(&c).expect("saved")).expect("read");
        assert_eq!(back.names["perf"].title, "Performance", "kept for the next run");
        c.apply(win("perf", HELP, true));
        assert_eq!(c, TitleButtons::default(), "its choices gone, its name too");
    }

    #[test]
    fn keys_this_build_does_not_know_are_no_choice_to_show() {
        let mut c = TitleButtons::default();
        c.apply(all("from-a-later-build", false));
        c.apply(win("perf", "another-later-key", false));
        assert!(c.all_shown(), "nothing this build draws is hidden");
        c.apply(win("perf", HELP, false));
        assert!(!c.all_shown());
    }

    #[test]
    fn unknown_keys_survive_a_round_trip() {
        let json = r#"{"all":{"help":false,"from-a-later-build":false},"windows":{"later_window":{"x":true}},"later":1}"#;
        let c: TitleButtons = serde_json::from_str(json).expect("choices");
        assert!(!c.shown("perf", "from-a-later-build"));
        let back = serde_json::to_string(&c).expect("saved");
        assert!(back.contains("from-a-later-build") && back.contains("later_window"));
        let empty: TitleButtons = serde_json::from_str("{}").expect("an older file");
        assert_eq!(empty, TitleButtons::default());
    }

    #[test]
    fn the_demo_override_reads_both_layers() {
        let c = parse_override("help:0, inventory/outside:0,bad,reset:x", &TitleButtons::default());
        assert!(!c.shown("perf", HELP));
        assert!(!c.shown("inventory", OUTSIDE));
        assert!(c.shown("perf", OUTSIDE));
        assert!(c.shown("perf", RESET));
        assert!(!c.sync);
        assert!(parse_override("sync:1", &TitleButtons::default()).sync);
    }
}
