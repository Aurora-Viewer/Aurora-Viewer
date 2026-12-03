// Original copyright notices of the code this file ports or follows, from the
// Second Life viewer and Firestorm sources (indra/):
//   llui/llfloater.cpp, llui/llfloater.h
//     Copyright (C) 2010, Linden Research, Inc.
//     originally LGPL 2.1 only
// Firestorm's changes to these sources: Copyright (C) The Phoenix Firestorm
// Project, Inc. Translated to Rust and modified by the Aurora Viewer
// contributors from October 2026 on (dates in the Git history). LGPL 2.1 code
// is distributed here under GPL-3.0-or-later.
// See NOTICE.md.

//! Which buttons a window's title bar shows (Preferences › Layout › Window
//! title bars, and the title bar's right-click menu).
//!
//! Every button but the close cross has a key: the standard ones below and
//! the key a window gives each of its own (`Floater::action`). A key means
//! the same thing in every window ("compact" is a compact view wherever it
//! is), so a choice made for all windows reaches each window that has it.
//! Choices live in two layers, as [`TitleButtons`]: all windows, then one
//! kind of window (`window_kind`: every profile, every script editor) over
//! it. A key nobody chose is shown, so a button added later appears until
//! someone hides it, and keys this build does not know are kept.
//!
//! Hiding a button never takes its action away: the title bar's
//! right-click menu lists every action of the window, hidden ones included,
//! and the close cross always stays.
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

/// Collapse and expand, or the compact and full views of a window that has
/// both (`Floater::compact_when_minimized`).
pub const COLLAPSE: &str = "collapse";
/// Out of the viewer's window, into a window of the system.
pub const OUTSIDE: &str = "outside";
/// Back inside the viewer's window, on a window outside it.
pub const INSIDE: &str = "inside";
/// The "?" with the window's help in its tooltip.
pub const HELP: &str = "help";
/// The window alone back to its default place and size.
pub const RESET: &str = "reset";

/// A button the Preferences list names before any window showed it: the
/// standard ones, then the windows' own that several windows share.
pub struct Known {
    pub key: &'static str,
    pub icon: &'static str,
    pub label: fn() -> &'static str,
}

/// The standard buttons, in the order the bar shows them from the close
/// cross, then the windows' own buttons several windows share.
pub const KNOWN: &[Known] = &[
    Known {
        key: COLLAPSE,
        icon: "minus",
        label: || aurora_i18n::tr!("ui-title-buttons-collapse"),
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
/// key missing from both shows it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TitleButtons {
    /// Every window: button key → shown.
    pub all: BTreeMap<String, bool>,
    /// One kind of window (`window_kind`), over `all`: kind → key → shown.
    pub windows: BTreeMap<String, BTreeMap<String, bool>>,
}

impl TitleButtons {
    /// Whether the window `id` shows the button `key`.
    pub fn shown(&self, id: &str, key: &str) -> bool {
        self.window_choice(window_kind(id), key)
            .or_else(|| self.all.get(key).copied())
            .unwrap_or(true)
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
    /// choices: a window's choice equal to every window's is dropped, and
    /// so is an every-window choice back to shown.
    pub fn apply(&mut self, edit: Edit) {
        match edit {
            Edit::Window { kind, key, shown } => {
                if shown == self.shown_all(&key) {
                    self.forget(&kind, &key);
                } else {
                    self.windows.entry(kind).or_default().insert(key, shown);
                }
            }
            Edit::All { key, shown } => {
                if shown {
                    self.all.remove(&key);
                } else {
                    self.all.insert(key.clone(), false);
                }
                // a window that chose what every window now does needs no
                // choice of its own
                let kinds: Vec<String> = self.windows.keys().cloned().collect();
                for kind in kinds {
                    if self.window_choice(&kind, &key) == Some(shown) {
                        self.forget(&kind, &key);
                    }
                }
            }
            Edit::SameEverywhere { kind, keys } => {
                for key in keys {
                    let shown = self.window_choice(&kind, &key).unwrap_or_else(|| self.shown_all(&key));
                    self.apply(Edit::All { key, shown });
                }
                self.windows.remove(&kind);
            }
            Edit::ForgetWindow { kind } => {
                self.windows.remove(&kind);
            }
            Edit::ForgetAll => *self = Self::default(),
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
    /// This kind of window's choices for `keys` become every window's.
    SameEverywhere { kind: String, keys: Vec<String> },
    /// This kind of window follows every window's choices again.
    ForgetWindow { kind: String },
    /// Every button shown everywhere again.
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

/// A kind of window seen this run: its title and its buttons, for the
/// Preferences list (a window's own buttons are only known once drawn).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub title: String,
    /// Its id names one of many windows of its kind (a profile).
    pub many: bool,
    /// (key, icon, tooltip) of each button the window offers, shown or not.
    pub buttons: Vec<(String, String, String)>,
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

/// Whether the window `id` shows the button `key`, with the published
/// choices.
pub fn shown(id: &str, key: &str) -> bool {
    with_current(|c| c.shown(id, key))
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

/// Notes a window drawn this frame, for the Preferences list: its
/// buttons are listed (`buttons`) only when its kind is new this run or its
/// title changed, not at every frame.
pub fn saw(id: &str, title: &str, buttons: impl FnOnce() -> Vec<(String, String, String)>) {
    let kind = window_kind(id);
    let Ok(mut seen) = SEEN.lock() else { return };
    if seen.get(kind).is_some_and(|s| s.title == title) {
        return;
    }
    let many = kind != id;
    seen.insert(
        kind.to_owned(),
        Seen {
            title: title.to_owned(),
            many,
            buttons: buttons(),
        },
    );
}

/// The kinds of window seen this run.
pub fn seen() -> BTreeMap<String, Seen> {
    SEEN.lock().map(|s| s.clone()).unwrap_or_default()
}

/// `AURORA_TITLE_BUTTONS=help:0,reset:0,inventory/compact:0` (demo mode):
/// `key:0|1` for every window, `kind/key:0|1` for one kind of window, over
/// the saved choices for this run only, never saved.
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
    /// (key, icon, tooltip) of each of its own buttons.
    pub actions: Vec<(&'a str, &'a str, &'a str)>,
    pub help: Option<&'a str>,
    pub closable: bool,
}

impl MenuWindow<'_> {
    /// (key, icon, words) of every button its bar can show, in the bar's
    /// order from the close cross: the switches of the menu and the
    /// Preferences list.
    pub fn buttons(&self) -> Vec<(String, String, String)> {
        fn standard(key: &str) -> (String, String, String) {
            let k = KNOWN.iter().find(|k| k.key == key).expect("a standard key");
            (k.key.to_owned(), k.icon.to_owned(), (k.label)().to_owned())
        }
        let mut out = Vec::new();
        if self.collapse.is_some() {
            out.push(standard(COLLAPSE));
        }
        if self.outside.is_some() {
            out.push(standard(OUTSIDE));
            out.push(standard(INSIDE));
        }
        for (key, icon, tip) in &self.actions {
            out.push(((*key).to_owned(), (*icon).to_owned(), (*tip).to_owned()));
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
    for (i, (_, icon, tip)) in w.actions.iter().enumerate() {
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
                    ask(Edit::Window {
                        kind: kind.clone(),
                        key: key.clone(),
                        shown: !shown,
                    });
                }
            }
            menu::separator(ui, p);
            if menu::item(ui, p, "copy-filled", aurora_i18n::tr!("ui-title-buttons-same-everywhere")) {
                ask(Edit::SameEverywhere {
                    kind: kind.clone(),
                    keys: buttons.into_iter().map(|(key, _, _)| key).collect(),
                });
            }
            let own = choices.windows.contains_key(&kind);
            if menu::item_if(ui, p, "arrow-back-up", aurora_i18n::tr!("ui-title-buttons-like-every-window"), own) {
                ask(Edit::ForgetWindow { kind });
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
    fn nothing_chosen_shows_every_button() {
        let c = TitleButtons::default();
        for k in KNOWN {
            assert!(c.shown("inventory", k.key), "{}", k.key);
        }
        assert!(c.shown("perf", "export"), "a window's own button too");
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
        c.apply(win("perf", RESET, false));
        c.apply(all(RESET, false));
        assert!(c.windows.is_empty(), "the windows now do what every window does");
        c.apply(all(RESET, true));
        assert_eq!(c, TitleButtons::default(), "shown everywhere again: nothing kept");
    }

    #[test]
    fn same_everywhere_and_forget() {
        let mut c = TitleButtons::default();
        c.apply(all(HELP, false));
        c.apply(win("inventory", "compact", false));
        c.apply(win("perf", HELP, true));
        // (perf's "shown" stays a choice of its own)
        assert_eq!(c.window_choice("perf", HELP), Some(true));
        c.apply(Edit::SameEverywhere {
            kind: "inventory".into(),
            keys: vec![HELP.into(), "compact".into(), RESET.into()],
        });
        assert!(!c.shown("destinations", "compact"), "inventory's choice is everyone's");
        assert!(c.shown("destinations", RESET));
        assert!(c.window_choice("inventory", HELP).is_none());
        c.apply(Edit::ForgetWindow { kind: "perf".into() });
        assert!(!c.shown("perf", HELP));
        c.apply(Edit::ForgetAll);
        assert_eq!(c, TitleButtons::default());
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
        let c = parse_override("help:0, inventory/compact:0,bad,reset:x", &TitleButtons::default());
        assert!(!c.shown("perf", HELP));
        assert!(!c.shown("inventory", "compact"));
        assert!(c.shown("perf", "compact"));
        assert!(c.shown("perf", RESET));
    }
}
